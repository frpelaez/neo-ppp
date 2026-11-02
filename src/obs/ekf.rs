use nalgebra::{DMatrix, DVector, Vector3};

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

/// Container holding the assembled global measurement innovation vector and design matrix for an
/// entire epoch
#[derive(Debug, Clone)]
pub struct EpochMeasurementSystem {
    /// Innovation vector y = z - h(x), size [m x 1], m = number of sats
    pub innovation_vector: DVector<f64>,
    /// Design matrix, size [m x 5] holding rows [dx, dy, dz, dt_rx, ztd]
    pub design_matrix: DMatrix<f64>,
}

/// Extended Kalman Filter (EKF) estimator for PPP
#[derive(Debug, Clone)]
pub struct ExtendedKalmanFilter {
    /// State vector x = {dx, dy, dz, c·dt_rx, ztd}^T
    pub state: DVector<f64>,
    /// Error covariance matrix P, size n x n, m = number of states (size of x)
    pub covariance: DMatrix<f64>,
}

impl ExtendedKalmanFilter {
    /// Initialize the EKF with a given state vector and covariance matrix
    pub fn new(initial_state: DVector<f64>, initial_covariance: DMatrix<f64>) -> Self {
        Self {
            state: initial_state,
            covariance: initial_covariance,
        }
    }

    /// Time Update (Predictor step of EKF)
    /// Propagates the state forward in time and adds proces noise (`Q` matrix)
    /// For a static or kinematic station, position is modeled as a constant/random walk,
    /// receiver clock as white noise and troposphere as a random walk
    pub fn predict(&mut self, process_noise_q: &DMatrix<f64>) {
        // The state transmision matrix is typically an Identity for position, clock and
        // troposphere, might change when we introduce phase ambiguities
        let n_states = self.state.nrows();
        let f_matrix = DMatrix::identity(n_states, n_states);

        // x_{k|k-1} = F * x_{k-1|k-1} (state unchanged under statick assumption)
        self.state = &f_matrix * &self.state;
        // P_{k|k-1} = F * P_{k-1|k-1} * F^T + Q
        self.covariance = &f_matrix * &self.covariance * f_matrix.transpose() + process_noise_q;
    }

    /// Measurement Update (Correction step of EKF)
    /// Incorporates the epoch's measurement system (innovation `y` and design `H`) and measurement
    /// noise (R matrix)
    pub fn correct(
        &mut self,
        system: &EpochMeasurementSystem,
        measurement_noise_r: &DMatrix<f64>,
    ) -> Result<(), &'static str> {
        let y = &system.innovation_vector;
        let h = &system.design_matrix;

        // Innovation covariance S = H * P * H^T + R
        let p_ht = &self.covariance * h.transpose();
        let s_matrix = h * &p_ht + measurement_noise_r;

        // Kalman gain K = P * H^T * S^-1
        let s_inv = s_matrix
            .try_inverse()
            .ok_or("Failed to invert covariance matrix S")?;
        let kalman_gain = &p_ht * s_inv;

        // State update x_{k|k} = x_{k|k-1} + K * y
        self.state += &kalman_gain * y;

        // Covariance update (with numerical stability fix)
        // P = (I - K * H) * P * (I - K * H)^T + K * R * K^T
        let n_states = self.state.nrows();
        let identity = DMatrix::identity(n_states, n_states);
        let id_minus_kh = identity - &kalman_gain * h;
        self.covariance = &id_minus_kh * &self.covariance * id_minus_kh.transpose()
            + &kalman_gain * measurement_noise_r * kalman_gain.transpose();

        Ok(())
    }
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

/// Assemble the global measurement system (y vector and H matrix) from a collection of satellite
/// measurement updates for the current epoch
pub fn assemble_epoch_measurement_system(
    updates: &[SatelliteMeasurementUpdate],
) -> Option<EpochMeasurementSystem> {
    let n_sats = updates.len();
    if n_sats == 0 {
        return None;
    }

    const N_SATES: usize = 5;

    let mut y_data = Vec::with_capacity(n_sats);
    let mut h_data = Vec::with_capacity(n_sats * N_SATES);

    for update in updates {
        y_data.push(update.innovation);

        h_data.push(update.h_row[0]);
        h_data.push(update.h_row[1]);
        h_data.push(update.h_row[2]);
        h_data.push(update.clock_coeff);
        h_data.push(update.tropo_coeff);
    }

    let innovation_vector = DVector::from_vec(y_data);
    let design_matrix = DMatrix::from_row_slice(n_sats, N_SATES, &h_data);

    Some(EpochMeasurementSystem {
        innovation_vector,
        design_matrix,
    })
}
