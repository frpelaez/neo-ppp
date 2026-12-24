use rinex::prelude::Constellation as RinexConstellation;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GnssConstellation {
    Gps,
    Galileo,
    Glonass,
    BeiDou,
}

impl From<RinexConstellation> for GnssConstellation {
    fn from(value: RinexConstellation) -> Self {
        match value {
            RinexConstellation::GPS => Self::Gps,
            RinexConstellation::Galileo => Self::Galileo,
            RinexConstellation::Glonass => Self::Glonass,
            RinexConstellation::BeiDou => Self::BeiDou,
            _ => Self::Gps,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalBand {
    GpsL1,
    GpsL2,
    GalileoE1,
    GalileoE5a,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignalDefinition {
    pub band: SignalBand,
    pub frequency_hz: f64,
    pub code_observables: Vec<String>,
    pub phase_observables: Vec<String>,
}
