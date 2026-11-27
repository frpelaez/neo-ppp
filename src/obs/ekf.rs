use nalgebra::{DMatrix, DVector, Vector3};

use crate::io::ApproxPosition;

/// Container holding the measurement innovation (residual) and design matrix row
/// for a single satellite observation.
#[derive(Debug, Clone)]
pub struct SatelliteMeasurementUpdate {
    /// Innovation scalar (Observed minus Computed) in meters
    pub innovation: f64,
    /// Design matrix row vector corresponding to [dx, dy, dz, dt_rx, delta_ztd]
    pub h_row: Vector3<f64>, // For spatial position components (-LOS)
    pub clock_coeff: f64, // Coefficient for receiver clock (typically 1.0)
    pub tropo_coeff: f64, // Mapping function coefficient for troposphere
    /// Ambiguity state used by a carrier-phase row; None for a code row.
    pub ambiguity_index: Option<usize>,
}

/// Container holding the assembled global measurement innovation vector and design matrix for an
/// entire epoch
#[derive(Debug, Clone)]
pub struct EpochMeasurementSystem {
    /// Innovation vector y = z - h(x), size [m x 1], m = number of sats
    pub innovation_vector: DVector<f64>,
    /// Design matrix, size [m x n] holding the five base states and satellite ambiguities.
    pub design_matrix: DMatrix<f64>,
}

/// Extended Kalman Filter (EKF) estimator for PPP
#[derive(Debug, Clone)]
pub struct ExtendedKalmanFilter {
    /// State vector x = {dx, dy, dz, c·dt_rx, delta_ztd, B_sat...}^T, where
    /// delta_ztd is the residual zenith delay and B_sat are float phase ambiguities [m].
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

    /// Receiver ECEF position represented by the reference position and current state.
    pub fn receiver_position(&self, reference: &ApproxPosition) -> ApproxPosition {
        ApproxPosition::new(
            reference.x + self.state[0],
            reference.y + self.state[1],
            reference.z + self.state[2],
        )
    }

    /// Add a float ambiguity state [m] for a newly tracked satellite.
    pub fn add_ambiguity(&mut self, initial_m: f64, variance_m2: f64) -> usize {
        let index = self.state.len();
        let mut state = DVector::zeros(index + 1);
        state.rows_mut(0, index).copy_from(&self.state);
        state[index] = initial_m;
        self.state = state;

        let mut covariance = DMatrix::zeros(index + 1, index + 1);
        covariance
            .view_mut((0, 0), (index, index))
            .copy_from(&self.covariance);
        covariance[(index, index)] = variance_m2;
        self.covariance = covariance;
        index
    }

    /// Replace a phase ambiguity after a cycle slip or tracking gap.
    pub fn reset_ambiguity(&mut self, index: usize, initial_m: f64, variance_m2: f64) {
        assert!(index >= 5 && index < self.state.len());
        self.state[index] = initial_m;
        for other in 0..self.state.len() {
            self.covariance[(index, other)] = 0.0;
            self.covariance[(other, index)] = 0.0;
        }
        self.covariance[(index, index)] = variance_m2;
    }

    /// Time Update (Predictor step of EKF)
    /// Propagates the state forward in time and adds proces noise (`Q` matrix)
    /// For a static or kinematic station, position is modeled as a constant/random walk,
    /// receiver clock as white noise and troposphere as a random walk
    pub fn predict(&mut self, process_noise_q: &DMatrix<f64>) {
        // Identity transition: ambiguities stay constant until a tracking reset.
        // Process noise applies only to position, clock, and troposphere.
        assert_eq!(process_noise_q.shape(), (5, 5));
        for row in 0..5 {
            for col in 0..5 {
                self.covariance[(row, col)] += process_noise_q[(row, col)];
            }
        }
    }

    /// Measurement Update (Correction step of EKF)
    /// Incorporates the epoch's measurement system (innovation `y` and design `H`) and measurement
    /// noise (`R` matrix)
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
/// Clock terms are satellite clock biases in meters; a positive satellite bias reduces
/// the predicted pseudorange, while a positive receiver bias increases it.
#[allow(clippy::too_many_arguments)]
pub fn compute_pseudorange_innovation(
    p3_measured: f64,
    geometric_range: f64,
    satellite_clock_bias_m: f64,
    relativistic_clock_correction_m: f64,
    prior_tropo_delay_m: f64,
    zenith_tropo_residual_m: f64,
    receiver_clock_bias_m: f64,
    los_vector: &Vector3<f64>,
    elevation_rad: f64,
) -> SatelliteMeasurementUpdate {
    // The same mapping coefficient is used in both the prediction and H.
    let tropo_coeff = if elevation_rad > 0.0 {
        1.0 / elevation_rad.sin()
    } else {
        1.0
    };

    // P = rho + c*(dt_rx - dt_sat - dt_rel) + prior tropo + mapped delta_ztd.
    let computed_range = geometric_range - satellite_clock_bias_m - relativistic_clock_correction_m
        + prior_tropo_delay_m
        + tropo_coeff * zenith_tropo_residual_m
        + receiver_clock_bias_m;

    // Innovation (y = z - h(x))
    let innovation = p3_measured - computed_range;

    // Partial derivatives with respect to receiver position [x, y, z] yield -LOS vector
    let h_row = -(*los_vector);
    let clock_coeff = 1.0;

    SatelliteMeasurementUpdate {
        innovation,
        h_row,
        clock_coeff,
        tropo_coeff,
        ambiguity_index: None,
    }
}

/// Form a phase row from the code model, adding a satellite-specific float ambiguity.
pub fn compute_phase_innovation(
    code_update: &SatelliteMeasurementUpdate,
    p3_measured: f64,
    l3_measured: f64,
    ambiguity_m: f64,
    ambiguity_index: usize,
) -> SatelliteMeasurementUpdate {
    SatelliteMeasurementUpdate {
        innovation: code_update.innovation + l3_measured - p3_measured - ambiguity_m,
        h_row: code_update.h_row,
        clock_coeff: code_update.clock_coeff,
        tropo_coeff: code_update.tropo_coeff,
        ambiguity_index: Some(ambiguity_index),
    }
}

/// Assemble the global measurement system (y vector and H matrix) from a collection of satellite
/// measurement updates for the current epoch
pub fn assemble_epoch_measurement_system(
    updates: &[SatelliteMeasurementUpdate],
    n_states: usize,
) -> Option<EpochMeasurementSystem> {
    let n_sats = updates.len();
    if n_sats == 0 {
        return None;
    }

    let mut y_data = Vec::with_capacity(n_sats);
    let mut h_data = vec![0.0; n_sats * n_states];

    for (row, update) in updates.iter().enumerate() {
        y_data.push(update.innovation);
        let offset = row * n_states;
        h_data[offset] = update.h_row[0];
        h_data[offset + 1] = update.h_row[1];
        h_data[offset + 2] = update.h_row[2];
        h_data[offset + 3] = update.clock_coeff;
        h_data[offset + 4] = update.tropo_coeff;
        if let Some(index) = update.ambiguity_index {
            h_data[offset + index] = 1.0;
        }
    }

    let innovation_vector = DVector::from_vec(y_data);
    let design_matrix = DMatrix::from_row_slice(n_sats, n_states, &h_data);

    Some(EpochMeasurementSystem {
        innovation_vector,
        design_matrix,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        ExtendedKalmanFilter, assemble_epoch_measurement_system, compute_phase_innovation,
        compute_pseudorange_innovation,
    };
    use crate::io::ApproxPosition;
    use crate::obs::compute_geometry;
    use nalgebra::{DMatrix, DVector, Vector3};

    #[test]
    fn pseudorange_residual_uses_satellite_and_receiver_clock_signs() {
        // Expected model: 20_000_000 - 30 - (-2) + 3 + 10 = 19_999_985 m.
        let update = compute_pseudorange_innovation(
            19_999_987.0,
            20_000_000.0,
            30.0,
            -2.0,
            3.0,
            0.0,
            10.0,
            &Vector3::new(1.0, 0.0, 0.0),
            std::f64::consts::FRAC_PI_2,
        );

        assert_eq!(update.innovation, 2.0);
    }

    #[test]
    fn pseudorange_prediction_uses_estimated_zenith_delay() {
        // At 30 degrees elevation, a 1 m zenith residual maps to 2 m.
        let update = compute_pseudorange_innovation(
            104.0,
            100.0,
            0.0,
            0.0,
            2.0,
            1.0,
            0.0,
            &Vector3::new(1.0, 0.0, 0.0),
            std::f64::consts::FRAC_PI_6,
        );

        assert!(update.innovation.abs() < 1e-12);
        assert!((update.tropo_coeff - 2.0).abs() < 1e-12);
    }

    #[test]
    fn repeated_observation_does_not_reapply_position_correction() {
        let reference = ApproxPosition::new(0.0, 0.0, 0.0);
        let true_position = ApproxPosition::new(10.0, 0.0, 0.0);
        let satellite = Vector3::new(20_000_000.0, 0.0, 0.0);
        let measured_range = compute_geometry(&true_position, &satellite, 0.07).range;
        let mut covariance = DMatrix::zeros(5, 5);
        covariance[(0, 0)] = 1_000.0;
        let mut filter = ExtendedKalmanFilter::new(DVector::zeros(5), covariance);
        let measurement_noise = DMatrix::from_element(1, 1, 0.01);

        for _ in 0..2 {
            let predicted = filter.receiver_position(&reference);
            let geometry = compute_geometry(&predicted, &satellite, 0.07);
            let update = compute_pseudorange_innovation(
                measured_range,
                geometry.range,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                &geometry.los,
                std::f64::consts::FRAC_PI_2,
            );
            let system = assemble_epoch_measurement_system(&[update], filter.state.len()).unwrap();
            filter.correct(&system, &measurement_noise).unwrap();
        }

        assert!((filter.receiver_position(&reference).x - true_position.x).abs() < 0.01);
        assert_eq!(reference, ApproxPosition::new(0.0, 0.0, 0.0));
    }

    #[test]
    fn phase_row_targets_only_its_satellite_ambiguity() {
        let code = compute_pseudorange_innovation(
            100.0,
            100.0,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            &Vector3::new(1.0, 0.0, 0.0),
            std::f64::consts::FRAC_PI_2,
        );
        let phase = compute_phase_innovation(&code, 100.0, 105.0, 5.0, 5);
        let system = assemble_epoch_measurement_system(&[code, phase], 6).unwrap();

        assert_eq!(system.design_matrix.shape(), (2, 6));
        assert_eq!(system.design_matrix[(0, 5)], 0.0);
        assert_eq!(system.design_matrix[(1, 5)], 1.0);
        assert_eq!(system.innovation_vector[1], 0.0);
    }
}
