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
            ExtendedKalmanFilter, SatelliteMeasurementUpdate, assemble_epoch_measurement_system,
            compute_phase_innovation, compute_pseudorange_innovation,
        },
        elevation_from_los,
        phase::AmbiguityTracker,
    },
    output::{
        ConvergenceTracker, EpochRecord, ObservationRecord, RunExporter, position_error_3d_m,
    },
};
use rinex::prelude::{Duration, Epoch};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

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
    let input_manifest: Vec<_> = input_files
        .iter()
        .map(|(date, [obs, sp3, clk])| {
            json!({
                "date": date.to_string(),
                "observations": obs.display().to_string(),
                "orbits": sp3.display().to_string(),
                "clocks": clk.display().to_string(),
            })
        })
        .collect();
    let run_started = Instant::now();
    let mut exporter = RunExporter::new(&cli.output_dir, cli.start_date, cli.end_date)?;
    let reference = cli
        .reference_ecef
        .as_ref()
        .map(|coordinates| [coordinates[0], coordinates[1], coordinates[2]]);
    let mut convergence = reference
        .map(|_| {
            ConvergenceTracker::new(cli.convergence_threshold_m, cli.convergence_window_epochs)
        })
        .transpose()?;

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
    let mut station_marker: Option<String> = None;

    for (date, [obs_path, sp3_path, clk_path]) in input_files {
        println!("[*] Processing {date}");
        let obs_reader = RinexObsReader::from_file(&obs_path)
            .with_context(|| format!("Error reading RINEX observations: {}", obs_path.display()))?;
        if station_marker.is_none() {
            station_marker = obs_reader.marker_name();
        }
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
            let epoch_started = Instant::now();
            stats.epochs_read += 1;
            let mut updates = Vec::new();
            let mut observation_rows = Vec::new();
            let mut code_count = 0usize;
            let mut phase_count = 0usize;
            let resets_before_epoch = stats.phase_arc_resets;

            ekf.predict(&process_noise_q);
            let predicted_pos = ekf.receiver_position(approx_pos);
            let receiver_geodetic = ecef_to_geodetic(&predicted_pos)
                .context("Cannot convert predicted receiver position to WGS84 coordinates")?;

            let mut satellites: Vec<_> = epoch_obs.sv_observations.iter().collect();
            satellites.sort_unstable_by_key(|(sv, _)| **sv);
            for (sv, sv_obs) in satellites {
                if sv.constellation != rinex::prelude::Constellation::GPS {
                    continue;
                }
                let mut row = ObservationRecord {
                    epoch_index: epoch_idx,
                    epoch: epoch_obs.epoch.to_string(),
                    satellite: sv.to_string(),
                    status: "missing_dual_frequency_code",
                    used_in_solution: false,
                    p3_m: None,
                    l3_m: None,
                    elevation_deg: None,
                    snr_l1_dbhz: sv_obs
                        .snr
                        .get("S1C")
                        .or_else(|| sv_obs.snr.get("S1W"))
                        .copied(),
                    snr_l2_dbhz: sv_obs
                        .snr
                        .get("S2W")
                        .or_else(|| sv_obs.snr.get("S2C"))
                        .copied(),
                    loss_of_lock: None,
                    geometry_free_m: None,
                    prefit_code_residual_m: None,
                    prefit_phase_residual_m: None,
                    ambiguity_reset: false,
                };
                let Some(if_res) = compute_ionosphere_free_gps(sv_obs) else {
                    observation_rows.push(row);
                    continue;
                };
                row.p3_m = Some(if_res.p3);
                if let Some(phase) = if_res.phase {
                    row.l3_m = Some(phase.l3);
                    row.loss_of_lock = Some(phase.loss_of_lock);
                    row.geometry_free_m = Some(phase.geometry_free);
                }
                if !if_res.p3.is_finite() || if_res.p3 <= 0.0 {
                    row.status = "invalid_pseudorange";
                    observation_rows.push(row);
                    continue;
                }

                // Remove the estimated receiver clock from the observed light travel time.
                let travel_time_s = (if_res.p3 - ekf.state[3]) / SPEED_OF_LIGHT;
                if !travel_time_s.is_finite() || travel_time_s <= 0.0 {
                    row.status = "invalid_travel_time";
                    observation_rows.push(row);
                    continue;
                }
                let transmit_epoch = epoch_obs.epoch - Duration::from_seconds(travel_time_s);
                let Ok(sat_pos_m) = sp3_reader.get_satellite_position(transmit_epoch, *sv) else {
                    stats.missing_orbit += 1;
                    row.status = "orbit_unavailable";
                    observation_rows.push(row);
                    continue;
                };
                let Ok(sat_vel_m) = sp3_reader.get_satellite_velocity(transmit_epoch, *sv) else {
                    stats.missing_orbit += 1;
                    row.status = "velocity_unavailable";
                    observation_rows.push(row);
                    continue;
                };
                let geom = compute_geometry(&predicted_pos, &sat_pos_m, travel_time_s);
                let elevation_rad = elevation_from_los(&receiver_geodetic, &geom.los);
                row.elevation_deg = Some(elevation_rad.to_degrees());
                if elevation_rad < ELEVATION_MASK_RAD {
                    stats.below_elevation_mask += 1;
                    row.status = "below_elevation_mask";
                    observation_rows.push(row);
                    continue;
                }
                let Some(clock_bias_s) =
                    clk_reader.interpolate_satellite_clock_bias(transmit_epoch, *sv)
                else {
                    missing_clock_count += 1;
                    stats.missing_clock += 1;
                    row.status = "clock_unavailable";
                    observation_rows.push(row);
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
                let measurement_update = compute_pseudorange_innovation(
                    if_res.p3,
                    geom.range,
                    sat_clock_m,
                    rel_corr_m,
                    trop_delay,
                    ekf.state[4],
                    ekf.state[3],
                    &geom.los,
                    elevation_rad,
                );
                row.prefit_code_residual_m = Some(measurement_update.innovation);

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
                    let phase_update = compute_phase_innovation(
                        &measurement_update,
                        if_res.p3,
                        phase.l3,
                        ekf.state[index],
                        index,
                    );
                    row.prefit_phase_residual_m = Some(phase_update.innovation);
                    row.ambiguity_reset = reset;
                    updates.push(phase_update);
                    phase_count += 1;
                }
                updates.push(measurement_update);
                code_count += 1;
                row.status = "candidate";
                observation_rows.push(row);
            }

            let mut epoch_status = "insufficient_satellites";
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
                    epoch_status = "filter_failed";
                    stats.filter_failures += 1;
                    eprintln!(
                        "[!] EKF correction failed at epoch {}: {}",
                        epoch_obs.epoch, e
                    );
                } else {
                    epoch_status = "solved";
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
            } else if code_count >= 4 {
                epoch_status = "measurement_system_unavailable";
            }

            let estimated_pos = ekf.receiver_position(approx_pos);
            let position_error = if epoch_status == "solved" {
                reference.map(|reference| position_error_3d_m(&estimated_pos, &reference))
            } else {
                None
            };
            if let Some(tracker) = &mut convergence {
                tracker.record(epoch_obs.epoch, position_error);
            }
            let epoch_row = EpochRecord {
                index: epoch_idx,
                epoch: epoch_obs.epoch.to_string(),
                status: epoch_status,
                code_count,
                phase_count,
                phase_resets: stats.phase_arc_resets - resets_before_epoch,
                x_m: estimated_pos.x,
                y_m: estimated_pos.y,
                z_m: estimated_pos.z,
                receiver_clock_m: ekf.state[3],
                zenith_delay_residual_m: ekf.state[4],
                sigma_x_m: ekf.covariance[(0, 0)].sqrt(),
                sigma_y_m: ekf.covariance[(1, 1)].sqrt(),
                sigma_z_m: ekf.covariance[(2, 2)].sqrt(),
                prefit_code_rms_m: prefit_rms(&updates, false),
                prefit_phase_rms_m: prefit_rms(&updates, true),
                position_error_3d_m: position_error,
                processing_ms: epoch_started.elapsed().as_secs_f64() * 1000.0,
            };
            exporter.write_epoch(&epoch_row)?;
            for mut row in observation_rows {
                if row.status == "candidate" {
                    row.used_in_solution = epoch_status == "solved";
                    row.status = if row.used_in_solution {
                        if row.prefit_phase_residual_m.is_some() {
                            "used_code_phase"
                        } else {
                            "used_code"
                        }
                    } else if epoch_status == "filter_failed" {
                        "not_used_filter_failed"
                    } else if epoch_status == "insufficient_satellites" {
                        "not_used_insufficient_satellites"
                    } else {
                        "not_used_measurement_system_unavailable"
                    };
                }
                exporter.write_observation(&row)?;
            }
            epoch_idx += 1;
        }
        println!(
            "[*] {date}: {missing_clock_count} observations skipped without a precise clock; {cycle_slip_count} phase arcs reset"
        );
    }

    let final_solution = stats.last_solution_epoch.and_then(|last_epoch| {
        approx_pos.as_ref().map(|approx| {
            let final_pos = ekf.receiver_position(approx);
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
            json!({
                "epoch_gpst": last_epoch.to_string(),
                "ecef_m": [final_pos.x, final_pos.y, final_pos.z],
                "receiver_clock_m": ekf.state[3],
                "zenith_delay_residual_m": ekf.state[4],
                "formal_sigma_xyz_m": [
                    ekf.covariance[(0, 0)].sqrt(),
                    ekf.covariance[(1, 1)].sqrt(),
                    ekf.covariance[(2, 2)].sqrt()
                ],
                "position_error_3d_m": reference.map(|reference| position_error_3d_m(&final_pos, &reference)),
            })
        })
    });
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

    let summary = json!({
        "schema_version": 1,
        "start_date": cli.start_date.to_string(),
        "end_date": cli.end_date.to_string(),
        "input_dir": cli.input_dir.display().to_string(),
        "input_files": input_manifest,
        "station_marker": station_marker,
        "approximate_position_ecef_m": approx_pos.map(|p| [p.x, p.y, p.z]),
        "elevation_mask_deg": ELEVATION_MASK_RAD.to_degrees(),
        "reference_ecef_m": reference,
        "convergence_criterion": {
            "position_error_3d_threshold_m": cli.convergence_threshold_m,
            "consecutive_solved_epochs": cli.convergence_window_epochs,
        },
        "convergence": convergence.as_ref().map(ConvergenceTracker::summary),
        "final_solution": final_solution,
        "counts": {
            "epochs_read": stats.epochs_read,
            "epochs_solved": stats.epochs_solved,
            "code_measurements_used": stats.code_used,
            "phase_measurements_used": stats.phase_used,
            "float_ambiguities": ambiguities.tracked_satellites(),
            "orbit_or_velocity_unavailable": stats.missing_orbit,
            "below_elevation_mask": stats.below_elevation_mask,
            "clock_unavailable": stats.missing_clock,
            "phase_arc_resets": stats.phase_arc_resets,
            "filter_failures": stats.filter_failures,
        },
        "wall_time_s": run_started.elapsed().as_secs_f64(),
    });
    let run_dir = exporter.finish(&summary)?;
    println!("[*] Exported run to {}", run_dir.display());
    if stats.last_solution_epoch.is_none() {
        bail!("No epoch had enough valid GPS observations for a solution");
    }

    Ok(())
}

fn prefit_rms(updates: &[SatelliteMeasurementUpdate], phase: bool) -> Option<f64> {
    let matching: Vec<_> = updates
        .iter()
        .filter(|update| update.ambiguity_index.is_some() == phase)
        .map(|update| update.innovation)
        .collect();
    if matching.is_empty() {
        return None;
    }
    Some((matching.iter().map(|value| value * value).sum::<f64>() / matching.len() as f64).sqrt())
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
