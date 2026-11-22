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
