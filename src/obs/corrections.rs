use crate::constants::*;
use nalgebra::Vector3;

/// Container for prior corrections applied to observations
#[derive(Debug, Clone, Copy, Default)]
pub struct PrioriCorrections {
    /// Modelled tropospheric delay (ZWD + projected ZWD) in meters
    pub tropospheric_delay: f64,
    /// Relativistic effect correction for satellite's clock in seconds
    pub relativistic_clock_correction: f64,
}

/// Computes the prior tropospheric delay using standard Saastamoinen's model
pub fn compute_tropospheric_delay(height_meters: f64, elevation_rad: f64) -> f64 {
    if elevation_rad <= 0.0 {
        return 0.0;
    }

    let pressure =
        STD_PRESSURE * (1.0 - BAROMETRIC_LAPSE_RATE * height_meters).powf(BAROMETRIC_EXPONENT);
    let temperature_kelvin = STD_TEMPERATURE + KELVIN_OFFSET;

    // Standard latitude for gravity computation
    let lat_rad = 40.0 * std::f64::consts::PI / 180.0;

    let zhd = (SAASTAMOINEN_HYDRO_COEFF * pressure)
        / (1.0
            - SAASTAMOINEN_GRAVITY_CORR * (2.0 * lat_rad).cos()
            - SAASTAMOINEN_HEIGHT_CORR * (height_meters / 1000.0));

    let zwd = SAASTAMOINEN_WET_COEFF * (SAASTAMOINEN_WET_CONST / temperature_kelvin) * 1.0;

    let zenith_total_delay = zhd + zwd;
    let mapping_function = 1.0 / elevation_rad.sin();

    zenith_total_delay * mapping_function
}

/// Computes the relativistic correction due to orbit eccentricity
pub fn compute_relativistic_correction(pos: &Vector3<f64>, vel: &Vector3<f64>) -> f64 {
    // dt_rel = -2 * (r · v) / c^2
    -2.0 * pos.dot(vel) / (SPEED_OF_LIGHT * SPEED_OF_LIGHT)
}

/// Computes priori corrections from stations height and satellite's elevation, position and
/// velocity in ECEF
pub fn compute_prior_corrections(
    height_m: f64,
    elevation_rad: f64,
    pos: &Vector3<f64>,
    vel: &Vector3<f64>,
) -> PrioriCorrections {
    PrioriCorrections {
        tropospheric_delay: compute_tropospheric_delay(height_m, elevation_rad),
        relativistic_clock_correction: compute_relativistic_correction(pos, vel),
    }
}
