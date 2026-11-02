use rinex::clock::{ClockKey, ClockProfileType, ClockType};
use rinex::prelude::*;
use std::path::Path;

use crate::io::error::IoError;

/// Wrapper for reads on precise clock biases
pub struct ClkReader {
    parsed: Rinex,
}

impl ClkReader {
    /// Open and parse a clock file (RINEX .CLK)
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self, IoError> {
        let rinex =
            Rinex::from_file(path.as_ref()).map_err(|e| IoError::RinexParse(e.to_string()))?;

        if !rinex.is_clock_rinex() {
            return Err(IoError::UnexpectedRinexType);
        }

        Ok(Self { parsed: rinex })
    }

    /// Get the clock bias [seconds] of a satellite at epoch
    pub fn get_satellite_clock_bias(&self, epoch: Epoch, sv: SV) -> Option<f64> {
        let clock_record = self.parsed.record.as_clock()?;
        let epoch_data = clock_record.get(&epoch)?;

        let clock_type = ClockType::SV(sv);
        let profile_type = ClockProfileType::AR;
        let clock_key = ClockKey {
            clock_type,
            profile_type,
        };
        let target_data = epoch_data.get(&clock_key)?;

        Some(target_data.bias)
    }

    pub fn interpolate_satellite_clock_bias(&self, epoch: Epoch, sv: SV) -> Option<f64> {
        if let Some(bias) = self.get_satellite_clock_bias(epoch, sv) {
            return Some(bias);
        }

        let clock_record = self.parsed.record.as_clock()?;

        let clock_type = ClockType::SV(sv);
        let profile_type = ClockProfileType::AR;
        let clock_key = ClockKey {
            clock_type,
            profile_type,
        };

        let mut prev: Option<(Epoch, f64)> = None;
        let mut next: Option<(Epoch, f64)> = None;

        for (&ep, epoch_data) in clock_record {
            if let Some(clock_profile) = epoch_data.get(&clock_key) {
                if ep <= epoch {
                    prev = Some((ep, clock_profile.bias));
                } else if ep > epoch && next.is_none() {
                    next = Some((ep, clock_profile.bias));
                    break;
                }
            }
        }

        match (prev, next) {
            (Some((t1, b1)), Some((t2, b2))) => {
                let dt_total = (t2 - t1).to_seconds();
                if dt_total <= 0.0 {
                    return Some(b1);
                }
                let dt = (epoch - t1).to_seconds();
                let alpha = dt / dt_total;

                Some(b1 + alpha * (b2 - b1))
            }
            _ => None,
        }
    }
}
