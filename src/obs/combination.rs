use crate::{constants::SPEED_OF_LIGHT, io::SvObservation};

/// Standard frequencies for GPS in Hz
const GPS_F1: f64 = 1575.42_f64 * 1_000_000.0;
const GPS_F2: f64 = 1227.60_f64 * 1_000_000.0;

/// Standard wavelengths for GPS in meters
const GPS_LAMBDA1: f64 = GPS_F1 * SPEED_OF_LIGHT;
const GPS_LAMBDA2: f64 = GPS_F2 * SPEED_OF_LIGHT;

/// Result of applying Ionosphere-Free combination to a satellite
#[derive(Debug, Clone, Copy)]
pub struct IonosphereFreeResult {
    /// ionosphere-free pseudorange in meters
    pub p3: f64,
    /// ionosphere-free carrier phase in meters
    pub l3: f64,
}

/// Calculate the ionosphere-free combination for GPS using L1 and L2
pub fn compute_ionosphere_free_gps(obs: &SvObservation) -> Option<IonosphereFreeResult> {
    let p1 = obs
        .pseudorange
        .get("C1C")
        .or_else(|| obs.pseudorange.get("C1P"))?;

    let p2 = obs
        .pseudorange
        .get("C2W")
        .or_else(|| obs.pseudorange.get("C2X"))
        .or_else(|| obs.pseudorange.get("C2C"))?;

    let l1_cycles = obs.phase.get("L1C").or_else(|| obs.phase.get("L1P"))?;
    let l2_cycles = obs
        .phase
        .get("L2W")
        .or_else(|| obs.phase.get("L2X"))
        .or_else(|| obs.phase.get("L2C"))?;

    let l1_meters = l1_cycles * GPS_LAMBDA1;
    let l2_meters = l2_cycles * GPS_LAMBDA2;

    let f1_sq = GPS_F1 * GPS_F1;
    let f2_sq = GPS_F2 * GPS_F2;
    let denom = f1_sq - f2_sq;

    if denom.abs() < 1e-6 {
        return None;
    }

    let alpha1 = f1_sq / denom;
    let alpha2 = -f2_sq / denom;

    let p3 = alpha1 * p1 + alpha2 * p2;
    let l3 = alpha1 * l1_meters + alpha2 * l2_meters;

    Some(IonosphereFreeResult { p3, l3 })
}
