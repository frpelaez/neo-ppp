# PPP baseline evaluation

This protocol establishes a repeatable reference point for changes to the PPP
solver. Keep the original GPS-only implementation as the control until a change
has been evaluated against the same inputs and settings.

## Dataset manifest

For every evaluation run, record:

- Station marker, receiver and antenna model, firmware if known, and observation
  interval.
- Observation, SP3, and CLK product filenames and product provider/analysis
  center. Keep any adjacent-day orbit and clock files used for boundary
  coverage.
- The surveyed reference position in ECEF metres, its coordinate frame and
  epoch, source, uncertainty, and whether antenna reference point or marker
  coordinates are represented.
- Any exclusions, data gaps, known equipment changes, and the dates reserved
  for training, validation, and final testing.

Do not treat the approximate position in the RINEX header as truth. If no
surveyed reference with a documented frame is available, a run can characterize
availability and runtime, but it cannot support accuracy or convergence claims.

## Fixed run settings

Use the same input products, date range, product padding, reference ECEF,
convergence threshold, and convergence window for control and candidate runs.
Store the CLI invocation alongside the run export. For the current CLI, a
representative command is:

```sh
cargo run --release -- \
  --start-date 2026-09-01 --end-date 2026-09-01 \
  --input-dir data --output-dir results \
  --product-padding-minutes 60 \
  --reference-ecef X Y Z \
  --convergence-threshold-m 1 \
  --convergence-window-epochs 20
```

Replace `X Y Z` with the documented surveyed ECEF coordinates. Record the
repository revision and build profile as well. Run each configuration more
than once when comparing runtime; use the median runtime and note machine/load
conditions. Preserve the complete generated run directory.

## Report these metrics

Use `summary.json` for run-level counts, final position, and convergence
summary, and `epochs.csv` for time series. Report at least:

- Solved epochs / total epochs and the fraction of epochs solved.
- 3D error at the final solved epoch, plus median, 95th percentile, and maximum
  3D error over solved epochs.
- Time from first solved epoch to first threshold crossing, and time to
  confirmed convergence under the configured consecutive-epoch window. State
  the threshold and window with every result.
- Counts of missing orbit/velocity, missing clock, elevation exclusions,
  phase-arc resets, and filter failures.
- Median and 95th percentile `processing_ms` per epoch, total wall time, and
  the dataset size.

Do not compare convergence times when the threshold, window, epoch cadence, or
reference definition differs. Report unsolved epochs and later error
exceedances; a single final coordinate can hide unstable convergence.

## Split and comparison rules

For tuning or ML work, split by station and time period, not by randomly
shuffling epochs. Keep at least one station or contiguous time block untouched
until final evaluation. Do not select thresholds or features using the final
test set. Compare each candidate to the GPS-only control on identical files and
report all metrics above, including regressions. For changes affecting signal
availability, also report results by station/day and data-quality condition.

## Current limitations

The current exports support per-epoch 3D error only when `--reference-ecef` is
provided. The run summary records settings and product paths but does not
currently store file hashes, repository revision, build profile, hardware, or
aggregate error percentiles. Capture those externally with each run until the
export schema is extended. `processing_ms` is measured inside the epoch loop;
it excludes file parsing, setup, and export costs, so use summary wall time for
whole-run comparisons.
