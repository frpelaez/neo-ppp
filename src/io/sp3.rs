use nalgebra::Vector3;
use sp3::prelude::*;
use std::path::Path;

use crate::io::error::IoError;

/// Wrapper for reads on SP3 precise orbits
pub struct Sp3Reader {
    parsed: SP3,
}

impl Sp3Reader {
    /// Open and parse a precise orbit file
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self, IoError> {
        let parsed = SP3::from_file(path.as_ref())
            .map_err(|e| IoError::RinexParse(format!("Error reading SP3: {}", e)))?;

        Ok(Self { parsed })
    }

    /// Add orbit samples within an adjacent-day context window. Existing samples win on overlap.
    pub fn extend_from_file<P: AsRef<Path>>(
        &mut self,
        path: P,
        start: Epoch,
        end: Epoch,
    ) -> Result<usize, IoError> {
        let adjacent = SP3::from_file(path.as_ref())
            .map_err(|e| IoError::RinexParse(format!("Error reading SP3: {e}")))?;
        self.append_window(adjacent, start, end)
    }

    fn append_window(&mut self, adjacent: SP3, start: Epoch, end: Epoch) -> Result<usize, IoError> {
        if self.parsed.header.agency != adjacent.header.agency
            || self.parsed.header.timescale != adjacent.header.timescale
            || self.parsed.header.coord_system != adjacent.header.coord_system
        {
            return Err(IoError::InvalidHeader(
                "adjacent SP3 product has a different provider, timescale, or reference frame"
                    .to_string(),
            ));
        }
        let mut added = 0;
        for (key, entry) in adjacent.data {
            if key.epoch >= start
                && key.epoch <= end
                && let std::collections::btree_map::Entry::Vacant(slot) =
                    self.parsed.data.entry(key)
            {
                slot.insert(entry);
                added += 1;
            }
        }
        Ok(added)
    }

    /// Get the ECEF position [meters] of a satellite at an epoch using Lagrange interpolation with 11 points
    pub fn get_satellite_position(&self, epoch: Epoch, sv: SV) -> Result<Vector3<f64>, IoError> {
        match self
            .parsed
            .satellite_position_lagrangian_11_interpolation(sv, epoch)
        {
            Some((x, y, z)) => Ok(Vector3::new(x, y, z) * 1000.0),
            None => Err(IoError::RinexParse(format!(
                "Error interpolating SP3 position for {} at epoch {}",
                sv, epoch
            ))),
        }
    }

    /// Estimate ECEF velocity [m/s] from interpolated positions 30 seconds before and after
    /// the requested epoch. Position-only SP3 products do not provide velocity records.
    pub fn get_satellite_velocity(&self, epoch: Epoch, sv: SV) -> Result<Vector3<f64>, IoError> {
        const HALF_WINDOW_S: f64 = 30.0;
        let offset = Duration::from_seconds(HALF_WINDOW_S);
        let before = self.get_satellite_position(epoch - offset, sv)?;
        let after = self.get_satellite_position(epoch + offset, sv)?;
        Ok((after - before) / (2.0 * HALF_WINDOW_S))
    }
}

#[cfg(test)]
mod tests {
    use super::Sp3Reader;
    use sp3::prelude::{Duration, Epoch, SP3, SP3Entry, SP3Key, SV};
    use std::str::FromStr;

    #[test]
    fn adjacent_samples_restore_interpolation_at_midnight() {
        let midnight = Epoch::from_str("2026-09-02T00:00:00 GPST").unwrap();
        let sv = SV::from_str("G02").unwrap();
        let mut current = SP3::default();
        let mut previous = SP3::default();
        for offset in -7..=7 {
            let epoch = midnight + Duration::from_seconds(f64::from(offset) * 300.0);
            let entry = SP3Entry {
                position_km: (20_000.0 + f64::from(offset), 10_000.0, 15_000.0),
                velocity_km_s: None,
                predicted_orbit: false,
                maneuver: false,
                clock_event: false,
                predicted_clock: false,
                clock_us: None,
                clock_drift_ns: None,
            };
            let target = if offset < 0 {
                &mut previous
            } else {
                &mut current
            };
            target.data.insert(SP3Key { sv, epoch }, entry);
        }
        let mut reader = Sp3Reader { parsed: current };
        assert!(reader.get_satellite_position(midnight, sv).is_err());
        let added = reader
            .append_window(
                previous,
                midnight - Duration::from_seconds(3600.0),
                midnight,
            )
            .unwrap();
        assert_eq!(added, 7);
        assert!(reader.get_satellite_position(midnight, sv).is_ok());
        assert!(reader.get_satellite_velocity(midnight, sv).is_ok());
    }
}
