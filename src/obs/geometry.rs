use nalgebra::Vector3;

use crate::{
    constants::{EARTH_ANGULAR_VELOCITY, SPEED_OF_LIGHT},
    io::ApproxPosition,
};

/// Result of a geometry calculation for a satellite at epoch
#[derive(Debug, Clone)]
pub struct SatGeometry {
    /// Corrected theoretical geometric distance (m)
    pub range: f64,
    /// LOS vector in ECEF (m)
    pub los: Vector3<f64>,
    /// Corrected satellite position in ECEF (m)
    pub rotated_sat_pos: Vector3<f64>,
}

/// Calculates the geometric distance and LOS vector between receiver position and the precise
/// orbital position of a satellite using SP3. Corrections to Earth rotation using Sagnac
pub fn compute_geometry(rx_pos: &ApproxPosition, sat_pos: &Vector3<f64>) -> SatGeometry {
    let r_rx = Vector3::new(rx_pos.x, rx_pos.y, rx_pos.z);

    let diff_initial = sat_pos - r_rx;
    let rho_approx = diff_initial.norm();
    let tau = rho_approx / SPEED_OF_LIGHT;

    let alpha = EARTH_ANGULAR_VELOCITY * tau;
    let cos_a = alpha.cos();
    let sin_a = alpha.sin();

    let x_rot = sat_pos.x * cos_a + sat_pos.y * sin_a;
    let y_rot = -sat_pos.x * sin_a + sat_pos.y * cos_a;
    let z_rot = sat_pos.z;

    let sat_pos_rot = Vector3::new(x_rot, y_rot, z_rot);

    let range_vector = sat_pos_rot - r_rx;
    let range = range_vector.norm();
    let los = range_vector / range;

    SatGeometry {
        range,
        los,
        rotated_sat_pos: *sat_pos,
    }
}
