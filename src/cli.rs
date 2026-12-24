use std::path::PathBuf;

use anyhow::{Result, bail};
use chrono::NaiveDate;
use clap::Parser;

/// Process GNSS observations over an inclusive date range.
#[derive(Debug, Parser)]
#[command(version, about)]
pub struct Cli {
    /// First observation date (YYYY-MM-DD).
    #[arg(short, long, value_parser = parse_date)]
    pub start_date: NaiveDate,

    /// Last observation date (YYYY-MM-DD), inclusive.
    #[arg(short, long, value_parser = parse_date)]
    pub end_date: NaiveDate,

    /// Directory containing the observation, SP3, and CLK files.
    #[arg(short, long)]
    pub input_dir: PathBuf,

    /// YAML station registry; selected station is matched to the RINEX marker.
    #[arg(long, default_value = "stations.yaml")]
    pub station_metadata: PathBuf,

    /// YAML processing configuration (signal definitions and estimator settings).
    #[arg(long, default_value = "config/global.yaml")]
    pub config: PathBuf,

    /// Parent directory for a new run-specific export directory.
    #[arg(short, long, default_value = "results")]
    pub output_dir: PathBuf,

    /// Minutes of adjacent-day orbit and clock data to load at each day boundary (0 disables).
    #[arg(long, default_value_t = 60)]
    pub product_padding_minutes: u32,

    /// Surveyed receiver ECEF coordinates in meters (X Y Z).
    #[arg(long, num_args = 3, value_names = ["X", "Y", "Z"])]
    pub reference_ecef: Option<Vec<f64>>,

    /// Three-dimensional error threshold used to measure convergence [m].
    #[arg(long, default_value_t = 1.0)]
    pub convergence_threshold_m: f64,

    /// Consecutive solved epochs required below the convergence threshold.
    #[arg(long, default_value_t = 20)]
    pub convergence_window_epochs: usize,
}

impl Cli {
    pub fn validate(&self) -> Result<()> {
        if self.end_date < self.start_date {
            bail!("end date must be on or after start date");
        }
        if !self.input_dir.is_dir() {
            bail!(
                "input directory does not exist: {}",
                self.input_dir.display()
            );
        }
        if !self.station_metadata.is_file() {
            bail!("station metadata file does not exist: {}", self.station_metadata.display());
        }
        if !self.config.is_file() {
            bail!("processing config file does not exist: {}", self.config.display());
        }
        if let Some(reference) = &self.reference_ecef
            && (reference.len() != 3 || reference.iter().any(|value| !value.is_finite()))
        {
            bail!("reference ECEF coordinates must be three finite numbers");
        }
        if !self.convergence_threshold_m.is_finite() || self.convergence_threshold_m <= 0.0 {
            bail!("convergence threshold must be a positive finite distance");
        }
        if self.convergence_window_epochs == 0 {
            bail!("convergence window must contain at least one epoch");
        }
        if self.product_padding_minutes > 1440 {
            bail!("product padding cannot exceed one day (1440 minutes)");
        }
        Ok(())
    }
}

fn parse_date(value: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| format!("invalid date '{value}'; expected YYYY-MM-DD"))
}
