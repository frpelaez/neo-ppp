use rinex::prelude::Constellation as RinexConstellation;
use crate::{constants::SPEED_OF_LIGHT, definitions::GnssConstellation, io::SvObservation, obs::config::ProcessingConfig};

/// Result of applying Ionosphere-Free combination to a satellite
#[derive(Debug, Clone)]
pub struct IonosphereFreeResult {
    /// ionosphere-free pseudorange in meters
    pub p3: f64,
    /// Ionosphere-free carrier phase, if both phase observables are present.
    pub phase: Option<IonosphereFreePhase>,
}

#[derive(Debug, Clone)]
pub struct IonosphereFreePhase {
    /// Ionosphere-free carrier phase in meters.
    pub l3: f64,
    /// Geometry-free phase L1 - L2 in meters, for cycle-slip detection.
    pub geometry_free: f64,
    /// RINEX loss-of-lock or half-cycle indicator on either phase.
    pub loss_of_lock: bool,
    /// Observable codes used for the phase pair.
    pub signal_pair: (String, String),
}

/// Calculate the ionosphere-free combination for GPS or Galileo
pub fn compute_ionosphere_free(
    obs: &SvObservation,
    constellation: RinexConstellation,
    config: &ProcessingConfig,
) -> Option<IonosphereFreeResult> {
    let system=config.constellation(GnssConstellation::from(constellation))?;
    let first_signal=system.signals.first()?; let second_signal=system.signals.get(1)?;
    let (f1, f2) = (first_signal.frequency_hz, second_signal.frequency_hz);
    let first = first_signal
        .code_observables
        .iter()
        .find_map(|code| obs.pseudorange.get(code))?;
    let second = second_signal
        .code_observables
        .iter()
        .find_map(|code| obs.pseudorange.get(code))?;
    let f1_sq = f1 * f1;
    let f2_sq = f2 * f2;
    let denom = f1_sq - f2_sq;

    if denom.abs() < 1e-6 {
        return None;
    }

    let alpha1 = f1_sq / denom;
    let alpha2 = -f2_sq / denom;

    let p3 = alpha1 * first + alpha2 * second;
    let phase = first_signal
        .phase_observables
        .iter()
        .find_map(|code| obs.phase.get(code).map(|&cycles| (code.as_str(), cycles)))
        .zip(
            second_signal
                .phase_observables
                .iter()
                .find_map(|code| obs.phase.get(code).map(|&cycles| (code.as_str(), cycles))),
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
                signal_pair: (l1_code.to_string(), l2_code.to_string()),
            }
        });

    Some(IonosphereFreeResult { p3, phase })
}

#[cfg(test)]
mod tests {
    use super::compute_ionosphere_free;
    use crate::obs::config::ProcessingConfig;
    fn config() -> ProcessingConfig { ProcessingConfig::from_file(std::path::Path::new("config/global.yaml")).unwrap() }
    use crate::io::SvObservation;

    #[test]
    fn converts_carrier_cycles_to_meters_and_reports_lock_loss() {
        let mut obs = SvObservation::default();
        obs.pseudorange.insert("C1C".into(), 20_000_000.0);
        obs.pseudorange.insert("C2W".into(), 20_000_000.0);
        obs.phase.insert("L1C".into(), 1.0);
        obs.phase.insert("L2W".into(), 1.0);
        obs.lli.insert("L2W".into(), 1);

        let result = compute_ionosphere_free(&obs, sp3::prelude::Constellation::GPS, &config()).unwrap();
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
            compute_ionosphere_free(&obs, sp3::prelude::Constellation::GPS, &config())
                .unwrap()
                .phase
                .is_none()
        );
    }

    #[test]
    fn galileo_e1_e5a_combination_uses_configured_codes_and_frequencies() {
        let mut obs = SvObservation::default();
        obs.pseudorange.insert("C1C".into(), 23_000_000.0);
        obs.pseudorange.insert("C5Q".into(), 23_000_000.0);
        obs.phase.insert("L1C".into(), 1.0);
        obs.phase.insert("L5Q".into(), 1.0);
        let result = compute_ionosphere_free(&obs, sp3::prelude::Constellation::Galileo, &config()).unwrap();
        assert!((result.p3 - 23_000_000.0).abs() < 1e-6);
        assert!(result.phase.is_some());
        assert_eq!(result.phase.unwrap().signal_pair, ("L1C".to_string(), "L5Q".to_string()));
    }

    #[test]
    fn disabled_constellation_is_not_combined() {
        let mut obs = SvObservation::default();
        obs.pseudorange.insert("C1C".into(), 23_000_000.0);
        obs.pseudorange.insert("C5Q".into(), 23_000_000.0);
        assert!(compute_ionosphere_free(&obs, sp3::prelude::Constellation::BeiDou, &config()).is_none());
    }
}
