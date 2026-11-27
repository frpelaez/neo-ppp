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
input products. For full coverage at the first and last day boundaries, also
provide the preceding and following days' SP3 and CLK files; observation files
for those adjacent days are not needed.

| Argument | Required | Description |
| --- | --- | --- |
| `-s`, `--start-date YYYY-MM-DD` | Yes | First day to process. |
| `-e`, `--end-date YYYY-MM-DD` | Yes | Last day to process, inclusive. Must be on or after the start date. |
| `-i`, `--input-dir PATH` | Yes | Directory containing the daily observation, SP3, and CLK files. |
| `-o`, `--output-dir PATH` | No | Parent directory for run exports; defaults to `results`. Each run gets a new subdirectory. |
| `--product-padding-minutes N` | No | Load up to `N` minutes of orbit and clock samples from each adjacent day at every processing-day boundary; defaults to `60`. Use `0` to disable; maximum `1440`. |
| `--reference-ecef X Y Z` | No | Surveyed receiver ECEF coordinates in meters, used to compute actual position error and convergence. |
| `--convergence-threshold-m METERS` | No | Maximum 3D position error for a converged epoch; defaults to `1`. |
| `--convergence-window-epochs N` | No | Consecutive solved epochs below the threshold needed to confirm convergence; defaults to `20`. |
| `-h`, `--help` | No | Show CLI help. |
| `-V`, `--version` | No | Show the package version. |

The program prints periodic epoch estimates and a final ECEF position, receiver
clock estimate, zenith troposphere residual, formal position uncertainty, and
counts of measurements, excluded observations, and phase-arc resets. A solution
is reported for the last epoch with enough usable observations. The requested
date range controls which observations are processed. The extra SP3 and CLK
samples only support interpolation near daily boundaries. Missing adjacent
products produce a warning and may leave a boundary gap; ambiguous matches
and incompatible SP3 metadata produce an error. Orbit interpolation requires
several samples on either side, so a very short padding interval may still
leave some boundary epochs uncovered.

This is still a research prototype. It currently processes GPS only, estimates
float rather than fixed integer ambiguities, and assumes standard atmospheric
conditions when local weather measurements are unavailable. The printed
uncertainty comes from the filter covariance and is not an external accuracy
assessment.

## Run exports

Each invocation creates a unique subdirectory under `--output-dir` with three
files. `epochs.csv` has one row per observation epoch, including epochs without
a filter correction. It records solution status, estimated ECEF coordinates,
receiver clock and zenith delay residual, formal position sigmas, measurement
counts, prefit residual RMS, and processing time. Coordinates on unsolved rows
are the predicted filter state; only `status=solved` rows are position solutions.

`observations.csv` has one row per GPS satellite seen at each epoch. It records
whether the measurement entered a successful update, its rejection reason if
not, ionosphere-free code and phase values, elevation, available L1/L2 signal
strength, lock-loss flag, geometry-free phase combination, prefit residuals,
and ambiguity reset flag. Empty fields mean the value was unavailable or could
not be computed at that processing stage. Epoch numbers link the two CSV files.
Times are GPS time; distances are meters unless a column says otherwise.

`summary.json` contains the run settings, counts, final solution, and elapsed
wall time, including the adjacent product files used for boundary coverage.
With `--reference-ecef`, it also contains per-epoch 3D position error
and a convergence result. Convergence is confirmed after `N` consecutive
*solved* epochs at or below the threshold. The reported time to confirmation is
measured from the first solved epoch; an unsolved epoch breaks the streak.
Without a surveyed reference, the error columns are empty and the convergence
result is `null`. The RINEX approximate station position initializes the filter
and is not used as accuracy ground truth.

## Processing interface

The Rust library exposes `PppProcessor::process_epoch`. A processor owns the
filter and phase-arc state across epochs, accepts one `EpochObservation` plus a
`PreciseProducts` provider, and returns an `EpochOutcome` with the filter state,
measurement counts, status, and per-satellite features. `ProductReaders` adapts
the SP3 and CLK readers to that provider interface. The CLI handles file
discovery, run summaries, convergence tracking, and CSV export separately.
