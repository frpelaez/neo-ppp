use anyhow::{Context, Result, bail};
use chrono::{Datelike, NaiveDate};
use clap::Parser;
use nalgebra::{DMatrix, DVector};
use neo_ppp::{
    cli::Cli,
    constants::SPEED_OF_LIGHT,
    io::{ApproxPosition, ClkReader, RinexObsReader, Sp3Reader},
    obs::{
        compute_geometry, compute_ionosphere_free_gps,
        corrections::{compute_relativistic_correction, compute_tropospheric_delay},
        ecef_to_geodetic,
        ekf::{
            ExtendedKalmanFilter, assemble_epoch_measurement_system, compute_phase_innovation,
            compute_pseudorange_innovation,
        },
        elevation_from_los,
        phase::AmbiguityTracker,
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
};

use rinex::prelude::{Duration, Epoch};

const ELEVATION_MASK_RAD: f64 = std::f64::consts::PI / 36.0; // 5 degrees

#[derive(Default)]
struct RunStats {
    epochs_read: usize,
    epochs_solved: usize,
    code_used: usize,
    phase_used: usize,
    missing_orbit: usize,
    below_elevation_mask: usize,
    missing_clock: usize,
    phase_arc_resets: usize,
    filter_failures: usize,
    last_solution_epoch: Option<Epoch>,
}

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
    q_data[24] = 0.0001;
    let process_noise_q = DMatrix::from_row_slice(5, 5, &q_data);

    let mut approx_pos: Option<ApproxPosition> = None;
    let mut epoch_idx = 0;
    let mut ambiguities = AmbiguityTracker::default();
    let mut stats = RunStats::default();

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
        let mut missing_clock_count = 0usize;
        let mut cycle_slip_count = 0usize;

        for epoch_obs in &epochs {
            stats.epochs_read += 1;
            let mut updates = Vec::new();
            let mut code_count = 0usize;
            let mut phase_count = 0usize;

            ekf.predict(&process_noise_q);
            let predicted_pos = ekf.receiver_position(approx_pos);
            let receiver_geodetic = ecef_to_geodetic(&predicted_pos)
                .context("Cannot convert predicted receiver position to WGS84 coordinates")?;

            for (sv, sv_obs) in &epoch_obs.sv_observations {
                if sv.constellation == rinex::prelude::Constellation::GPS
                    && let Some(if_res) = compute_ionosphere_free_gps(sv_obs)
                    && if_res.p3.is_finite()
                {
                    // Remove the estimated receiver clock from the observed light travel time.
                    let travel_time_s = (if_res.p3 - ekf.state[3]) / SPEED_OF_LIGHT;
                    if !travel_time_s.is_finite() || travel_time_s <= 0.0 {
                        continue;
                    }
                    let transmit_epoch = epoch_obs.epoch - Duration::from_seconds(travel_time_s);
                    let Ok(sat_pos_m) = sp3_reader.get_satellite_position(transmit_epoch, *sv)
                    else {
                        stats.missing_orbit += 1;
                        continue;
                    };
                    let Ok(sat_vel_m) = sp3_reader.get_satellite_velocity(transmit_epoch, *sv)
                    else {
                        stats.missing_orbit += 1;
                        continue;
                    };
                    let geom = compute_geometry(&predicted_pos, &sat_pos_m, travel_time_s);
                    let elevation_rad = elevation_from_los(&receiver_geodetic, &geom.los);
                    if elevation_rad < ELEVATION_MASK_RAD {
                        stats.below_elevation_mask += 1;
                        continue;
                    }
                    let Some(clock_bias_s) =
                        clk_reader.interpolate_satellite_clock_bias(transmit_epoch, *sv)
                    else {
                        missing_clock_count += 1;
                        stats.missing_clock += 1;
                        continue;
                    };
                    let sat_clock_m = clock_bias_s * SPEED_OF_LIGHT;
                    let rel_corr_m =
                        compute_relativistic_correction(&sat_pos_m, &sat_vel_m) * SPEED_OF_LIGHT;
                    let trop_delay = compute_tropospheric_delay(
                        receiver_geodetic.latitude_rad,
                        receiver_geodetic.height_m,
                        elevation_rad,
                    );
                    let predicted_rx_clock = ekf.state[3];
                    let measurement_update = compute_pseudorange_innovation(
                        if_res.p3,
                        geom.range,
                        sat_clock_m,
                        rel_corr_m,
                        trop_delay,
                        ekf.state[4],
                        predicted_rx_clock,
                        &geom.los,
                        elevation_rad,
                    );

                    if let Some(phase) = if_res.phase
                        && phase.l3.is_finite()
                        && phase.geometry_free.is_finite()
                    {
                        let (index, reset) =
                            ambiguities.observe(&mut ekf, epoch_obs.epoch, *sv, if_res.p3, &phase);
                        if reset {
                            cycle_slip_count += 1;
                            stats.phase_arc_resets += 1;
                        }
                        updates.push(compute_phase_innovation(
                            &measurement_update,
                            if_res.p3,
                            phase.l3,
                            ekf.state[index],
                            index,
                        ));
                        phase_count += 1;
                    }
                    updates.push(measurement_update);
                    code_count += 1;
                }
            }

            if code_count >= 4
                && let Some(measurement_system) =
                    assemble_epoch_measurement_system(&updates, ekf.state.len())
            {
                let n_measurements = updates.len();
                let mut r_data = vec![0.0; n_measurements * n_measurements];
                for (i, update) in updates.iter().enumerate() {
                    r_data[i * n_measurements + i] = if update.ambiguity_index.is_some() {
                        0.03 * 0.03
                    } else {
                        2.0 * 2.0
                    };
                }
                let measurement_noise_r =
                    DMatrix::from_row_slice(n_measurements, n_measurements, &r_data);

                if let Err(e) = ekf.correct(&measurement_system, &measurement_noise_r) {
                    stats.filter_failures += 1;
                    eprintln!(
                        "[!] EKF correction failed at epoch {}: {}",
                        epoch_obs.epoch, e
                    );
                } else {
                    stats.epochs_solved += 1;
                    stats.code_used += code_count;
                    stats.phase_used += phase_count;
                    stats.last_solution_epoch = Some(epoch_obs.epoch);
                    if epoch_idx % 10 == 0 {
                        let estimated_pos = ekf.receiver_position(approx_pos);

                        println!(
                            "--- Epoch {:4} ({}) --- Sats: {:2} | Phase: {:2} | Est. Pos (X, Y, Z): [{:.3}, {:.3}, {:.3}] m | Clock: {:.3} m",
                            epoch_idx,
                            epoch_obs.epoch,
                            code_count,
                            phase_count,
                            estimated_pos.x,
                            estimated_pos.y,
                            estimated_pos.z,
                            ekf.state[3]
                        );
                    }
                }
            }
            epoch_idx += 1;
        }
        println!(
            "[*] {date}: {missing_clock_count} observations skipped without a precise clock; {cycle_slip_count} phase arcs reset"
        );
    }

    let last_epoch = stats
        .last_solution_epoch
        .context("No epoch had enough valid GPS observations for a solution")?;
    let reference = approx_pos.context("No receiver reference position was loaded")?;
    let final_pos = ekf.receiver_position(&reference);
    println!("[*] Final solution at {last_epoch}");
    println!(
        "[*] ECEF X={:.3}, Y={:.3}, Z={:.3} m | Receiver clock={:.3} m | Zenith delay residual={:.3} m",
        final_pos.x, final_pos.y, final_pos.z, ekf.state[3], ekf.state[4]
    );
    println!(
        "[*] Formal 1-sigma XYZ: [{:.3}, {:.3}, {:.3}] m",
        ekf.covariance[(0, 0)].sqrt(),
        ekf.covariance[(1, 1)].sqrt(),
        ekf.covariance[(2, 2)].sqrt()
    );
    println!(
        "[*] Epochs solved: {}/{} | Code measurements: {} | Phase measurements: {} | Float ambiguities: {}",
        stats.epochs_solved,
        stats.epochs_read,
        stats.code_used,
        stats.phase_used,
        ambiguities.tracked_satellites()
    );
    println!(
        "[*] Excluded: orbit/velocity {}, elevation {}, clock {} | Phase arc resets: {} | Filter failures: {}",
        stats.missing_orbit,
        stats.below_elevation_mask,
        stats.missing_clock,
        stats.phase_arc_resets,
        stats.filter_failures
    );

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
