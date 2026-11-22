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
        Ok(())
    }
}

fn parse_date(value: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| format!("invalid date '{value}'; expected YYYY-MM-DD"))
}
