use nalgebra::Vector3;

use crate::{
    constants::{EARTH_ANGULAR_VELOCITY, WGS84_FLATTENING, WGS84_SEMI_MAJOR_AXIS},
    io::ApproxPosition,
};

/// WGS84 coordinates of a receiver, derived from its ECEF position.
#[derive(Debug, Clone, Copy)]
pub struct ReceiverGeodetic {
    pub latitude_rad: f64,
    pub longitude_rad: f64,
    pub height_m: f64,
}

/// Converts an ECEF position to WGS84 latitude, longitude, and ellipsoidal height.
pub fn ecef_to_geodetic(pos: &ApproxPosition) -> Option<ReceiverGeodetic> {
    if !pos.x.is_finite() || !pos.y.is_finite() || !pos.z.is_finite() {
        return None;
    }

    let a = WGS84_SEMI_MAJOR_AXIS;
    let b = a * (1.0 - WGS84_FLATTENING);
    let e2 = 1.0 - b * b / (a * a);
    let ep2 = a * a / (b * b) - 1.0;
    let p = pos.x.hypot(pos.y);
    if p == 0.0 {
        if pos.z == 0.0 {
            return None;
        }
        return Some(ReceiverGeodetic {
            latitude_rad: pos.z.signum() * std::f64::consts::FRAC_PI_2,
            longitude_rad: 0.0,
            height_m: pos.z.abs() - b,
        });
    }

    let longitude_rad = pos.y.atan2(pos.x);
    let theta = (pos.z * a).atan2(p * b);
    let latitude_rad =
        (pos.z + ep2 * b * theta.sin().powi(3)).atan2(p - e2 * a * theta.cos().powi(3));
    let n = a / (1.0 - e2 * latitude_rad.sin().powi(2)).sqrt();
    let height_m = p / latitude_rad.cos() - n;

    Some(ReceiverGeodetic {
        latitude_rad,
        longitude_rad,
        height_m,
    })
}

/// Satellite elevation above the receiver's local WGS84 ellipsoid horizon.
pub fn elevation_from_los(receiver: &ReceiverGeodetic, los: &Vector3<f64>) -> f64 {
    let (sin_lat, cos_lat) = receiver.latitude_rad.sin_cos();
    let (sin_lon, cos_lon) = receiver.longitude_rad.sin_cos();
    let up = Vector3::new(cos_lat * cos_lon, cos_lat * sin_lon, sin_lat);
    up.dot(los).clamp(-1.0, 1.0).asin()
}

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
/// orbital position of a satellite at signal transmission using SP3. Corrects Earth rotation
/// over the supplied signal travel time using the Sagnac rotation.
pub fn compute_geometry(
    rx_pos: &ApproxPosition,
    sat_pos: &Vector3<f64>,
    travel_time_s: f64,
) -> SatGeometry {
    let r_rx = Vector3::new(rx_pos.x, rx_pos.y, rx_pos.z);
    let alpha = EARTH_ANGULAR_VELOCITY * travel_time_s;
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
        rotated_sat_pos: sat_pos_rot,
    }
}

#[cfg(test)]
mod tests {
    use super::{compute_geometry, ecef_to_geodetic, elevation_from_los};
    use crate::{
        constants::{WGS84_FLATTENING, WGS84_SEMI_MAJOR_AXIS},
        io::ApproxPosition,
    };
    use nalgebra::Vector3;

    #[test]
    fn wgs84_equator_and_pole_have_expected_height_and_latitude() {
        let a = WGS84_SEMI_MAJOR_AXIS;
        let b = a * (1.0 - WGS84_FLATTENING);
        let equator = ecef_to_geodetic(&ApproxPosition::new(a + 500.0, 0.0, 0.0)).unwrap();
        let pole = ecef_to_geodetic(&ApproxPosition::new(0.0, 0.0, b + 1000.0)).unwrap();

        assert!(equator.latitude_rad.abs() < 1e-12);
        assert!((equator.height_m - 500.0).abs() < 1e-6);
        assert!((pole.latitude_rad - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert!((pole.height_m - 1000.0).abs() < 1e-6);
    }

    #[test]
    fn elevation_is_measured_from_local_horizon() {
        let receiver =
            ecef_to_geodetic(&ApproxPosition::new(WGS84_SEMI_MAJOR_AXIS, 0.0, 0.0)).unwrap();
        assert!(
            (elevation_from_los(&receiver, &Vector3::new(1.0, 0.0, 0.0))
                - std::f64::consts::FRAC_PI_2)
                .abs()
                < 1e-12
        );
        assert!(elevation_from_los(&receiver, &Vector3::new(0.0, 1.0, 0.0)).abs() < 1e-12);
    }

    #[test]
    fn geometry_returns_the_earth_rotation_adjusted_satellite_position() {
        let satellite = Vector3::new(20_000_000.0, 0.0, 0.0);
        let geometry = compute_geometry(&ApproxPosition::new(0.0, 0.0, 0.0), &satellite, 0.07);

        assert!(geometry.rotated_sat_pos.y < 0.0);
        assert!((geometry.rotated_sat_pos.norm() - satellite.norm()).abs() < 1e-6);
        assert!((geometry.range - geometry.rotated_sat_pos.norm()).abs() < 1e-6);
    }
}
