# neo-ppp

`neo-ppp` is a Rust prototype for GPS and Galileo precise point positioning. It reads daily
station observations (Compact RINEX), precise satellite orbits (SP3), and precise
satellite clocks (RINEX CLK). For each epoch, it combines GPS L1/L2 observations
to remove the first-order ionospheric delay, applies orbit, clock, Earth-rotation,
relativistic, and tropospheric corrections, and updates a receiver position with
an extended Kalman filter. GPS L1/L2 and Galileo E1/E5a combinations are selected
from a YAML processing configuration. Carrier-phase measurements use float ambiguities that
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
| `--station-metadata PATH` | No | YAML station registry; defaults to `stations.yaml`. |
| `--config PATH` | No | YAML processing config; defaults to `config/global.yaml`. |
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

This is still a research prototype. It processes GPS and Galileo using
configured dual-frequency combinations, estimates float rather than fixed integer ambiguities, and assumes standard atmospheric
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

`observations.csv` has one row per GPS or Galileo satellite seen at each epoch. It records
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

## Coordinate, time, and unit conventions

Observation epochs and processing epochs use the time scale carried by the
RINEX observation epoch records. The supplied ALGO RINEX header declares GPS
for `TIME OF FIRST OBS` and `TIME OF LAST OBS`; its UTC `PGM / RUN BY / DATE`
field is file-generation metadata, not the observation time scale. The current
pipeline treats these epochs as GPST and formats product padding boundaries as
GPST. It does not convert UTC, Galileo System Time, GLONASS time, or BeiDou
time into GPST. Inputs with other epoch scales must not be mixed until explicit
conversion is implemented.

Receiver coordinates from `APPROX POSITION XYZ`, the EKF state, SP3 positions
after reading, and exported coordinates are ECEF metres. The geometry and
troposphere functions use WGS84 ellipsoid constants for receiver geodetic
latitude, longitude, and height. This is a computation convention; the code
does not transform coordinates between terrestrial reference frames or
coordinate epochs. SP3 coordinates are read in kilometres and converted to
metres by `Sp3Reader`; SP3 frame labels are compared when adjacent files are
merged, but are not transformed. The supplied products identify their frame as
`IGc20` in SP3 and `IGS20_2437` in CLK metadata; these labels are recorded as
product metadata and are not assumed to be interchangeable realizations.

RINEX code observations are interpreted as metres, carrier phase as cycles,
and signal strength as dB-Hz. Phase is converted to metres using the selected
signal wavelength before combination. Satellite clock biases from RINEX CLK
are seconds and are multiplied by the speed of light before entering the range
measurement model. Receiver clock and troposphere states, ranges, and residuals
are metres; satellite velocity is metres per second. These conversions occur
at the reader or measurement boundary, so callers of the processing interface
must use the normalized units described here.

## YAML configuration and station metadata

`config/global.yaml` controls enabled constellations, signal bands, frequencies,
RINEX code and phase observable preference order, elevation mask, and code and
phase measurement standard deviations. SNR weighting parameters are present in
the schema, but SNR weighting is currently disabled and not applied to the
measurement covariance. The selected config path and parsed configuration are
included in `summary.json`; changing a config file changes the processing
behavior and should be recorded with evaluation results.

The config loader validates the schema version, elevation mask range, positive
measurement sigmas, and two-signal definitions for enabled constellations.
GPS and Galileo are enabled by default. GLONASS and BeiDou are disabled and
have no supported signal combinations yet.

## Station metadata

`stations.yaml` is the project registry for known stations. Coordinates include
their representation, frame, reference epoch, units, source, and (when known)
accuracy. The ALGO entry records the station page's approximate ITRF
coordinates, station identifiers, location, operator, network memberships, and
RINEX provenance. The page does not identify a specific ITRF realization or
coordinate epoch, and directs precise processing to official current IGS/ITRF
coordinates and velocities propagated to the observation epoch. Its
`accuracy_m` is `null` because no uncertainty was provided. Do not use the
approximate registry coordinates as PPP ground truth. The registry does not
currently drive processing or convergence evaluation: `--reference-ecef`
remains the explicit runtime input. The code does not propagate coordinates or
transform frames.

The RINEX `APPROX POSITION XYZ` value initializes the filter and is separate
from the surveyed registry coordinate. Do not copy it into the registry as a
reference.

At startup the application parses the configured YAML registry and matches
its station to the first observation file's marker name, four-character ID, or
full station ID. The matched station record and registry path are included in
`summary.json`. A valid registry may contain stations not present in the
current run; an unmatched marker is recorded with no matched station metadata.
Registry coordinates never implicitly enable reference-based convergence.

## Processing interface

The Rust library exposes `PppProcessor::process_epoch`. A processor owns the
filter and phase-arc state across epochs, accepts one `EpochObservation` plus a
`PreciseProducts` provider, and returns an `EpochOutcome` with the filter state,
measurement counts, status, and per-satellite features. `ProductReaders` adapts
the SP3 and CLK readers to that provider interface. The CLI handles file
discovery, run summaries, convergence tracking, and CSV export separately.
