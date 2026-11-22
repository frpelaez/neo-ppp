use crate::{constants::SPEED_OF_LIGHT, io::SvObservation};

/// Standard frequencies for GPS in Hz
const GPS_F1: f64 = 1575.42_f64 * 1_000_000.0;
const GPS_F2: f64 = 1227.60_f64 * 1_000_000.0;

/// Standard wavelengths for GPS in meters
const GPS_LAMBDA1: f64 = SPEED_OF_LIGHT / GPS_F1;
const GPS_LAMBDA2: f64 = SPEED_OF_LIGHT / GPS_F2;

const L1_PHASE_CODES: [&str; 3] = ["L1C", "L1W", "L1P"];
const L2_PHASE_CODES: [&str; 3] = ["L2W", "L2X", "L2C"];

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

/// Calculate the ionosphere-free combination for GPS using L1 and L2
pub fn compute_ionosphere_free_gps(obs: &SvObservation) -> Option<IonosphereFreeResult> {
    let p1 = obs
        .pseudorange
        .get("C1C")
        .or_else(|| obs.pseudorange.get("C1W"))
        .or_else(|| obs.pseudorange.get("C1P"))?;

    let p2 = obs
        .pseudorange
        .get("C2W")
        .or_else(|| obs.pseudorange.get("C2X"))
        .or_else(|| obs.pseudorange.get("C2C"))?;

    let f1_sq = GPS_F1 * GPS_F1;
    let f2_sq = GPS_F2 * GPS_F2;
    let denom = f1_sq - f2_sq;

    if denom.abs() < 1e-6 {
        return None;
    }

    let alpha1 = f1_sq / denom;
    let alpha2 = -f2_sq / denom;

    let p3 = alpha1 * p1 + alpha2 * p2;
    let phase = L1_PHASE_CODES
        .iter()
        .find_map(|&code| obs.phase.get(code).map(|&cycles| (code, cycles)))
        .zip(
            L2_PHASE_CODES
                .iter()
                .find_map(|&code| obs.phase.get(code).map(|&cycles| (code, cycles))),
        )
        .map(|((l1_code, l1_cycles), (l2_code, l2_cycles))| {
            let l1_meters = l1_cycles * GPS_LAMBDA1;
            let l2_meters = l2_cycles * GPS_LAMBDA2;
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
    use super::compute_ionosphere_free_gps;
    use crate::io::SvObservation;

    #[test]
    fn converts_carrier_cycles_to_meters_and_reports_lock_loss() {
        let mut obs = SvObservation::default();
        obs.pseudorange.insert("C1C".into(), 20_000_000.0);
        obs.pseudorange.insert("C2W".into(), 20_000_000.0);
        obs.phase.insert("L1C".into(), 1.0);
        obs.phase.insert("L2W".into(), 1.0);
        obs.lli.insert("L2W".into(), 1);

        let result = compute_ionosphere_free_gps(&obs).unwrap();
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

        assert!(compute_ionosphere_free_gps(&obs).unwrap().phase.is_none());
    }
}
