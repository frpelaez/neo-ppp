use std::{collections::HashMap, path::Path};

use rinex::{
    clock::{ClockProfileType, ClockType},
    prelude::*,
};

use crate::io::error::IoError;

/// Precise satellite clock biases indexed by satellite and epoch.
pub struct ClkReader {
    satellite_biases: HashMap<SV, Vec<(Epoch, f64)>>,
}

impl ClkReader {
    /// Open and index AS (satellite) records from a RINEX clock file.
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self, IoError> {
        Ok(Self {
            satellite_biases: Self::read_biases(path)?,
        })
    }

    /// Add satellite clock samples within an adjacent-day context window.
    pub fn extend_from_file<P: AsRef<Path>>(
        &mut self,
        path: P,
        start: Epoch,
        end: Epoch,
    ) -> Result<usize, IoError> {
        let adjacent = Self::read_biases(path)?;
        Ok(self.append_window(adjacent, start, end))
    }

    fn append_window(
        &mut self,
        adjacent: HashMap<SV, Vec<(Epoch, f64)>>,
        start: Epoch,
        end: Epoch,
    ) -> usize {
        let mut added = 0;
        for (sv, samples) in adjacent {
            let existing = self.satellite_biases.entry(sv).or_default();
            let original_len = existing.len();
            existing.extend(
                samples
                    .into_iter()
                    .filter(|(epoch, _)| *epoch >= start && *epoch <= end),
            );
            existing.sort_by_key(|(epoch, _)| *epoch);
            existing.dedup_by_key(|(epoch, _)| *epoch);
            added += existing.len() - original_len;
        }
        added
    }

    fn read_biases<P: AsRef<Path>>(path: P) -> Result<HashMap<SV, Vec<(Epoch, f64)>>, IoError> {
        let rinex =
            Rinex::from_file(path.as_ref()).map_err(|e| IoError::RinexParse(e.to_string()))?;
        if !rinex.is_clock_rinex() {
            return Err(IoError::UnexpectedRinexType);
        }

        let mut satellite_biases: HashMap<SV, Vec<(Epoch, f64)>> = HashMap::new();
        if let Some(record) = rinex.record.as_clock() {
            for (&epoch, profiles) in record {
                for (key, profile) in profiles {
                    if key.profile_type == ClockProfileType::AS
                        && let ClockType::SV(sv) = &key.clock_type
                        && profile.bias.is_finite()
                    {
                        satellite_biases
                            .entry(*sv)
                            .or_default()
                            .push((epoch, profile.bias));
                    }
                }
            }
        }
        if satellite_biases.is_empty() {
            return Err(IoError::InvalidHeader(
                "clock file contains no AS satellite bias records".to_string(),
            ));
        }
        for samples in satellite_biases.values_mut() {
            samples.sort_unstable_by_key(|(epoch, _)| *epoch);
        }
        Ok(satellite_biases)
    }

    /// Exact satellite clock bias [seconds] at an epoch.
    pub fn get_satellite_clock_bias(&self, epoch: Epoch, sv: SV) -> Option<f64> {
        let samples = self.satellite_biases.get(&sv)?;
        let index = samples
            .binary_search_by_key(&epoch, |(sample_epoch, _)| *sample_epoch)
            .ok()?;
        Some(samples[index].1)
    }

    /// Linearly interpolate a satellite clock bias [seconds] between samples at most 60 s apart.
    pub fn interpolate_satellite_clock_bias(&self, epoch: Epoch, sv: SV) -> Option<f64> {
        let samples = self.satellite_biases.get(&sv)?;
        match samples.binary_search_by_key(&epoch, |(sample_epoch, _)| *sample_epoch) {
            Ok(index) => Some(samples[index].1),
            Err(index) if index > 0 && index < samples.len() => {
                let (before_epoch, before_bias) = samples[index - 1];
                let (after_epoch, after_bias) = samples[index];
                let interval_s = (after_epoch - before_epoch).to_seconds();
                if !(0.0..=60.0).contains(&interval_s) || interval_s == 0.0 {
                    return None;
                }
                let fraction = (epoch - before_epoch).to_seconds() / interval_s;
                Some(before_bias + fraction * (after_bias - before_bias))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ClkReader;
    use rinex::prelude::{Duration, Epoch, SV};
    use std::{collections::HashMap, str::FromStr};

    #[test]
    fn interpolates_satellite_bias_but_rejects_gaps_and_missing_satellites() {
        let t0 = Epoch::from_str("2026-09-01T00:00:00 GPST").unwrap();
        let satellite = SV::from_str("G02").unwrap();
        let other = SV::from_str("G03").unwrap();
        let reader = ClkReader {
            satellite_biases: HashMap::from([(
                satellite,
                vec![
                    (t0, 1.0e-4),
                    (t0 + Duration::from_seconds(30.0), 2.0e-4),
                    (t0 + Duration::from_seconds(120.0), 3.0e-4),
                ],
            )]),
        };

        assert_eq!(reader.get_satellite_clock_bias(t0, satellite), Some(1.0e-4));
        assert!(
            (reader
                .interpolate_satellite_clock_bias(t0 + Duration::from_seconds(15.0), satellite)
                .unwrap()
                - 1.5e-4)
                .abs()
                < 1e-12
        );
        assert!(
            reader
                .interpolate_satellite_clock_bias(t0 + Duration::from_seconds(60.0), satellite)
                .is_none()
        );
        assert!(reader.interpolate_satellite_clock_bias(t0, other).is_none());
    }

    #[test]
    fn adjacent_samples_interpolate_across_midnight_without_overwriting_current() {
        let midnight = Epoch::from_str("2026-09-02T00:00:00 GPST").unwrap();
        let satellite = SV::from_str("G02").unwrap();
        let mut reader = ClkReader {
            satellite_biases: HashMap::from([(satellite, vec![(midnight, 2.0e-4)])]),
        };
        let added = reader.append_window(
            HashMap::from([(
                satellite,
                vec![
                    (midnight - Duration::from_seconds(30.0), 1.0e-4),
                    (midnight, 9.0e-4),
                    (midnight - Duration::from_seconds(3600.0), 0.0),
                ],
            )]),
            midnight - Duration::from_seconds(60.0),
            midnight,
        );
        assert_eq!(added, 1);
        assert_eq!(
            reader.get_satellite_clock_bias(midnight, satellite),
            Some(2.0e-4)
        );
        let bias = reader
            .interpolate_satellite_clock_bias(midnight - Duration::from_seconds(15.0), satellite)
            .unwrap();
        assert!((bias - 1.5e-4).abs() < 1e-12);
    }
}
