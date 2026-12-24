use std::{collections::BTreeMap, fs, path::Path};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StationRegistry {
    pub schema_version: u32,
    pub stations: BTreeMap<String, Station>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Station {
    pub station_id: String,
    pub four_character_id: String,
    pub marker_name: String,
    pub marker_number: Option<String>,
    pub location: Option<String>,
    pub operator: Option<String>,
    pub networks: Vec<String>,
    pub in_igs_network_since: Option<String>,
    pub latest_rinex_date: Option<String>,
    pub rinex_data_center: Option<String>,
    pub coordinates: StationCoordinates,
    pub receiver: Option<Equipment>,
    pub antenna: Option<Antenna>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct StationCoordinates {
    pub representation: String,
    pub frame: String,
    pub reference_epoch: Option<String>,
    pub units: String,
    pub xyz: [f64; 3],
    pub quality: String,
    pub source: String,
    pub accuracy_m: Option<f64>,
    pub processing_note: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Equipment {
    #[serde(rename = "type")]
    pub equipment_type: String,
    pub firmware: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Antenna {
    #[serde(rename = "type")]
    pub antenna_type: String,
    pub radome: Option<String>,
}

impl StationRegistry {
    pub fn from_file(path: &Path) -> Result<Self> {
        let contents = fs::read_to_string(path)
            .with_context(|| format!("Cannot read station metadata {}", path.display()))?;
        let registry: Self = serde_yaml::from_str(&contents)
            .with_context(|| format!("Cannot parse station metadata {}", path.display()))?;
        registry.validate()?;
        Ok(registry)
    }

    pub fn match_marker(&self, marker: &str) -> Option<(&str, &Station)> {
        self.stations.iter().find_map(|(key, station)| {
            (station.marker_name.eq_ignore_ascii_case(marker)
                || station.four_character_id.eq_ignore_ascii_case(marker)
                || station.station_id.eq_ignore_ascii_case(marker))
            .then_some((key.as_str(), station))
        })
    }

    fn validate(&self) -> Result<()> {
        if self.schema_version != 1 {
            bail!(
                "Unsupported station metadata schema version {}",
                self.schema_version
            );
        }
        if self.stations.is_empty() {
            bail!("Station metadata registry contains no stations");
        }
        for (key, station) in &self.stations {
            if station
                .coordinates
                .xyz
                .iter()
                .any(|value| !value.is_finite())
            {
                bail!("Station {key} has non-finite ECEF coordinates");
            }
            if station.coordinates.units != "m" {
                bail!("Station {key} ECEF coordinates must use metres");
            }
            if station
                .coordinates
                .accuracy_m
                .is_some_and(|value| !value.is_finite() || value <= 0.0)
            {
                bail!("Station {key} accuracy_m must be positive when provided");
            }
        }
        Ok(())
    }
}
