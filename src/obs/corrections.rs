use crate::constants::*;
use nalgebra::Vector3;

/// Container for prior corrections applied to observations
#[derive(Debug, Clone, Copy, Default)]
pub struct PrioriCorrections {
    /// Modelled slant tropospheric delay in meters
    pub tropospheric_delay: f64,
    /// Relativistic effect correction for satellite's clock in seconds
    pub relativistic_clock_correction: f64,
}

/// Computes a Saastamoinen prior delay using WGS84 latitude, ellipsoidal height, and elevation.
/// Pressure and vapor pressure come from a standard atmosphere with assumed 50% humidity.
pub fn compute_tropospheric_delay(
    latitude_rad: f64,
    height_meters: f64,
    elevation_rad: f64,
) -> f64 {
    if elevation_rad <= 0.0 {
        return 0.0;
    }

    // The standard-atmosphere approximation is intended for near-surface receivers.
    let model_height = height_meters.clamp(-500.0, 10_000.0);
    let pressure =
        STD_PRESSURE * (1.0 - BAROMETRIC_LAPSE_RATE * model_height).powf(BAROMETRIC_EXPONENT);
    let temperature_celsius = STD_TEMPERATURE - STD_TEMPERATURE_LAPSE_RATE * model_height;
    let temperature_kelvin = temperature_celsius + KELVIN_OFFSET;
    let saturation_vapor_pressure =
        6.108 * (17.15 * temperature_celsius / (234.7 + temperature_celsius)).exp();
    let vapor_pressure = STD_RELATIVE_HUMIDITY * saturation_vapor_pressure;

    let zhd = (SAASTAMOINEN_HYDRO_COEFF * pressure)
        / (1.0
            - SAASTAMOINEN_GRAVITY_CORR * (2.0 * latitude_rad).cos()
            - SAASTAMOINEN_HEIGHT_CORR * (model_height / 1000.0));

    let zwd = SAASTAMOINEN_WET_COEFF
        * (SAASTAMOINEN_WET_CONST / temperature_kelvin + 0.05)
        * vapor_pressure;

    let zenith_total_delay = zhd + zwd;
    let mapping_function = 1.0 / elevation_rad.sin();

    zenith_total_delay * mapping_function
}

/// Computes the relativistic correction to the satellite clock bias due to orbit eccentricity.
/// A positive result is subtracted from the modeled pseudorange with the satellite clock bias.
pub fn compute_relativistic_correction(pos: &Vector3<f64>, vel: &Vector3<f64>) -> f64 {
    // dt_rel = -2 * (r · v) / c^2
    -2.0 * pos.dot(vel) / (SPEED_OF_LIGHT * SPEED_OF_LIGHT)
}

/// Computes priori corrections from stations height and satellite's elevation, position and
/// velocity in ECEF
pub fn compute_prior_corrections(
    latitude_rad: f64,
    height_m: f64,
    elevation_rad: f64,
    pos: &Vector3<f64>,
    vel: &Vector3<f64>,
) -> PrioriCorrections {
    PrioriCorrections {
        tropospheric_delay: compute_tropospheric_delay(latitude_rad, height_m, elevation_rad),
        relativistic_clock_correction: compute_relativistic_correction(pos, vel),
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_relativistic_correction, compute_tropospheric_delay};
    use nalgebra::Vector3;

    #[test]
    fn standard_atmosphere_delay_decreases_with_height_and_increases_at_low_elevation() {
        let zenith_sea_level = compute_tropospheric_delay(0.0, 0.0, std::f64::consts::FRAC_PI_2);
        let zenith_at_1km = compute_tropospheric_delay(0.0, 1000.0, std::f64::consts::FRAC_PI_2);
        let low_elevation = compute_tropospheric_delay(0.0, 0.0, std::f64::consts::FRAC_PI_6);

        assert!((2.0..3.0).contains(&zenith_sea_level));
        assert!(zenith_at_1km < zenith_sea_level);
        assert!((low_elevation / zenith_sea_level - 2.0).abs() < 1e-12);
    }

    #[test]
    fn radial_velocity_sets_relativistic_clock_correction_sign() {
        let position = Vector3::new(20_000_000.0, 0.0, 0.0);
        let outward_velocity = Vector3::new(100.0, 0.0, 0.0);
        let correction = compute_relativistic_correction(&position, &outward_velocity);

        assert!(correction < 0.0);
        assert!((correction * crate::constants::SPEED_OF_LIGHT + 13.342_563_8).abs() < 1e-6);
    }
}
