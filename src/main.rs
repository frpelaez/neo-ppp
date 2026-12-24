use anyhow::{Context, Result, bail};
use chrono::{Datelike, NaiveDate};
use clap::Parser;
use neo_ppp::{
    cli::Cli,
    io::{ApproxPosition, ClkReader, RinexObsReader, Sp3Reader},
    obs::config::ProcessingConfig,
    output::{ConvergenceTracker, EpochRecord, RunExporter, position_error_3d_m},
    processing::{EpochOutcome, PppProcessor, ProductReaders},
    station::StationRegistry,
};
use rinex::prelude::{Duration, Epoch};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    str::FromStr,
    time::Instant,
};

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

struct EpochOutcomeSnapshot {
    epoch: Epoch,
    position: ApproxPosition,
    receiver_clock_m: f64,
    zenith_delay_residual_m: f64,
    sigma_xyz_m: [f64; 3],
}

impl From<&EpochOutcome> for EpochOutcomeSnapshot {
    fn from(outcome: &EpochOutcome) -> Self {
        Self {
            epoch: outcome.epoch,
            position: outcome.position,
            receiver_clock_m: outcome.receiver_clock_m,
            zenith_delay_residual_m: outcome.zenith_delay_residual_m,
            sigma_xyz_m: outcome.sigma_xyz_m,
        }
    }
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    cli.validate()?;
    let station_registry = StationRegistry::from_file(&cli.station_metadata)?;
    let processing_config = ProcessingConfig::from_file(&cli.config)?;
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

    let mut processor: Option<PppProcessor> = None;
    let mut stats = RunStats::default();
    let mut station_marker: Option<String> = None;
    let mut matched_station_key: Option<String> = None;
    let mut matched_station = None;
    let mut context_manifest = Vec::new();
    let mut last_solution: Option<EpochOutcomeSnapshot> = None;

    for (date, [obs_path, sp3_path, clk_path]) in input_files {
        println!("[*] Processing {date}");
        let obs_reader = RinexObsReader::from_file(&obs_path)
            .with_context(|| format!("Error reading RINEX observations: {}", obs_path.display()))?;
        if station_marker.is_none() {
            station_marker = obs_reader.marker_name();
            if let Some(marker) = &station_marker
                && let Some((key, station)) = station_registry.match_marker(marker)
            {
                matched_station_key = Some(key.to_string());
                matched_station = Some(station.clone());
            }
        }
        let mut sp3_reader = Sp3Reader::from_file(&sp3_path)
            .with_context(|| format!("Error reading SP3 orbits: {}", sp3_path.display()))?;
        let mut clk_reader = ClkReader::from_file(&clk_path)
            .with_context(|| format!("Error reading CLK clocks: {}", clk_path.display()))?;
        context_manifest.extend(load_adjacent_products(
            date,
            &cli,
            &mut sp3_reader,
            &mut clk_reader,
        )?);

        if processor.is_none() {
            let position = obs_reader
                .approx_position()
                .context("RINEX header does not contain station approximate position")?;
            println!(
                "[*] Station approx position: X={:.3}, Y={:.3}, Z={:.3}",
                position.x, position.y, position.z
            );
            processor = Some(PppProcessor::new(position, processing_config.clone()));
        }
        let processor = processor.as_mut().expect("processor initialized above");
        let epochs = obs_reader.extract_epochs();
        println!("[*] Processing {} epochs...", epochs.len());
        let mut missing_clock_count = 0usize;
        let mut cycle_slip_count = 0usize;

        for epoch_obs in &epochs {
            let epoch_started = Instant::now();
            let products = ProductReaders {
                orbits: &sp3_reader,
                clocks: &clk_reader,
            };
            let outcome = processor.process_epoch(epoch_obs, &products)?;
            stats.epochs_read += 1;
            stats.missing_orbit += outcome.orbit_unavailable_count();
            stats.below_elevation_mask += outcome.below_elevation_mask_count();
            let missing_clocks = outcome.clock_unavailable_count();
            stats.missing_clock += missing_clocks;
            missing_clock_count += missing_clocks;
            stats.phase_arc_resets += outcome.phase_resets;
            cycle_slip_count += outcome.phase_resets;
            if outcome.status == "filter_failed" {
                stats.filter_failures += 1;
                if let Some(error) = outcome.filter_error {
                    eprintln!(
                        "[!] EKF correction failed at epoch {}: {}",
                        outcome.epoch, error
                    );
                }
            }
            if outcome.solved() {
                stats.epochs_solved += 1;
                stats.code_used += outcome.code_count;
                stats.phase_used += outcome.phase_count;
                stats.last_solution_epoch = Some(outcome.epoch);
                last_solution = Some(EpochOutcomeSnapshot::from(&outcome));
                if outcome.index % 10 == 0 {
                    println!(
                        "--- Epoch {:4} ({}) --- Sats: {:2} | Phase: {:2} | Est. Pos (X, Y, Z): [{:.3}, {:.3}, {:.3}] m | Clock: {:.3} m",
                        outcome.index,
                        outcome.epoch,
                        outcome.code_count,
                        outcome.phase_count,
                        outcome.position.x,
                        outcome.position.y,
                        outcome.position.z,
                        outcome.receiver_clock_m
                    );
                }
            }

            let position_error = if outcome.solved() {
                reference.map(|reference| position_error_3d_m(&outcome.position, &reference))
            } else {
                None
            };
            if let Some(tracker) = &mut convergence {
                tracker.record(outcome.epoch, position_error);
            }
            exporter.write_epoch(&EpochRecord {
                index: outcome.index,
                epoch: outcome.epoch.to_string(),
                status: outcome.status,
                code_count: outcome.code_count,
                phase_count: outcome.phase_count,
                phase_resets: outcome.phase_resets,
                x_m: outcome.position.x,
                y_m: outcome.position.y,
                z_m: outcome.position.z,
                receiver_clock_m: outcome.receiver_clock_m,
                zenith_delay_residual_m: outcome.zenith_delay_residual_m,
                sigma_x_m: outcome.sigma_xyz_m[0],
                sigma_y_m: outcome.sigma_xyz_m[1],
                sigma_z_m: outcome.sigma_xyz_m[2],
                prefit_code_rms_m: outcome.prefit_code_rms_m,
                prefit_phase_rms_m: outcome.prefit_phase_rms_m,
                position_error_3d_m: position_error,
                processing_ms: epoch_started.elapsed().as_secs_f64() * 1000.0,
            })?;
            for observation in &outcome.observations {
                exporter.write_observation(observation)?;
            }
        }
        println!(
            "[*] {date}: {missing_clock_count} observations skipped without a precise clock; {cycle_slip_count} phase arcs reset"
        );
    }

    let final_solution = last_solution.as_ref().map(|solution| {
        println!("[*] Final solution at {}", solution.epoch);
        println!(
            "[*] ECEF X={:.3}, Y={:.3}, Z={:.3} m | Receiver clock={:.3} m | Zenith delay residual={:.3} m",
            solution.position.x,
            solution.position.y,
            solution.position.z,
            solution.receiver_clock_m,
            solution.zenith_delay_residual_m
        );
        println!(
            "[*] Formal 1-sigma XYZ: [{:.3}, {:.3}, {:.3}] m",
            solution.sigma_xyz_m[0],
            solution.sigma_xyz_m[1],
            solution.sigma_xyz_m[2]
        );
        json!({
            "epoch_gpst": solution.epoch.to_string(),
            "ecef_m": [solution.position.x, solution.position.y, solution.position.z],
            "receiver_clock_m": solution.receiver_clock_m,
            "zenith_delay_residual_m": solution.zenith_delay_residual_m,
            "formal_sigma_xyz_m": solution.sigma_xyz_m,
            "position_error_3d_m": reference.map(|reference| position_error_3d_m(&solution.position, &reference)),
        })
    });
    println!(
        "[*] Epochs solved: {}/{} | Code measurements: {} | Phase measurements: {} | Float ambiguities: {}",
        stats.epochs_solved,
        stats.epochs_read,
        stats.code_used,
        stats.phase_used,
        processor
            .as_ref()
            .map_or(0, PppProcessor::tracked_satellites)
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
        "adjacent_product_files": context_manifest,
        "product_padding_minutes": cli.product_padding_minutes,
        "station_marker": station_marker,
        "station_metadata_file": cli.station_metadata.display().to_string(),
        "station_registry_key": matched_station_key,
        "station_metadata": matched_station,
        "processing_config_file": cli.config.display().to_string(),
        "processing_config": processing_config,
        "approximate_position_ecef_m": processor.as_ref().map(|processor| {
            let p = processor.approximate_position();
            [p.x, p.y, p.z]
        }),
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
            "float_ambiguities": processor.as_ref().map_or(0, PppProcessor::tracked_satellites),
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

fn load_adjacent_products(
    date: NaiveDate,
    cli: &Cli,
    sp3: &mut Sp3Reader,
    clk: &mut ClkReader,
) -> Result<Vec<serde_json::Value>> {
    if cli.product_padding_minutes == 0 {
        return Ok(Vec::new());
    }
    let midnight = Epoch::from_str(&format!("{date}T00:00:00 GPST"))
        .with_context(|| format!("Cannot represent GPS day boundary for {date}"))?;
    let next_midnight = midnight + Duration::from_seconds(86_400.0);
    let padding = Duration::from_seconds(f64::from(cli.product_padding_minutes) * 60.0);
    let mut manifest = Vec::new();

    for (side, adjacent_date, start, end) in [
        ("before", date.pred_opt(), midnight - padding, midnight),
        (
            "after",
            date.succ_opt(),
            next_midnight,
            next_midnight + padding,
        ),
    ] {
        let Some(adjacent_date) = adjacent_date else {
            continue;
        };
        let orbit = find_optional_input_file(&cli.input_dir, adjacent_date, "_01D_05M_ORB.SP3")?;
        let clock = find_optional_input_file(&cli.input_dir, adjacent_date, "_01D_30S_CLK.CLK")?;
        if orbit.is_none() || clock.is_none() {
            eprintln!(
                "[!] {date}: incomplete {side} boundary context for {adjacent_date} (orbit: {}, clock: {})",
                if orbit.is_some() { "found" } else { "missing" },
                if clock.is_some() { "found" } else { "missing" }
            );
        }
        if let Some(path) = orbit {
            let samples = sp3
                .extend_from_file(&path, start, end)
                .with_context(|| format!("Cannot load adjacent orbit file {}", path.display()))?;
            manifest.push(json!({
                "processing_date": date.to_string(),
                "side": side,
                "type": "orbit",
                "path": path.display().to_string(),
                "samples_added": samples,
            }));
        }
        if let Some(path) = clock {
            let samples = clk
                .extend_from_file(&path, start, end)
                .with_context(|| format!("Cannot load adjacent clock file {}", path.display()))?;
            manifest.push(json!({
                "processing_date": date.to_string(),
                "side": side,
                "type": "clock",
                "path": path.display().to_string(),
                "samples_added": samples,
            }));
        }
    }
    Ok(manifest)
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
    find_optional_input_file(input_dir, date, suffix)?.with_context(|| {
        format!(
            "Missing input file for {date} matching *_{:04}{:03}0000_*{suffix} in {}",
            date.year(),
            date.ordinal(),
            input_dir.display()
        )
    })
}

fn find_optional_input_file(
    input_dir: &Path,
    date: NaiveDate,
    suffix: &str,
) -> Result<Option<PathBuf>> {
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
        1 => Ok(matches.pop()),
        0 => Ok(None),
        _ => bail!(
            "Multiple input files for {date} matching *{date_stamp}*{suffix} in {}",
            input_dir.display()
        ),
    }
}
