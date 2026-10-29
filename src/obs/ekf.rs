use nalgebra::Vector3;

/// Container holding the measurement innovation (residual) and design matrix row
/// for a single satellite observation.
#[derive(Debug, Clone)]
pub struct SatelliteMeasurementUpdate {
    /// Innovation scalar (Observed minus Computed) in meters
    pub innovation: f64,
    /// Design matrix row vector corresponding to [dx, dy, dz, dt_rx, ztd]
    pub h_row: Vector3<f64>, // For spatial position components (-LOS)
    pub clock_coeff: f64, // Coefficient for receiver clock (typically 1.0)
    pub tropo_coeff: f64, // Mapping function coefficient for troposphere
}

/// Computes the innovation (residual) and design components for a pseudorange observation (P3).
#[allow(clippy::too_many_arguments)]
pub fn compute_pseudorange_innovation(
    p3_measured: f64,
    geometric_range: f64,
    sat_clock_meters: f64,
    rel_correction_meters: f64,
    tropo_delay: f64,
    predicted_rx_clock: f64,
    los_vector: &Vector3<f64>,
    elevation_rad: f64,
) -> SatelliteMeasurementUpdate {
    // Compute the modeled (computed) pseudorange distance
    // h(x) = rho + c*dt_sat - c*dt_rel + Tropo + c*dt_rx
    let computed_range = geometric_range
        + sat_clock_meters
        + rel_correction_meters
        + tropo_delay
        + predicted_rx_clock;

    // Innovation (y = z - h(x))
    let innovation = p3_measured - computed_range;

    // Partial derivatives with respect to receiver position [x, y, z] yield -LOS vector
    let h_row = -(*los_vector);
    let clock_coeff = 1.0;

    // Tropospheric mapping function coefficient (1.0 / sin(elevation))
    let tropo_coeff = if elevation_rad > 0.0 {
        1.0 / elevation_rad.sin()
    } else {
        1.0
    };

    SatelliteMeasurementUpdate {
        innovation,
        h_row,
        clock_coeff,
        tropo_coeff,
    }
}
