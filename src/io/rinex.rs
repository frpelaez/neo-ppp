use std::{collections::HashMap, path::Path};

use rinex::prelude::*;

use crate::io::error::IoError;

/// Approximate position of station/receptor in ECEF [meters]
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ApproxPosition {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl ApproxPosition {
    pub fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    pub fn is_valid(&self) -> bool {
        self.x != 0.0 || self.y != 0.0 || self.z != 0.0
    }
}

/// GNSS observation of a single satellite in an specific epoch
#[derive(Debug, Clone, Default)]
pub struct SvObservation {
    /// Pseudodistances (code) in meters. Key: obs code (e.g. "C1C", "C2W", "C5X"), Value: distance
    pub pseudorange: HashMap<String, f64>,
    /// Carrier phases in cycles. Key: code (e.g. "L1C", "L2W", "L5X"), Value: cycles
    pub phase: HashMap<String, f64>,
    /// Loss of Lock Indicator (LLI) by observable
    pub lli: HashMap<String, u8>,
    /// Signal-Noise ratio (SNR / C/N0 in dB-Hz) by observable
    pub snr: HashMap<String, f64>,
    /// Doppler frequency in Hz by observable (e.g. "D1C")
    pub doppler: HashMap<String, f64>,
}

/// Set of observations received from all satellites in a single epoch
#[derive(Debug, Clone)]
pub struct EpochObservation {
    /// Timestamo of the epoch
    pub epoch: rinex::prelude::Epoch,
    /// Map of observations by satellite (Constellation + PRN/SVID)
    pub sv_observations: HashMap<SV, SvObservation>,
}

/// OBS RINEX file reader
pub struct RinexObsReader {
    parsed: Rinex,
}

impl RinexObsReader {
    /// Open and parse an OBS RINEX file
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self, IoError> {
        let rinex =
            Rinex::from_file(path.as_ref()).map_err(|e| IoError::RinexParse(e.to_string()))?;

        if !rinex.is_observation_rinex() {
            return Err(IoError::UnexpectedRinexType);
        }

        Ok(Self { parsed: rinex })
    }

    /// Get the approximate position in ECEF stored in the header
    pub fn approx_position(&self) -> Option<ApproxPosition> {
        self.parsed
            .header
            .rx_position
            .map(|(x, y, z)| ApproxPosition { x, y, z })
    }

    /// Get the name of the marker/station
    pub fn marker_name(&self) -> Option<String> {
        self.parsed
            .header
            .geodetic_marker
            .as_ref()
            .map(|m| m.name.clone())
    }

    /// Extract all epochs sorte Extract all epochs sorted
    pub fn extract_epochs(&self) -> Vec<EpochObservation> {
        let mut epochs = Vec::new();

        if let Some(obs_record) = self.parsed.record.as_obs() {
            for (obs_key, obs) in obs_record {
                let epoch = obs_key.epoch;
                let mut epoch_obs = EpochObservation {
                    epoch,
                    sv_observations: HashMap::new(),
                };

                for signal_obs in &obs.signals {
                    let observable = &signal_obs.observable;
                    let sv = signal_obs.sv;
                    let code = observable.to_string();
                    let value = signal_obs.value;

                    // get or create satellite container, accumulating all signals
                    let sv_data = epoch_obs.sv_observations.entry(sv).or_default();

                    if observable.is_pseudo_range_observable() {
                        sv_data.pseudorange.insert(code.clone(), value);
                    } else if observable.is_phase_range_observable() {
                        sv_data.phase.insert(code.clone(), value);
                        if let Some(lli) = signal_obs.lli {
                            sv_data.lli.insert(code.clone(), lli.bits());
                        }
                    } else if observable.is_doppler_observable() {
                        sv_data.doppler.insert(code.clone(), value);
                    } else if observable.is_ssi_observable() {
                        sv_data.snr.insert(code.clone(), value);
                    }

                    if let Some(snr) = signal_obs.snr
                        && !observable.is_ssi_observable()
                    {
                        sv_data.snr.insert(code, snr.into());
                    }
                }

                epochs.push(epoch_obs);
            }
        }

        epochs.sort_by_key(|a| a.epoch);
        epochs
    }
}

/// NAV RINEX file reader (transmitted ephemeris)
#[allow(unused)]
pub struct RinexNavReader {
    parsed: Rinex,
}

impl RinexNavReader {
    /// Open and parse an NAV RINEX file
    pub fn from_file<P: AsRef<Path>>(path: P) -> Result<Self, IoError> {
        let rinex =
            Rinex::from_file(path.as_ref()).map_err(|e| IoError::RinexParse(e.to_string()))?;

        if !rinex.is_navigation_rinex() {
            return Err(IoError::UnexpectedRinexType);
        }

        Ok(Self { parsed: rinex })
    }
}
