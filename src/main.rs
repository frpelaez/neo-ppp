use anyhow::{Context, Result};
use neo_ppp::{
    io::{RinexObsReader, Sp3Reader},
    obs::{compute_geometry, compute_ionosphere_free_gps},
};
use std::path::Path;

fn main() -> Result<()> {
    let obs_path = "data/ALGO00CAN_R_20262440000_01D_30S_MO.crx";
    let sp3_path = "data/GFZ0OPSRAP_20262440000_01D_05M_ORB.SP3";

    if !Path::new(obs_path).exists() {
        println!("Input file missing: {}", obs_path);
        return Ok(());
    }
    if !Path::new(sp3_path).exists() {
        println!("Input file missing: {}", sp3_path);
        return Ok(());
    }

    let obs_reader =
        RinexObsReader::from_file(obs_path).context("Error reading RINEX observations")?;
    let sp3_reader = Sp3Reader::from_file(sp3_path).context("Error reading SP3 orbits")?;

    let approx_pos = obs_reader
        .approx_position()
        .context("RINEX header does not contain station approximate position")?;

    println!(
        "Station approx position: X={:.3}, Y={:.3}, Z={:.3}",
        approx_pos.x, approx_pos.y, approx_pos.z
    );

    let epochs = obs_reader.extract_epochs();

    for epoch_obs in epochs {
        println!("=== Geometric analysis at epoch {} ===", epoch_obs.epoch);

        for (sv, sv_obs) in &epoch_obs.sv_observations {
            if sv.constellation == rinex::prelude::Constellation::GPS
                && let Some(if_res) = compute_ionosphere_free_gps(sv_obs)
                && let Ok(sat_pos_m) = sp3_reader.get_satellite_position(epoch_obs.epoch, *sv)
            {
                let geom = compute_geometry(&approx_pos, &sat_pos_m);
                println!(
                    "[GPS {}] Geometric distance = {:.3} m | P3 = {:.3} m | LOS = [{:.3}, {:.3}, {:.3}] m",
                    sv, geom.range, if_res.p3, geom.los.x, geom.los.y, geom.los.z
                );
            }
        }
    }

    Ok(())
}
