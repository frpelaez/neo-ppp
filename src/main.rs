use anyhow::{Context, Result, bail};
use chrono::{Datelike, NaiveDate};
use clap::Parser;
use nalgebra::{DMatrix, DVector, Vector3};
use neo_ppp::{
    cli::Cli,
    constants::SPEED_OF_LIGHT,
    io::{ApproxPosition, ClkReader, RinexObsReader, Sp3Reader},
    obs::{
        compute_geometry, compute_ionosphere_free_gps,
        corrections::{compute_relativistic_correction, compute_tropospheric_delay},
        ekf::{
            ExtendedKalmanFilter, assemble_epoch_measurement_system, compute_pseudorange_innovation,
        },
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
};

fn main() -> Result<()> {
    let cli = Cli::parse();
    cli.validate()?;
    let input_files = discover_inputs(&cli)?;

    let initial_state = DVector::from_column_slice(&[0.0, 0.0, 0.0, 0.0, 0.1]);

    let mut initial_cov_data = vec![0.0; 25];
    initial_cov_data[0] = 1000.0 * 1000.0;
    initial_cov_data[6] = 1000.0 * 1000.0;
    initial_cov_data[12] = 1000.0 * 1000.0;
    initial_cov_data[18] = 100000.0 * 100000.0;
    initial_cov_data[24] = 0.1 * 0.1;
    let initial_covariance = DMatrix::from_row_slice(5, 5, &initial_cov_data);

    let mut ekf = ExtendedKalmanFilter::new(initial_state, initial_covariance);

    let mut q_data = vec![0.0; 25];
    q_data[0] = 0.001;
    q_data[6] = 0.001;
    q_data[12] = 0.001;
    q_data[18] = 10.0;
    q_data[0] = 0.0001;
    let process_noise_q = DMatrix::from_row_slice(5, 5, &q_data);

    let mut approx_pos: Option<ApproxPosition> = None;
    let mut epoch_idx = 0;

    for (date, [obs_path, sp3_path, clk_path]) in input_files {
        println!("[*] Processing {date}");
        let obs_reader = RinexObsReader::from_file(&obs_path)
            .with_context(|| format!("Error reading RINEX observations: {}", obs_path.display()))?;
        let sp3_reader = Sp3Reader::from_file(&sp3_path)
            .with_context(|| format!("Error reading SP3 orbits: {}", sp3_path.display()))?;
        let clk_reader = ClkReader::from_file(&clk_path)
            .with_context(|| format!("Error reading CLK clocks: {}", clk_path.display()))?;

        let approx_pos = match &mut approx_pos {
            Some(pos) => pos,
            None => approx_pos.insert(
                obs_reader
                    .approx_position()
                    .context("RINEX header does not contain station approximate position")?,
            ),
        };

        if epoch_idx == 0 {
            println!(
                "[*] Station approx position: X={:.3}, Y={:.3}, Z={:.3}",
                approx_pos.x, approx_pos.y, approx_pos.z
            );
        }

        let epochs = obs_reader.extract_epochs();
        println!("[*] Processing {} epochs...", epochs.len());

        for epoch_obs in &epochs {
            let mut updates = Vec::new();

            ekf.predict(&process_noise_q);

            for (sv, sv_obs) in &epoch_obs.sv_observations {
                if sv.constellation == rinex::prelude::Constellation::GPS
                    && let Some(if_res) = compute_ionosphere_free_gps(sv_obs)
                    && let Ok(sat_pos_m) = sp3_reader.get_satellite_position(epoch_obs.epoch, *sv)
                {
                    // mock sat vel for prototype
                    let sat_vel_m = Vector3::zeros();
                    let geom = compute_geometry(approx_pos, &sat_pos_m);
                    let sat_clock_m = clk_reader
                        .get_satellite_clock_bias(epoch_obs.epoch, *sv)
                        .unwrap_or(0.0)
                        * SPEED_OF_LIGHT;
                    let rel_corr_m =
                        compute_relativistic_correction(&sat_pos_m, &sat_vel_m) * SPEED_OF_LIGHT;
                    let elevation_rad = 1.0; // ~57 degrees for now
                    let trop_delay = compute_tropospheric_delay(0.0, elevation_rad);
                    let predicted_rx_clock = ekf.state[3];
                    let measurement_update = compute_pseudorange_innovation(
                        if_res.p3,
                        geom.range,
                        sat_clock_m,
                        rel_corr_m,
                        trop_delay,
                        predicted_rx_clock,
                        &geom.los,
                        elevation_rad,
                    );

                    updates.push(measurement_update);
                }
            }

            if updates.len() >= 4
                && let Some(measurement_system) = assemble_epoch_measurement_system(&updates)
            {
                let n_sats = updates.len();
                let mut r_data = vec![0.0; n_sats * n_sats];
                for i in 0..n_sats {
                    r_data[i * n_sats + i] = 2.0 * 2.0;
                }
                let measurement_noise_r = DMatrix::from_row_slice(n_sats, n_sats, &r_data);

                if let Err(e) = ekf.correct(&measurement_system, &measurement_noise_r) {
                    eprintln!(
                        "[!] EKF correction failed at epoch {}: {}",
                        epoch_obs.epoch, e
                    );
                } else if epoch_idx % 10 == 0 {
                    let dx = ekf.state[0];
                    let dy = ekf.state[1];
                    let dz = ekf.state[2];

                    approx_pos.x += dx;
                    approx_pos.y += dy;
                    approx_pos.z += dz;

                    ekf.state[0] = 0.0;
                    ekf.state[1] = 0.0;
                    ekf.state[2] = 0.0;

                    println!(
                        "--- Epoch {:4} ({}) --- Sats: {:2} | Est. Pos (X, Y, Z): [{:.3}, {:.3}, {:.3}] m | Clock: {:.3} m",
                        epoch_idx,
                        epoch_obs.epoch,
                        n_sats,
                        approx_pos.x,
                        approx_pos.y,
                        approx_pos.z,
                        ekf.state[3]
                    );
                }
            }
            epoch_idx += 1;
        }
    }

    println!("[*] Prototype processing finished successfully!");

    Ok(())
}

fn discover_inputs(cli: &Cli) -> Result<Vec<(NaiveDate, [PathBuf; 3])>> {
    let mut inputs = Vec::new();
    let mut date = cli.start_date;
    loop {
        inputs.push((
            date,
            [
                find_input_file(&cli.input_dir, date, "_01D_30S_MO.crx")?,
                find_input_file(&cli.input_dir, date, "_01D_05M_ORB.SP3")?,
                find_input_file(&cli.input_dir, date, "_01D_30S_CLK.CLK")?,
            ],
        ));
        if date == cli.end_date {
            break;
        }
        date = date
            .succ_opt()
            .context("date range exceeds supported dates")?;
    }
    Ok(inputs)
}

fn find_input_file(input_dir: &Path, date: NaiveDate, suffix: &str) -> Result<PathBuf> {
    let date_stamp = format!("_{:04}{:03}0000_", date.year(), date.ordinal());
    let mut matches = Vec::new();
    for entry in fs::read_dir(input_dir)
        .with_context(|| format!("Cannot read input directory {}", input_dir.display()))?
    {
        let entry = entry?;
        if entry.file_type()?.is_file()
            && let Some(name) = entry.file_name().to_str()
            && name.contains(&date_stamp)
            && name.ends_with(suffix)
        {
            matches.push(entry.path());
        }
    }
    match matches.len() {
        1 => Ok(matches.pop().unwrap()),
        0 => bail!(
            "Missing input file for {date} matching *{date_stamp}*{suffix} in {}",
            input_dir.display()
        ),
        _ => bail!(
            "Multiple input files for {date} matching *{date_stamp}*{suffix} in {}",
            input_dir.display()
        ),
    }
}
