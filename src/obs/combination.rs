use rinex::prelude::Constellation;

use crate::{constants::SPEED_OF_LIGHT, io::SvObservation};

/// Standard frequencies for GPS in Hz
const GPS_F1: f64 = 1575.42_f64 * 1_000_000.0;
const GPS_F2: f64 = 1227.60_f64 * 1_000_000.0;

/// Standard wavelengths for GPS in meters
const _GPS_LAMBDA1: f64 = SPEED_OF_LIGHT / GPS_F1;
const _GPS_LAMBDA2: f64 = SPEED_OF_LIGHT / GPS_F2;

const L1_PHASE_CODES: [&str; 3] = ["L1C", "L1W", "L1P"];
const L2_PHASE_CODES: [&str; 3] = ["L2W", "L2X", "L2C"];
const GAL_F1: f64 = 1575.42e6;
const GAL_F5: f64 = 1176.45e6;
const GAL_L1_CODES: [&str; 2] = ["L1C", "L1X"];
const GAL_L5_CODES: [&str; 2] = ["L5Q", "L5X"];

/// Result of applying Ionosphere-Free combination to a satellite
#[derive(Debug, Clone, Copy)]
pub struct IonosphereFreeResult {
    /// ionosphere-free pseudorange in meters
    pub p3: f64,
    /// Ionosphere-free carrier phase, if both phase observables are present.
    pub phase: Option<IonosphereFreePhase>,
}

#[derive(Debug, Clone, Copy)]
pub struct IonosphereFreePhase {
    /// Ionosphere-free carrier phase in meters.
    pub l3: f64,
    /// Geometry-free phase L1 - L2 in meters, for cycle-slip detection.
    pub geometry_free: f64,
    /// RINEX loss-of-lock or half-cycle indicator on either phase.
    pub loss_of_lock: bool,
    /// Observable codes used for the phase pair.
    pub signal_pair: (&'static str, &'static str),
}

/// Calculate the ionosphere-free combination for GPS or Galileo
pub fn compute_ionosphere_free(
    obs: &SvObservation,
    constellation: Constellation,
) -> Option<IonosphereFreeResult> {
    let (f1, f2, code1, code2, phase1, phase2) = match constellation {
        Constellation::GPS => (
            GPS_F1,
            GPS_F2,
            &["C1C", "C1W", "C1P"][..],
            &["C2W", "C2X", "C2C"][..],
            &L1_PHASE_CODES[..],
            &L2_PHASE_CODES[..],
        ),
        Constellation::Galileo => (
            GAL_F1,
            GAL_F5,
            &["C1C", "C1X"][..],
            &["C5Q", "C5X"][..],
            &GAL_L1_CODES[..],
            &GAL_L5_CODES[..],
        ),
        _ => return None,
    };
    let first = code1.iter().find_map(|code| obs.pseudorange.get(*code))?;
    let second = code2.iter().find_map(|code| obs.pseudorange.get(*code))?;
    let f1_sq = f1 * f1;
    let f2_sq = f2 * f2;
    let denom = f1_sq - f2_sq;

    if denom.abs() < 1e-6 {
        return None;
    }

    let alpha1 = f1_sq / denom;
    let alpha2 = -f2_sq / denom;

    let p3 = alpha1 * first + alpha2 * second;
    let phase = phase1
        .iter()
        .find_map(|&code| obs.phase.get(code).map(|&cycles| (code, cycles)))
        .zip(
            phase2
                .iter()
                .find_map(|&code| obs.phase.get(code).map(|&cycles| (code, cycles))),
        )
        .map(|((l1_code, l1_cycles), (l2_code, l2_cycles))| {
            let l1_meters = l1_cycles * SPEED_OF_LIGHT / f1;
            let l2_meters = l2_cycles * SPEED_OF_LIGHT / f2;
            IonosphereFreePhase {
                l3: alpha1 * l1_meters + alpha2 * l2_meters,
                geometry_free: l1_meters - l2_meters,
                loss_of_lock: [l1_code, l2_code]
                    .iter()
                    .any(|&code| obs.lli.get(code).copied().unwrap_or(0) & 0b11 != 0),
                signal_pair: (l1_code, l2_code),
            }
        });

    Some(IonosphereFreeResult { p3, phase })
}

#[cfg(test)]
mod tests {
    use super::compute_ionosphere_free;
    use crate::io::SvObservation;

    #[test]
    fn converts_carrier_cycles_to_meters_and_reports_lock_loss() {
        let mut obs = SvObservation::default();
        obs.pseudorange.insert("C1C".into(), 20_000_000.0);
        obs.pseudorange.insert("C2W".into(), 20_000_000.0);
        obs.phase.insert("L1C".into(), 1.0);
        obs.phase.insert("L2W".into(), 1.0);
        obs.lli.insert("L2W".into(), 1);

        let result = compute_ionosphere_free(&obs, sp3::prelude::Constellation::GPS).unwrap();
        let phase = result.phase.unwrap();
        assert!((result.p3 - 20_000_000.0).abs() < 1e-6);
        // One cycle on each frequency gives these GPS L1/L2 meter combinations.
        assert!((phase.l3 - 0.106_953_378_142_146_73).abs() < 1e-12);
        assert!((phase.geometry_free + 0.053_916_540_626_203_38).abs() < 1e-12);
        assert!(phase.loss_of_lock);
    }

    #[test]
    fn code_observation_remains_available_without_phase() {
        let mut obs = SvObservation::default();
        obs.pseudorange.insert("C1C".into(), 20_000_000.0);
        obs.pseudorange.insert("C2W".into(), 20_000_000.0);

        assert!(
            compute_ionosphere_free(&obs, sp3::prelude::Constellation::GPS)
                .unwrap()
                .phase
                .is_none()
        );
    }
}
