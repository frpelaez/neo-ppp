//! Stateful, one-epoch PPP processing. Input discovery and result export live outside this module.

use anyhow::{Context, Result};
use nalgebra::{DMatrix, DVector, Vector3};
use rinex::prelude::{Constellation, Duration, Epoch, SV};

use crate::{
    constants::SPEED_OF_LIGHT,
    io::{ApproxPosition, ClkReader, EpochObservation, Sp3Reader},
    obs::config::ProcessingConfig,
    obs::{
        compute_geometry, compute_ionosphere_free,
        corrections::{compute_relativistic_correction, compute_tropospheric_delay},
        ecef_to_geodetic,
        ekf::{
            ExtendedKalmanFilter, SatelliteMeasurementUpdate, assemble_epoch_measurement_system,
            compute_phase_innovation, compute_pseudorange_innovation,
        },
        elevation_from_los,
        phase::AmbiguityTracker,
    },
};

/// Precise products needed for one epoch. Implementations can read files or supply test data.
pub trait PreciseProducts {
    fn satellite_position(&self, epoch: Epoch, sv: SV) -> Option<Vector3<f64>>;
    fn satellite_velocity(&self, epoch: Epoch, sv: SV) -> Option<Vector3<f64>>;
    fn satellite_clock_bias(&self, epoch: Epoch, sv: SV) -> Option<f64>;
}

pub struct ProductReaders<'a> {
    pub orbits: &'a Sp3Reader,
    pub clocks: &'a ClkReader,
}

impl PreciseProducts for ProductReaders<'_> {
    fn satellite_position(&self, epoch: Epoch, sv: SV) -> Option<Vector3<f64>> {
        self.orbits.get_satellite_position(epoch, sv).ok()
    }

    fn satellite_velocity(&self, epoch: Epoch, sv: SV) -> Option<Vector3<f64>> {
        self.orbits.get_satellite_velocity(epoch, sv).ok()
    }

    fn satellite_clock_bias(&self, epoch: Epoch, sv: SV) -> Option<f64> {
        self.clocks.interpolate_satellite_clock_bias(epoch, sv)
    }
}

/// Features and disposition of one satellite observation.
pub struct ObservationRecord {
    pub epoch_index: usize,
    pub epoch: String,
    pub satellite: String,
    pub status: &'static str,
    pub used_in_solution: bool,
    pub p3_m: Option<f64>,
    pub l3_m: Option<f64>,
    pub elevation_deg: Option<f64>,
    pub snr_l1_dbhz: Option<f64>,
    pub snr_l2_dbhz: Option<f64>,
    pub loss_of_lock: Option<bool>,
    pub geometry_free_m: Option<f64>,
    pub prefit_code_residual_m: Option<f64>,
    pub prefit_phase_residual_m: Option<f64>,
    pub ambiguity_reset: bool,
}

/// Result of advancing the filter by one observation epoch.
/// Unsolved epochs expose the predicted state, while `solved` means a correction succeeded.
pub struct EpochOutcome {
    pub index: usize,
    pub epoch: Epoch,
    pub status: &'static str,
    pub code_count: usize,
    pub phase_count: usize,
    pub phase_resets: usize,
    pub position: ApproxPosition,
    pub receiver_clock_m: f64,
    pub zenith_delay_residual_m: f64,
    pub sigma_xyz_m: [f64; 3],
    pub prefit_code_rms_m: Option<f64>,
    pub prefit_phase_rms_m: Option<f64>,
    pub observations: Vec<ObservationRecord>,
    pub filter_error: Option<&'static str>,
}

impl EpochOutcome {
    pub fn solved(&self) -> bool {
        self.status == "solved"
    }

    pub fn orbit_unavailable_count(&self) -> usize {
        self.observations
            .iter()
            .filter(|row| row.status == "orbit_unavailable" || row.status == "velocity_unavailable")
            .count()
    }

    pub fn below_elevation_mask_count(&self) -> usize {
        self.observations
            .iter()
            .filter(|row| row.status == "below_elevation_mask")
            .count()
    }

    pub fn clock_unavailable_count(&self) -> usize {
        self.observations
            .iter()
            .filter(|row| row.status == "clock_unavailable")
            .count()
    }
}

/// Owns filter and phase-arc state across epochs; callers can feed successive daily products.
pub struct PppProcessor {
    config: ProcessingConfig,
    approximate_position: ApproxPosition,
    filter: ExtendedKalmanFilter,
    process_noise_q: DMatrix<f64>,
    ambiguities: AmbiguityTracker,
    next_epoch_index: usize,
}

impl PppProcessor {
    pub fn new(approximate_position: ApproxPosition, config: ProcessingConfig) -> Self {
        let initial_state = DVector::from_column_slice(&[0.0, 0.0, 0.0, 0.0, 0.1]);
        let initial_covariance = DMatrix::from_diagonal(&DVector::from_column_slice(&[
            1000.0 * 1000.0,
            1000.0 * 1000.0,
            1000.0 * 1000.0,
            100000.0 * 100000.0,
            0.1 * 0.1,
        ]));
        let process_noise_q = DMatrix::from_diagonal(&DVector::from_column_slice(&[
            0.001, 0.001, 0.001, 10.0, 0.0001,
        ]));
        Self {
            config,
            approximate_position,
            filter: ExtendedKalmanFilter::new(initial_state, initial_covariance),
            process_noise_q,
            ambiguities: AmbiguityTracker::default(),
            next_epoch_index: 0,
        }
    }

    pub fn approximate_position(&self) -> ApproxPosition {
        self.approximate_position
    }

    pub fn tracked_satellites(&self) -> usize {
        self.ambiguities.tracked_satellites()
    }

    pub fn process_epoch(
        &mut self,
        epoch_obs: &EpochObservation,
        products: &impl PreciseProducts,
    ) -> Result<EpochOutcome> {
        let index = self.next_epoch_index;
        let mut updates = Vec::new();
        let mut observations = Vec::new();
        let mut code_count = 0;
        let mut phase_count = 0;
        let mut phase_resets = 0;

        self.filter.predict(&self.process_noise_q);
        let predicted_pos = self.filter.receiver_position(&self.approximate_position);
        let receiver_geodetic = ecef_to_geodetic(&predicted_pos)
            .context("Cannot convert predicted receiver position to WGS84 coordinates")?;

        let mut satellites: Vec<_> = epoch_obs.sv_observations.iter().collect();
        satellites.sort_unstable_by_key(|(sv, _)| **sv);
        for (sv, sv_obs) in satellites {
            if !matches!(
                sv.constellation,
                Constellation::GPS | Constellation::Galileo
            ) {
                continue;
            }
            let mut row = ObservationRecord {
                epoch_index: index,
                epoch: epoch_obs.epoch.to_string(),
                satellite: sv.to_string(),
                status: "missing_dual_frequency_code",
                used_in_solution: false,
                p3_m: None,
                l3_m: None,
                elevation_deg: None,
                snr_l1_dbhz: sv_obs
                    .snr
                    .get("S1C")
                    .or_else(|| sv_obs.snr.get("S1W"))
                    .copied(),
                snr_l2_dbhz: sv_obs
                    .snr
                    .get("S2W")
                    .or_else(|| sv_obs.snr.get("S2C"))
                    .copied(),
                loss_of_lock: None,
                geometry_free_m: None,
                prefit_code_residual_m: None,
                prefit_phase_residual_m: None,
                ambiguity_reset: false,
            };
            let Some(if_res) = compute_ionosphere_free(sv_obs, sv.constellation, &self.config)
            else {
                observations.push(row);
                continue;
            };
            row.p3_m = Some(if_res.p3);
            if let Some(phase) = &if_res.phase {
                row.l3_m = Some(phase.l3);
                row.loss_of_lock = Some(phase.loss_of_lock);
                row.geometry_free_m = Some(phase.geometry_free);
            }
            if !if_res.p3.is_finite() || if_res.p3 <= 0.0 {
                row.status = "invalid_pseudorange";
                observations.push(row);
                continue;
            }

            let travel_time_s = (if_res.p3 - self.filter.state[3]) / SPEED_OF_LIGHT;
            if !travel_time_s.is_finite() || travel_time_s <= 0.0 {
                row.status = "invalid_travel_time";
                observations.push(row);
                continue;
            }
            let transmit_epoch = epoch_obs.epoch - Duration::from_seconds(travel_time_s);
            let Some(sat_pos_m) = products.satellite_position(transmit_epoch, *sv) else {
                row.status = "orbit_unavailable";
                observations.push(row);
                continue;
            };
            let Some(sat_vel_m) = products.satellite_velocity(transmit_epoch, *sv) else {
                row.status = "velocity_unavailable";
                observations.push(row);
                continue;
            };
            let geom = compute_geometry(&predicted_pos, &sat_pos_m, travel_time_s);
            let elevation_rad = elevation_from_los(&receiver_geodetic, &geom.los);
            row.elevation_deg = Some(elevation_rad.to_degrees());
            if elevation_rad < self.config.elevation_mask_deg.to_radians() {
                row.status = "below_elevation_mask";
                observations.push(row);
                continue;
            }
            let Some(clock_bias_s) = products.satellite_clock_bias(transmit_epoch, *sv) else {
                row.status = "clock_unavailable";
                observations.push(row);
                continue;
            };
            let sat_clock_m = clock_bias_s * SPEED_OF_LIGHT;
            let rel_corr_m =
                compute_relativistic_correction(&sat_pos_m, &sat_vel_m) * SPEED_OF_LIGHT;
            let trop_delay = compute_tropospheric_delay(
                receiver_geodetic.latitude_rad,
                receiver_geodetic.height_m,
                elevation_rad,
            );
            let code_update = compute_pseudorange_innovation(
                if_res.p3,
                geom.range,
                sat_clock_m,
                rel_corr_m,
                trop_delay,
                self.filter.state[4],
                self.filter.state[3],
                &geom.los,
                elevation_rad,
            );
            row.prefit_code_residual_m = Some(code_update.innovation);

            if let Some(phase) = if_res.phase
                && phase.l3.is_finite()
                && phase.geometry_free.is_finite()
            {
                let (ambiguity_index, reset) = self.ambiguities.observe(
                    &mut self.filter,
                    epoch_obs.epoch,
                    *sv,
                    if_res.p3,
                    &phase,
                );
                if reset {
                    phase_resets += 1;
                }
                let phase_update = compute_phase_innovation(
                    &code_update,
                    if_res.p3,
                    phase.l3,
                    self.filter.state[ambiguity_index],
                    ambiguity_index,
                );
                row.prefit_phase_residual_m = Some(phase_update.innovation);
                row.ambiguity_reset = reset;
                updates.push(phase_update);
                phase_count += 1;
            }
            updates.push(code_update);
            code_count += 1;
            row.status = "candidate";
            observations.push(row);
        }

        let mut status = "insufficient_satellites";
        let mut filter_error = None;
        if code_count >= 4
            && let Some(system) =
                assemble_epoch_measurement_system(&updates, self.filter.state.len())
        {
            let n = updates.len();
            let mut r_data = vec![0.0; n * n];
            for (i, update) in updates.iter().enumerate() {
                r_data[i * n + i] = if update.ambiguity_index.is_some() {
                    self.config.phase_sigma_m.powi(2)
                } else {
                    self.config.code_sigma_m.powi(2)
                };
            }
            let measurement_noise_r = DMatrix::from_row_slice(n, n, &r_data);
            match self.filter.correct(&system, &measurement_noise_r) {
                Ok(()) => status = "solved",
                Err(error) => {
                    status = "filter_failed";
                    filter_error = Some(error);
                }
            }
        } else if code_count >= 4 {
            status = "measurement_system_unavailable";
        }

        for row in &mut observations {
            if row.status == "candidate" {
                row.used_in_solution = status == "solved";
                row.status = if row.used_in_solution {
                    if row.prefit_phase_residual_m.is_some() {
                        "used_code_phase"
                    } else {
                        "used_code"
                    }
                } else if status == "filter_failed" {
                    "not_used_filter_failed"
                } else if status == "insufficient_satellites" {
                    "not_used_insufficient_satellites"
                } else {
                    "not_used_measurement_system_unavailable"
                };
            }
        }

        self.next_epoch_index += 1;
        Ok(EpochOutcome {
            index,
            epoch: epoch_obs.epoch,
            status,
            code_count,
            phase_count,
            phase_resets,
            position: self.filter.receiver_position(&self.approximate_position),
            receiver_clock_m: self.filter.state[3],
            zenith_delay_residual_m: self.filter.state[4],
            sigma_xyz_m: [
                self.filter.covariance[(0, 0)].sqrt(),
                self.filter.covariance[(1, 1)].sqrt(),
                self.filter.covariance[(2, 2)].sqrt(),
            ],
            prefit_code_rms_m: prefit_rms(&updates, false),
            prefit_phase_rms_m: prefit_rms(&updates, true),
            observations,
            filter_error,
        })
    }
}

fn prefit_rms(updates: &[SatelliteMeasurementUpdate], phase: bool) -> Option<f64> {
    let mut squared_sum = 0.0;
    let mut count = 0;
    for update in updates {
        if update.ambiguity_index.is_some() == phase {
            squared_sum += update.innovation * update.innovation;
            count += 1;
        }
    }
    (count > 0).then(|| (squared_sum / count as f64).sqrt())
}

#[cfg(test)]
mod tests {
    use super::{PppProcessor, PreciseProducts};
    use crate::io::{ApproxPosition, EpochObservation, SvObservation};
    use nalgebra::Vector3;
    use rinex::prelude::{Duration, Epoch, SV};
    use std::{collections::HashMap, str::FromStr};

    struct FixedProducts {
        positions: HashMap<SV, Vector3<f64>>,
    }

    impl PreciseProducts for FixedProducts {
        fn satellite_position(&self, _epoch: Epoch, sv: SV) -> Option<Vector3<f64>> {
            self.positions.get(&sv).cloned()
        }

        fn satellite_velocity(&self, _epoch: Epoch, _sv: SV) -> Option<Vector3<f64>> {
            Some(Vector3::zeros())
        }

        fn satellite_clock_bias(&self, _epoch: Epoch, _sv: SV) -> Option<f64> {
            Some(0.0)
        }
    }

    #[test]
    fn processor_carries_state_between_epochs_and_reports_measurement_use() {
        let reference = ApproxPosition::new(6_378_137.0, 0.0, 0.0);
        let positions = [
            ("G01", [20_000_000.0, 0.0, 0.0]),
            ("G02", [20_000_000.0, 10_000_000.0, 0.0]),
            ("G03", [20_000_000.0, 0.0, 10_000_000.0]),
            ("G04", [20_000_000.0, -10_000_000.0, -10_000_000.0]),
        ];
        let products = FixedProducts {
            positions: positions
                .into_iter()
                .map(|(id, xyz)| (SV::from_str(id).unwrap(), Vector3::from(xyz)))
                .collect(),
        };
        let config = crate::obs::config::ProcessingConfig::from_file(
            std::path::Path::new("config/global.yaml"),
        )
        .unwrap();
        let mut processor = PppProcessor::new(reference, config);
        let start = Epoch::from_str("2026-09-01T00:00:00 GPST").unwrap();
        let make_epoch = |epoch, count: usize| EpochObservation {
            epoch,
            sv_observations: positions
                .iter()
                .take(count)
                .map(|(id, _)| {
                    let mut obs = SvObservation::default();
                    obs.pseudorange.insert("C1C".into(), 24_000_000.0);
                    obs.pseudorange.insert("C2W".into(), 24_000_000.0);
                    (SV::from_str(id).unwrap(), obs)
                })
                .collect(),
        };

        let first = processor
            .process_epoch(&make_epoch(start, 2), &products)
            .unwrap();
        assert_eq!(first.index, 0);
        assert_eq!(first.status, "insufficient_satellites");
        assert_eq!(first.code_count, 2);
        assert!(first.observations.iter().all(|row| !row.used_in_solution));

        let second = processor
            .process_epoch(
                &make_epoch(start + Duration::from_seconds(30.0), 4),
                &products,
            )
            .unwrap();
        assert_eq!(second.index, 1);
        assert!(second.solved());
        assert_eq!(second.code_count, 4);
        assert_eq!(second.observations.len(), 4);
        assert!(second.observations.iter().all(|row| row.used_in_solution));
        assert_eq!(second.prefit_phase_rms_m, None);
    }
}
