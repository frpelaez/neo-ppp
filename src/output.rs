use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use rinex::prelude::Epoch;
use serde_json::{Value, json};

use crate::io::ApproxPosition;

/// One row for every observation epoch, including epochs without a filter update.
pub struct EpochRecord {
    pub index: usize,
    pub epoch: String,
    pub status: &'static str,
    pub code_count: usize,
    pub phase_count: usize,
    pub phase_resets: usize,
    pub x_m: f64,
    pub y_m: f64,
    pub z_m: f64,
    pub receiver_clock_m: f64,
    pub zenith_delay_residual_m: f64,
    pub sigma_x_m: f64,
    pub sigma_y_m: f64,
    pub sigma_z_m: f64,
    pub prefit_code_rms_m: Option<f64>,
    pub prefit_phase_rms_m: Option<f64>,
    pub position_error_3d_m: Option<f64>,
    pub processing_ms: f64,
}

/// One row for every GPS satellite seen in an epoch.
pub struct ObservationRecord {
    pub epoch_index: usize,
    pub epoch: String,
    pub satellite: String,
    pub status: &'static str,
    pub used_in_solution: bool,
    pub p3_m: Option<f64>,
    pub l3_m: Option<f64>,
    pub elevation_deg: Option<f64>,
    pub snr_l1_dbhz: Option<f64>,
    pub snr_l2_dbhz: Option<f64>,
    pub loss_of_lock: Option<bool>,
    pub geometry_free_m: Option<f64>,
    pub prefit_code_residual_m: Option<f64>,
    pub prefit_phase_residual_m: Option<f64>,
    pub ambiguity_reset: bool,
}

pub struct RunExporter {
    pub run_dir: PathBuf,
    epochs: BufWriter<File>,
    observations: BufWriter<File>,
}

impl RunExporter {
    pub fn new(root: &Path, start: NaiveDate, end: NaiveDate) -> Result<Self> {
        fs::create_dir_all(root)
            .with_context(|| format!("Cannot create output directory {}", root.display()))?;
        let timestamp_ms = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        let prefix = format!(
            "{}-{}-{}-{}",
            start.to_string().replace('-', ""),
            end.to_string().replace('-', ""),
            timestamp_ms,
            std::process::id()
        );
        let mut run_dir = None;
        for suffix in 0..100 {
            let candidate = root.join(format!("{prefix}-{suffix}"));
            match fs::create_dir(&candidate) {
                Ok(()) => {
                    run_dir = Some(candidate);
                    break;
                }
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error.into()),
            }
        }
        let run_dir = run_dir.context("Could not allocate a unique run directory")?;
        let mut exporter = Self {
            epochs: BufWriter::new(File::create(run_dir.join("epochs.csv"))?),
            observations: BufWriter::new(File::create(run_dir.join("observations.csv"))?),
            run_dir,
        };
        write_csv_record(
            &mut exporter.epochs,
            &[
                "epoch_index",
                "epoch_gpst",
                "status",
                "code_count",
                "phase_count",
                "phase_resets",
                "x_m",
                "y_m",
                "z_m",
                "receiver_clock_m",
                "zenith_delay_residual_m",
                "sigma_x_m",
                "sigma_y_m",
                "sigma_z_m",
                "prefit_code_rms_m",
                "prefit_phase_rms_m",
                "position_error_3d_m",
                "processing_ms",
            ],
        )?;
        write_csv_record(
            &mut exporter.observations,
            &[
                "epoch_index",
                "epoch_gpst",
                "satellite",
                "status",
                "used_in_solution",
                "p3_m",
                "l3_m",
                "elevation_deg",
                "snr_l1_dbhz",
                "snr_l2_dbhz",
                "loss_of_lock",
                "geometry_free_m",
                "prefit_code_residual_m",
                "prefit_phase_residual_m",
                "ambiguity_reset",
            ],
        )?;
        Ok(exporter)
    }

    pub fn write_epoch(&mut self, row: &EpochRecord) -> Result<()> {
        write_csv_record(
            &mut self.epochs,
            &[
                row.index.to_string(),
                row.epoch.clone(),
                row.status.to_string(),
                row.code_count.to_string(),
                row.phase_count.to_string(),
                row.phase_resets.to_string(),
                row.x_m.to_string(),
                row.y_m.to_string(),
                row.z_m.to_string(),
                row.receiver_clock_m.to_string(),
                row.zenith_delay_residual_m.to_string(),
                row.sigma_x_m.to_string(),
                row.sigma_y_m.to_string(),
                row.sigma_z_m.to_string(),
                optional_number(row.prefit_code_rms_m),
                optional_number(row.prefit_phase_rms_m),
                optional_number(row.position_error_3d_m),
                row.processing_ms.to_string(),
            ],
        )?;
        Ok(())
    }

    pub fn write_observation(&mut self, row: &ObservationRecord) -> Result<()> {
        write_csv_record(
            &mut self.observations,
            &[
                row.epoch_index.to_string(),
                row.epoch.clone(),
                row.satellite.clone(),
                row.status.to_string(),
                row.used_in_solution.to_string(),
                optional_number(row.p3_m),
                optional_number(row.l3_m),
                optional_number(row.elevation_deg),
                optional_number(row.snr_l1_dbhz),
                optional_number(row.snr_l2_dbhz),
                row.loss_of_lock
                    .map(|value| value.to_string())
                    .unwrap_or_default(),
                optional_number(row.geometry_free_m),
                optional_number(row.prefit_code_residual_m),
                optional_number(row.prefit_phase_residual_m),
                row.ambiguity_reset.to_string(),
            ],
        )?;
        Ok(())
    }

    pub fn finish(mut self, summary: &Value) -> Result<PathBuf> {
        self.epochs.flush()?;
        self.observations.flush()?;
        let summary_path = self.run_dir.join("summary.json");
        let mut file = BufWriter::new(File::create(&summary_path)?);
        serde_json::to_writer_pretty(&mut file, summary)?;
        file.write_all(b"\n")?;
        file.flush()?;
        Ok(self.run_dir)
    }
}

fn optional_number(value: Option<f64>) -> String {
    value.map(|number| number.to_string()).unwrap_or_default()
}

fn write_csv_record<S: AsRef<str>>(writer: &mut impl Write, fields: &[S]) -> Result<()> {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            writer.write_all(b",")?;
        }
        let field = field.as_ref();
        if field.contains([',', '"', '\n', '\r']) {
            writer.write_all(b"\"")?;
            writer.write_all(field.replace('"', "\"\"").as_bytes())?;
            writer.write_all(b"\"")?;
        } else {
            writer.write_all(field.as_bytes())?;
        }
    }
    writer.write_all(b"\n")?;
    Ok(())
}

pub fn position_error_3d_m(position: &ApproxPosition, reference: &[f64; 3]) -> f64 {
    (position.x - reference[0])
        .hypot(position.y - reference[1])
        .hypot(position.z - reference[2])
}

pub struct ConvergenceTracker {
    threshold_m: f64,
    window_epochs: usize,
    first_solved_epoch: Option<Epoch>,
    streak_start: Option<Epoch>,
    streak: usize,
    first_threshold_epoch: Option<Epoch>,
    confirmed_epoch: Option<Epoch>,
    later_exceedances: usize,
}

impl ConvergenceTracker {
    pub fn new(threshold_m: f64, window_epochs: usize) -> Result<Self> {
        if !threshold_m.is_finite() || threshold_m <= 0.0 || window_epochs == 0 {
            bail!("Invalid convergence criterion");
        }
        Ok(Self {
            threshold_m,
            window_epochs,
            first_solved_epoch: None,
            streak_start: None,
            streak: 0,
            first_threshold_epoch: None,
            confirmed_epoch: None,
            later_exceedances: 0,
        })
    }

    /// `None` means this epoch had no solution, which breaks a consecutive run.
    pub fn record(&mut self, epoch: Epoch, error_m: Option<f64>) {
        if let Some(error_m) = error_m {
            self.first_solved_epoch.get_or_insert(epoch);
            if error_m.is_finite() && error_m <= self.threshold_m {
                if self.streak == 0 {
                    self.streak_start = Some(epoch);
                }
                self.streak += 1;
                if self.streak == self.window_epochs && self.confirmed_epoch.is_none() {
                    self.first_threshold_epoch = self.streak_start;
                    self.confirmed_epoch = Some(epoch);
                }
                return;
            }
            if self.confirmed_epoch.is_some() {
                self.later_exceedances += 1;
            }
        }
        self.streak = 0;
        self.streak_start = None;
    }

    pub fn summary(&self) -> Value {
        match (
            self.first_solved_epoch,
            self.first_threshold_epoch,
            self.confirmed_epoch,
        ) {
            (Some(first), Some(start), Some(confirmed)) => json!({
                "reached": true,
                "first_epoch_within_threshold_gpst": start.to_string(),
                "confirmed_epoch_gpst": confirmed.to_string(),
                "time_to_confirmation_s": (confirmed - first).to_seconds(),
                "later_threshold_exceedances": self.later_exceedances,
            }),
            _ => json!({ "reached": false }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ConvergenceTracker, EpochRecord, RunExporter, write_csv_record};
    use chrono::NaiveDate;
    use rinex::prelude::{Duration, Epoch};
    use serde_json::json;
    use std::{fs, str::FromStr};

    #[test]
    fn exporter_writes_parseable_run_files() {
        let root = std::env::temp_dir().join(format!(
            "neo-ppp-output-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let day = NaiveDate::from_ymd_opt(2026, 9, 1).unwrap();
        let mut exporter = RunExporter::new(&root, day, day).unwrap();
        exporter
            .write_epoch(&EpochRecord {
                index: 0,
                epoch: "2026-09-01T00:00:00 GPST".into(),
                status: "solved",
                code_count: 4,
                phase_count: 0,
                phase_resets: 0,
                x_m: 1.0,
                y_m: 2.0,
                z_m: 3.0,
                receiver_clock_m: 0.0,
                zenith_delay_residual_m: 0.0,
                sigma_x_m: 0.1,
                sigma_y_m: 0.1,
                sigma_z_m: 0.1,
                prefit_code_rms_m: Some(2.5),
                prefit_phase_rms_m: None,
                position_error_3d_m: None,
                processing_ms: 1.0,
            })
            .unwrap();
        let run_dir = exporter.finish(&json!({"schema_version": 1})).unwrap();
        let epochs = fs::read_to_string(run_dir.join("epochs.csv")).unwrap();
        assert!(epochs.contains("epoch_index,epoch_gpst,status"));
        assert!(epochs.contains("0,2026-09-01T00:00:00 GPST,solved,4,0"));
        let observations = fs::read_to_string(run_dir.join("observations.csv")).unwrap();
        assert!(observations.starts_with("epoch_index,epoch_gpst,satellite"));
        let summary: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(run_dir.join("summary.json")).unwrap())
                .unwrap();
        assert_eq!(summary["schema_version"], 1);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn convergence_requires_consecutive_solved_epochs_and_records_later_excursions() {
        let start = Epoch::from_str("2026-09-01T00:00:00 GPST").unwrap();
        let mut tracker = ConvergenceTracker::new(1.0, 2).unwrap();
        tracker.record(start, Some(2.0));
        tracker.record(start + Duration::from_seconds(30.0), Some(0.5));
        tracker.record(start + Duration::from_seconds(60.0), None);
        tracker.record(start + Duration::from_seconds(90.0), Some(0.4));
        tracker.record(start + Duration::from_seconds(120.0), Some(0.3));
        tracker.record(start + Duration::from_seconds(150.0), Some(1.2));

        let summary = tracker.summary();
        assert_eq!(summary["reached"], true);
        assert_eq!(summary["time_to_confirmation_s"], 120.0);
        assert_eq!(summary["later_threshold_exceedances"], 1);
    }

    #[test]
    fn csv_escapes_quotes_and_commas() {
        let mut output = Vec::new();
        write_csv_record(&mut output, &["plain", "name, with \"quotes\""]).unwrap();
        assert_eq!(output, b"plain,\"name, with \"\"quotes\"\"\"\n");
    }
}
