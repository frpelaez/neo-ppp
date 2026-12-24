use std::collections::HashMap;

use rinex::prelude::{Epoch, SV};

use crate::obs::{IonosphereFreePhase, ekf::ExtendedKalmanFilter};

const AMBIGUITY_INITIAL_VARIANCE_M2: f64 = 100.0;
const MAX_TRACKING_GAP_S: f64 = 120.0;
const GEOMETRY_FREE_SLIP_THRESHOLD_M: f64 = 0.25;

struct PhaseArc {
    index: usize,
    last_epoch: Epoch,
    last_geometry_free_m: f64,
    signal_pair: (String, String),
}

/// Tracks one float ambiguity per satellite and detects interrupted phase arcs.
#[derive(Default)]
pub struct AmbiguityTracker {
    arcs: HashMap<SV, PhaseArc>,
}

impl AmbiguityTracker {
    /// Prepare an ambiguity for a phase observation. Returns its state index and whether
    /// an existing arc was reset for a loss of lock, phase jump, signal change, or time gap.
    pub fn observe(
        &mut self,
        filter: &mut ExtendedKalmanFilter,
        epoch: Epoch,
        sv: SV,
        p3_m: f64,
        phase: &IonosphereFreePhase,
    ) -> (usize, bool) {
        let initial_m = phase.l3 - p3_m;
        if let Some(arc) = self.arcs.get_mut(&sv) {
            let gap_s = (epoch - arc.last_epoch).to_seconds();
            let reset = phase.loss_of_lock
                || gap_s <= 0.0
                || gap_s > MAX_TRACKING_GAP_S
                || phase.signal_pair != arc.signal_pair
                || (phase.geometry_free - arc.last_geometry_free_m).abs()
                    > GEOMETRY_FREE_SLIP_THRESHOLD_M;
            if reset {
                filter.reset_ambiguity(arc.index, initial_m, AMBIGUITY_INITIAL_VARIANCE_M2);
            }
            arc.last_epoch = epoch;
            arc.last_geometry_free_m = phase.geometry_free;
            arc.signal_pair = phase.signal_pair.clone();
            (arc.index, reset)
        } else {
            let index = filter.add_ambiguity(initial_m, AMBIGUITY_INITIAL_VARIANCE_M2);
            self.arcs.insert(
                sv,
                PhaseArc {
                    index,
                    last_epoch: epoch,
                    last_geometry_free_m: phase.geometry_free,
                    signal_pair: phase.signal_pair.clone(),
                },
            );
            (index, false)
        }
    }

    pub fn tracked_satellites(&self) -> usize {
        self.arcs.len()
    }
}

#[cfg(test)]
mod tests {
    use super::AmbiguityTracker;
    use crate::obs::{IonosphereFreePhase, ekf::ExtendedKalmanFilter};
    use nalgebra::{DMatrix, DVector};
    use rinex::prelude::{Duration, Epoch, SV};
    use std::str::FromStr;

    #[test]
    fn resets_ambiguity_on_phase_jump_and_tracking_gap() {
        let mut tracker = AmbiguityTracker::default();
        let mut filter = ExtendedKalmanFilter::new(DVector::zeros(5), DMatrix::identity(5, 5));
        let sv = SV::from_str("G02").unwrap();
        let t0 = Epoch::from_str("2026-09-01T00:00:00 GPST").unwrap();
        let mut phase = IonosphereFreePhase {
            l3: 20_000_010.0,
            geometry_free: 1.0,
            loss_of_lock: false,
            signal_pair: ("L1C".into(), "L2W".into()),
        };

        let (index, reset) = tracker.observe(&mut filter, t0, sv, 20_000_000.0, &phase);
        assert!(!reset);
        assert_eq!(filter.state[index], 10.0);
        assert_eq!(tracker.tracked_satellites(), 1);

        phase.geometry_free = 1.02;
        assert!(
            !tracker
                .observe(
                    &mut filter,
                    t0 + Duration::from_seconds(30.0),
                    sv,
                    20_000_000.0,
                    &phase
                )
                .1
        );

        phase.l3 += 2.0;
        phase.geometry_free += 0.5;
        let (same_index, reset) = tracker.observe(
            &mut filter,
            t0 + Duration::from_seconds(60.0),
            sv,
            20_000_000.0,
            &phase,
        );
        assert!(reset);
        assert_eq!(same_index, index);
        assert_eq!(filter.state[index], 12.0);
        assert_eq!(filter.covariance[(index, index)], 100.0);

        assert!(
            tracker
                .observe(
                    &mut filter,
                    t0 + Duration::from_seconds(300.0),
                    sv,
                    20_000_000.0,
                    &phase
                )
                .1
        );
    }
}
