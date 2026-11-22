# neo-ppp

`neo-ppp` is a Rust prototype for GPS precise point positioning. It reads daily
station observations (Compact RINEX), precise satellite orbits (SP3), and precise
satellite clocks (RINEX CLK). For each epoch, it combines GPS L1/L2 observations
to remove the first-order ionospheric delay, applies orbit, clock, Earth-rotation,
relativistic, and tropospheric corrections, and updates a receiver position with
an extended Kalman filter. Carrier-phase measurements use float ambiguities that
are reset when a cycle slip or tracking gap is detected.

## Run

From the repository root, run:

```sh
cargo run --release -- --start-date 2026-09-01 --end-date 2026-09-01 --input-dir data
```

All three arguments are required. The date range includes both endpoints. The
input directory must contain one observation file (`*_01D_30S_MO.crx`), one orbit
file (`*_01D_05M_ORB.SP3`), and one clock file (`*_01D_30S_CLK.CLK`) for each
requested day. Files are matched using the year and day of year in their names;
missing or ambiguous matches cause an error. Navigation files are currently
unused. The optional [Python file collector](python/file-collector/README.md) can download the
input products.

| Argument | Required | Description |
| --- | --- | --- |
| `-s`, `--start-date YYYY-MM-DD` | Yes | First day to process. |
| `-e`, `--end-date YYYY-MM-DD` | Yes | Last day to process, inclusive. Must be on or after the start date. |
| `-i`, `--input-dir PATH` | Yes | Directory containing the daily observation, SP3, and CLK files. |
| `-h`, `--help` | No | Show CLI help. |
| `-V`, `--version` | No | Show the package version. |

The program prints periodic epoch estimates and a final ECEF position, receiver
clock estimate, zenith troposphere residual, formal position uncertainty, and
counts of measurements, excluded observations, and phase-arc resets. A solution
is reported for the last epoch with enough usable observations; precise-orbit
interpolation may exclude epochs near a file boundary.

This is still a research prototype. It currently processes GPS only, estimates
float rather than fixed integer ambiguities, and assumes standard atmospheric
conditions when local weather measurements are unavailable. The printed
uncertainty comes from the filter covariance and is not an external accuracy
assessment.
