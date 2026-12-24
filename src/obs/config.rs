use crate::definitions::{GnssConstellation, SignalDefinition};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessingConfig {
    pub schema_version: u32,
    pub elevation_mask_deg: f64,
    pub code_sigma_m: f64,
    pub phase_sigma_m: f64,
    pub snr_weighting: SnrWeighting,
    pub constellations: BTreeMap<GnssConstellation, ConstellationConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SnrWeighting {
    pub enabled: bool,
    pub reference_dbhz: f64,
    pub sigma_scale: f64,
    pub minimum_scale: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConstellationConfig {
    pub enabled: bool,
    pub signals: Vec<SignalDefinition>,
}

impl ProcessingConfig {
    pub fn from_file(path: &Path) -> Result<Self> {
        let s = fs::read_to_string(path)
            .with_context(|| format!("Cannot read config {}", path.display()))?;
        let c: Self = serde_yaml::from_str(&s)
            .with_context(|| format!("Cannot parse config {}", path.display()))?;
        if c.schema_version != 1
            || !c.elevation_mask_deg.is_finite()
            || !(0.0..90.0).contains(&c.elevation_mask_deg)
            || c.code_sigma_m <= 0.0
            || c.phase_sigma_m <= 0.0
        {
            bail!("Invalid processing configuration");
        }
        for (name, sys) in &c.constellations {
            if sys.enabled && sys.signals.len() != 2 {
                bail!("Enabled constellation {name:?} must define exactly two signals");
            }
        }
        Ok(c)
    }
    pub fn constellation(&self, c: GnssConstellation) -> Option<&ConstellationConfig> {
        self.constellations.get(&c).filter(|x| x.enabled)
    }
}

#[cfg(test)]
mod tests {
    use super::ProcessingConfig;
    use crate::definitions::GnssConstellation;
    use std::path::Path;

    #[test]
    fn loads_global_configuration_and_exposes_gps_and_galileo() {
        let config = ProcessingConfig::from_file(Path::new("config/global.yaml")).unwrap();
        assert_eq!(config.elevation_mask_deg, 5.0);
        assert!(config.constellation(GnssConstellation::Gps).is_some());
        assert!(config.constellation(GnssConstellation::Galileo).is_some());
        assert!(config.constellation(GnssConstellation::Glonass).is_none());
        assert!(config.constellation(GnssConstellation::BeiDou).is_none());
    }
}
