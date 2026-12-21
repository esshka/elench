# PR 05.5 — Portable lock performance

See the [reproduction steps](README.md#pr-055-portable-lock-performance),
[measurement series](../results/portable-performance.json),
[profile counts](../results/portable-profiles.json) and
[CLI and Python examples](../../crates/cli/README.md).

## Changes

Each column includes all changes from the previous column.

| Stage | Worker | Commit | Change |
| --- | --- | --- | --- |
| PR 05 | base | `04b7d1e` | Full recovery and one file for each object |
| A | indexed | `d666789` | Load the explicit selection from the value and adjacency indexes. Pin one record reader. |
| B | packed | `585a114` | Write one ordered ELP1 pack. Keep the v1 manifest and loose reader. |
| C | shared | `0e3f20d` | Add a separate archive with immutable objects and atomic manifests. |
| D | incremental | `a52f570` | Reuse verified executions on repeated saves. Stop scanning reverse pages during forward lookups. |
| E | edits | `1e934e8` | Reuse tracked inputs and encode common reads directly. Skip empty output layers and decode only the required parent fields on a write. |

The export and the archive serve different uses. Export produces an
independent directory. The archive saves multiple versions in one file.
Only a live archive handle can reuse the last verified execution set.
After restart the archive still stores each object once. Every save
resolves current evidence and checks the required objects. Never use
an output node ID alone as a cache key for its reads.

## Profile before implementation

We used macOS `sample` with a 1 ms interval on separate 100K and 1M
runs. Counts below include child frames. A thread in a system call
can contribute a sample. Concurrent workers and nested calls make
the counts unsuitable for adding or treating as elapsed milliseconds.
These instrumented runs do not enter the timing tables.

- At 1M the main thread had 4,163 samples in the capture worker.
  `LocalEngine::open_strict` accounted for 3,642. The source graph
  and the current index were reconstructed before the explicit read.
  Blob writes accounted for 2,861 samples across threads. The final
  capture was too short for a stable breakdown. Only 28 thread
  samples were available at 1M.
- An additional profile of C found 642 samples under
  `selected_fragment`. The fee and definition inputs have many
  readers. A delta can contain only reverse edges for an older
  field. A forward lookup scanned all those pages before looking
  for the actual input in the parent. Forward entries sort first.
  D checks one candidate page per layer. Reverse scans still visit
  all required pages and check their digests.
- In the mixed 1M worker, `Tracker::capture` changed from 1,713 to
  1,183 samples and `Journal::record` from 706 to 529. The total
  thread count changed from 11,914 to 10,364 samples. The final
  write path still included 1,464 samples in the database flush.
  At 100K, the first unrelated write was too short to isolate with
  this profiler. E preserves the commit policy and checks each layer
  digest before reading its header. The old file format stays valid.

## Method and correctness

The same machine ran the release binaries with the OS file cache
enabled. The comparison uses five rounds at each size. Each round
rotates the starting stage. Five rounds cannot balance six positions
exactly. There were no concurrent project builds during timed trials.
These medians describe this machine. They do not prove a cause for each
observed difference. The percentages compare adjacent available stages.
A dash means the operation was unavailable.

- The 90 control setups use the original strict atomic scale worker.
  Each generates separate mixed and history runs. The sizes exclude
  the two private definition guards. The small write row pools 100
  observations at each size and stage.
- The portable workload uses identical copies of one strict setup
  at each size. Each of 90 producer processes captures 10 bills
  with 43 nodes. The first price changes from 100 to 101. The first
  bill changes from 205 to 207. We verify both package IDs across
  all stages. The working source copy is deleted before verification,
  replay and rebuild in separate processes. Replay and rebuild include
  verification. Diff uses two verified locks. The current check uses
  a verified B and the open engine.
- Open plus capture sums the two times in each trial before taking
  the median. It excludes process startup and callback registration.
  Capture A includes the first index access after open. Capture B
  uses the same handle after the edit and excludes the edit itself.
  It writes a new independent package. Capture RSS is the peak
  for the complete producer process.
- The 45 archive trials use fresh database copies. The save timers
  exclude opening the archive and source and applying the patch.
  Export runs after the archive is reopened. The test compares the
  exported manifest and pack with the standalone B byte for byte.
  The archive process RSS includes all three saves and the export.
- At each stage the 30 B1 code, 30 B1 closure, 30 B2 and 30 B3 cases
  matched the frozen expectations. All 720 trials passed. The final
  history test checked 10,000 operations. On 10K, the six native
  binaries and five upgrade paths agreed on seven revisions and
  19,990 record and build pairs per run. An equal output with changed
  reads still produced a new lock. Rollback restored the original ID.

## Results by stage

### 10K application nodes

| Measure | PR 05 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 118.58 | 119.03 (+0.4%) | 120.92 (+1.6%) | 118.51 (-2.0%) | 120.95 (+2.1%) | 116.82 (-3.4%) |
| Compute outputs, ms | 34.64 | 34.94 (+0.9%) | 34.84 (-0.3%) | 34.75 (-0.3%) | 35.20 (+1.3%) | 33.31 (-5.4%) |
| Commit outputs, ms | 49.74 | 49.84 (+0.2%) | 49.57 (-0.5%) | 49.31 (-0.5%) | 51.15 (+3.7%) | 49.66 (-2.9%) |
| First manifest, ms | 11.36 | 11.74 (+3.4%) | 11.68 (-0.5%) | 12.12 (+3.8%) | 11.73 (-3.3%) | 12.23 (+4.3%) |
| First patch, ms | 16.47 | 16.52 (+0.3%) | 17.32 (+4.8%) | 16.64 (-3.9%) | 16.04 (-3.6%) | 15.48 (-3.5%) |
| No change, ms | 0.012 | 0.013 (+9.8%) | 0.012 (-13.3%) | 0.010 (-16.2%) | 0.014 (+43.9%) | 0.017 (+23.4%) |
| First unrelated edit, ms | 5.10 | 4.98 (-2.5%) | 4.76 (-4.4%) | 4.53 (-4.8%) | 4.89 (+7.9%) | 4.72 (-3.6%) |
| Warm patch, ms | 5.03 | 5.01 (-0.5%) | 5.01 (+0.1%) | 5.01 (+0.0%) | 5.02 (+0.1%) | 5.01 (-0.2%) |
| 1% batch, ms | 7.13 | 6.45 (-9.5%) | 7.02 (+8.8%) | 7.48 (+6.5%) | 7.43 (-0.7%) | 6.60 (-11.1%) |
| Shared fee, ms | 42.25 | 43.46 (+2.9%) | 41.15 (-5.3%) | 43.46 (+5.6%) | 42.25 (-2.8%) | 39.31 (-6.9%) |
| Full reopen, ms | 44.47 | 45.70 (+2.8%) | 43.82 (-4.1%) | 45.34 (+3.5%) | 43.58 (-3.9%) | 43.91 (+0.7%) |
| Setup RSS, MiB | 37.41 | 37.39 (-0.1%) | 37.19 (-0.5%) | 37.45 (+0.7%) | 37.34 (-0.3%) | 37.17 (-0.5%) |
| First patch RSS, MiB | 11.92 | 11.88 (-0.3%) | 11.80 (-0.7%) | 11.86 (+0.5%) | 10.80 (-8.9%) | 10.86 (+0.6%) |
| Mixed edits RSS, MiB | 37.66 | 37.81 (+0.4%) | 37.67 (-0.4%) | 37.92 (+0.7%) | 39.09 (+3.1%) | 37.88 (-3.1%) |
| Disk allocation, MiB | 16.54 | 16.54 (+0.0%) | 16.54 (+0.0%) | 16.54 (+0.0%) | 16.54 (+0.0%) | 16.54 (+0.0%) |
| Small write, ms | 4.72 | 4.82 (+2.1%) | 4.76 (-1.1%) | 4.84 (+1.5%) | 4.80 (-0.7%) | 4.83 (+0.6%) |
| Deferred fee, ms | 14.34 | 14.19 (-1.1%) | 14.35 (+1.2%) | 13.93 (-2.9%) | 13.89 (-0.3%) | 14.04 (+1.0%) |
| Dirty order, ms | 0.096 | 0.091 (-5.7%) | 0.141 (+54.6%) | 0.093 (-33.5%) | 0.122 (+31.0%) | 0.118 (-3.5%) |
| History reopen, ms | 38.88 | 38.61 (-0.7%) | 40.44 (+4.7%) | 40.98 (+1.4%) | 39.15 (-4.5%) | 38.64 (-1.3%) |

| Portable operation | PR 05 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Open graph, ms | 37.75 | 11.08 (-70.6%) | 11.16 (+0.7%) | 11.44 (+2.4%) | 12.51 (+9.4%) | 13.20 (+5.5%) |
| Capture A, ms | 394.44 | 384.46 (-2.5%) | 20.82 (-94.6%) | 21.78 (+4.6%) | 20.91 (-4.0%) | 19.82 (-5.2%) |
| Capture B, ms | 448.38 | 437.03 (-2.5%) | 18.08 (-95.9%) | 19.08 (+5.5%) | 18.80 (-1.5%) | 17.98 (-4.4%) |
| Capture process RSS, MiB | 22.81 | 16.17 (-29.1%) | 16.03 (-0.9%) | 16.20 (+1.1%) | 14.97 (-7.6%) | 15.09 (+0.8%) |
| Verify, ms | 3.20 | 4.21 (+31.6%) | 0.945 (-77.6%) | 0.994 (+5.2%) | 1.02 (+2.5%) | 0.962 (-5.6%) |
| Replay, ms | 3.83 | 3.63 (-5.3%) | 0.934 (-74.2%) | 0.946 (+1.3%) | 0.946 (-0.1%) | 0.922 (-2.5%) |
| Rebuild, ms | 52.03 | 52.55 (+1.0%) | 47.33 (-9.9%) | 50.08 (+5.8%) | 51.30 (+2.4%) | 52.12 (+1.6%) |
| Diff, ms | 0.067 | 0.072 (+8.6%) | 0.058 (-19.7%) | 0.056 (-2.9%) | 0.058 (+2.6%) | 0.055 (-4.3%) |
| Check current, ms | 2.89 | 5.98 (+107.0%) | 3.70 (-38.0%) | 3.77 (+1.7%) | 3.30 (-12.3%) | 3.37 (+2.0%) |
| Verify RSS, MiB | 7.67 | 7.84 (+2.2%) | 7.75 (-1.1%) | 7.86 (+1.4%) | 7.80 (-0.8%) | 7.86 (+0.8%) |
| Replay RSS, MiB | 7.61 | 7.83 (+2.9%) | 7.73 (-1.3%) | 7.84 (+1.4%) | 7.78 (-0.8%) | 7.91 (+1.7%) |
| Rebuild RSS, MiB | 9.28 | 9.42 (+1.5%) | 9.42 (+0.0%) | 9.50 (+0.8%) | 9.47 (-0.3%) | 9.39 (-0.8%) |
| Open plus capture A, ms | 431.89 | 397.09 (-8.1%) | 31.70 (-92.0%) | 33.22 (+4.8%) | 33.53 (+0.9%) | 32.98 (-1.6%) |
| Archive A, ms | — | — | — | 16.07 | 15.03 (-6.5%) | 16.04 (+6.7%) |
| Archive B, ms | — | — | — | 14.02 | 12.17 (-13.2%) | 12.93 (+6.2%) |
| Repeat B, ms | — | — | — | 4.45 | 2.62 (-41.1%) | 3.06 (+16.9%) |
| Export archived B, ms | — | — | — | 16.35 | 16.31 (-0.3%) | 16.13 (-1.1%) |
| Archive process RSS, MiB | — | — | — | 16.55 | 15.36 (-7.2%) | 15.33 (-0.2%) |

### 100K application nodes

| Measure | PR 05 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 1,019.72 | 1,008.97 (-1.1%) | 1,002.21 (-0.7%) | 1,015.29 (+1.3%) | 1,018.08 (+0.3%) | 1,021.54 (+0.3%) |
| Compute outputs, ms | 379.56 | 370.55 (-2.4%) | 366.01 (-1.2%) | 381.79 (+4.3%) | 379.12 (-0.7%) | 369.37 (-2.6%) |
| Commit outputs, ms | 403.67 | 416.07 (+3.1%) | 407.43 (-2.1%) | 402.42 (-1.2%) | 407.90 (+1.4%) | 413.87 (+1.5%) |
| First manifest, ms | 62.12 | 62.59 (+0.8%) | 61.45 (-1.8%) | 57.37 (-6.6%) | 59.09 (+3.0%) | 56.78 (-3.9%) |
| First patch, ms | 28.18 | 28.50 (+1.1%) | 28.01 (-1.7%) | 27.46 (-1.9%) | 19.75 (-28.1%) | 18.74 (-5.1%) |
| No change, ms | 0.026 | 0.028 (+5.7%) | 0.024 (-14.9%) | 0.018 (-25.5%) | 0.027 (+54.9%) | 0.029 (+6.3%) |
| First unrelated edit, ms | 6.00 | 5.97 (-0.4%) | 6.04 (+1.1%) | 6.01 (-0.4%) | 5.93 (-1.4%) | 6.01 (+1.3%) |
| Warm patch, ms | 5.57 | 6.11 (+9.6%) | 5.88 (-3.8%) | 6.01 (+2.3%) | 5.91 (-1.7%) | 5.84 (-1.2%) |
| 1% batch, ms | 24.76 | 25.51 (+3.0%) | 26.00 (+1.9%) | 25.25 (-2.9%) | 25.03 (-0.9%) | 24.88 (-0.6%) |
| Shared fee, ms | 495.07 | 491.36 (-0.8%) | 503.85 (+2.5%) | 498.35 (-1.1%) | 498.97 (+0.1%) | 451.86 (-9.4%) |
| Full reopen, ms | 401.80 | 403.09 (+0.3%) | 408.19 (+1.3%) | 419.09 (+2.7%) | 416.74 (-0.6%) | 421.48 (+1.1%) |
| Setup RSS, MiB | 295.70 | 296.19 (+0.2%) | 292.86 (-1.1%) | 296.89 (+1.4%) | 295.77 (-0.4%) | 294.44 (-0.4%) |
| First patch RSS, MiB | 35.47 | 35.45 (-0.1%) | 35.38 (-0.2%) | 35.44 (+0.2%) | 25.56 (-27.9%) | 25.53 (-0.1%) |
| Mixed edits RSS, MiB | 286.97 | 287.50 (+0.2%) | 285.67 (-0.6%) | 288.30 (+0.9%) | 286.16 (-0.7%) | 285.75 (-0.1%) |
| Disk allocation, MiB | 141.46 | 141.46 (+0.0%) | 141.46 (+0.0%) | 141.46 (+0.0%) | 141.46 (+0.0%) | 141.46 (+0.0%) |
| Small write, ms | 4.79 | 4.80 (+0.0%) | 4.81 (+0.4%) | 4.81 (-0.0%) | 4.82 (+0.2%) | 4.84 (+0.4%) |
| Deferred fee, ms | 108.76 | 109.21 (+0.4%) | 107.17 (-1.9%) | 107.40 (+0.2%) | 108.69 (+1.2%) | 112.79 (+3.8%) |
| Dirty order, ms | 1.64 | 1.70 (+3.7%) | 1.69 (-0.5%) | 1.66 (-1.4%) | 1.70 (+2.4%) | 1.63 (-4.2%) |
| History reopen, ms | 294.03 | 296.63 (+0.9%) | 288.91 (-2.6%) | 294.87 (+2.1%) | 298.51 (+1.2%) | 289.81 (-2.9%) |

| Portable operation | PR 05 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Open graph, ms | 331.00 | 33.71 (-89.8%) | 38.62 (+14.6%) | 37.27 (-3.5%) | 38.15 (+2.4%) | 35.96 (-5.7%) |
| Capture A, ms | 421.40 | 419.05 (-0.6%) | 31.88 (-92.4%) | 33.54 (+5.2%) | 24.21 (-27.8%) | 25.75 (+6.4%) |
| Capture B, ms | 455.85 | 391.89 (-14.0%) | 25.94 (-93.4%) | 25.00 (-3.6%) | 19.06 (-23.7%) | 18.95 (-0.6%) |
| Capture process RSS, MiB | 124.84 | 40.58 (-67.5%) | 40.42 (-0.4%) | 40.58 (+0.4%) | 30.52 (-24.8%) | 30.62 (+0.3%) |
| Verify, ms | 3.87 | 3.56 (-8.0%) | 0.895 (-74.8%) | 0.897 (+0.2%) | 0.990 (+10.4%) | 0.920 (-7.0%) |
| Replay, ms | 3.48 | 3.77 (+8.3%) | 0.877 (-76.7%) | 0.898 (+2.4%) | 0.996 (+10.9%) | 0.892 (-10.4%) |
| Rebuild, ms | 58.61 | 56.04 (-4.4%) | 53.83 (-4.0%) | 55.07 (+2.3%) | 55.52 (+0.8%) | 56.01 (+0.9%) |
| Diff, ms | 0.108 | 0.102 (-5.9%) | 0.060 (-40.8%) | 0.057 (-4.9%) | 0.060 (+5.4%) | 0.058 (-4.2%) |
| Check current, ms | 4.62 | 12.18 (+163.5%) | 8.65 (-29.0%) | 8.58 (-0.8%) | 3.37 (-60.8%) | 3.43 (+2.0%) |
| Verify RSS, MiB | 7.64 | 7.84 (+2.6%) | 7.75 (-1.1%) | 7.86 (+1.4%) | 7.72 (-1.8%) | 7.84 (+1.6%) |
| Replay RSS, MiB | 7.62 | 7.78 (+2.1%) | 7.77 (-0.1%) | 7.84 (+0.9%) | 7.75 (-1.1%) | 7.91 (+2.1%) |
| Rebuild RSS, MiB | 9.25 | 9.41 (+1.7%) | 9.39 (-0.2%) | 9.48 (+1.0%) | 9.44 (-0.4%) | 9.41 (-0.3%) |
| Open plus capture A, ms | 765.09 | 449.28 (-41.3%) | 73.35 (-83.7%) | 71.02 (-3.2%) | 64.57 (-9.1%) | 61.85 (-4.2%) |
| Archive A, ms | — | — | — | 27.10 | 18.09 (-33.3%) | 19.48 (+7.7%) |
| Archive B, ms | — | — | — | 19.83 | 13.06 (-34.2%) | 13.00 (-0.4%) |
| Repeat B, ms | — | — | — | 9.27 | 2.96 (-68.1%) | 3.00 (+1.4%) |
| Export archived B, ms | — | — | — | 16.27 | 18.14 (+11.5%) | 16.12 (-11.1%) |
| Archive process RSS, MiB | — | — | — | 40.86 | 30.91 (-24.4%) | 30.88 (-0.1%) |

### 1M application nodes

| Measure | PR 05 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 10,788.95 | 10,734.01 (-0.5%) | 10,700.50 (-0.3%) | 10,518.31 (-1.7%) | 10,608.41 (+0.9%) | 10,728.47 (+1.1%) |
| Compute outputs, ms | 4,381.56 | 4,370.68 (-0.2%) | 4,410.00 (+0.9%) | 4,353.31 (-1.3%) | 4,352.02 (-0.0%) | 4,233.37 (-2.7%) |
| Commit outputs, ms | 3,685.56 | 3,634.59 (-1.4%) | 3,702.96 (+1.9%) | 3,572.73 (-3.5%) | 3,657.70 (+2.4%) | 3,736.35 (+2.2%) |
| First manifest, ms | 50.72 | 87.85 (+73.2%) | 59.39 (-32.4%) | 56.92 (-4.1%) | 100.99 (+77.4%) | 54.48 (-46.1%) |
| First patch, ms | 118.24 | 120.65 (+2.0%) | 119.57 (-0.9%) | 118.10 (-1.2%) | 48.91 (-58.6%) | 46.31 (-5.3%) |
| No change, ms | 0.076 | 0.084 (+10.4%) | 0.071 (-15.3%) | 0.052 (-25.7%) | 0.074 (+41.0%) | 0.077 (+3.5%) |
| First unrelated edit, ms | 8.22 | 8.47 (+3.1%) | 8.11 (-4.3%) | 7.65 (-5.7%) | 7.88 (+3.1%) | 7.96 (+1.0%) |
| Warm patch, ms | 6.58 | 7.34 (+11.5%) | 6.93 (-5.6%) | 6.95 (+0.3%) | 6.50 (-6.4%) | 6.63 (+1.9%) |
| 1% batch, ms | 401.94 | 368.88 (-8.2%) | 404.68 (+9.7%) | 391.20 (-3.3%) | 381.42 (-2.5%) | 391.08 (+2.5%) |
| Shared fee, ms | 6,377.69 | 6,268.66 (-1.7%) | 6,334.51 (+1.1%) | 6,306.86 (-0.4%) | 6,115.65 (-3.0%) | 5,959.53 (-2.6%) |
| Full reopen, ms | 5,516.69 | 5,465.62 (-0.9%) | 5,447.14 (-0.3%) | 5,503.30 (+1.0%) | 5,499.89 (-0.1%) | 5,566.31 (+1.2%) |
| Setup RSS, MiB | 2,841.52 | 2,868.94 (+1.0%) | 2,966.41 (+3.4%) | 2,845.97 (-4.1%) | 3,004.02 (+5.6%) | 2,802.23 (-6.7%) |
| First patch RSS, MiB | 241.06 | 241.09 (+0.0%) | 241.09 (+0.0%) | 241.05 (-0.0%) | 141.77 (-41.2%) | 141.80 (+0.0%) |
| Mixed edits RSS, MiB | 2,556.23 | 2,575.14 (+0.7%) | 2,571.12 (-0.2%) | 2,571.91 (+0.0%) | 2,558.34 (-0.5%) | 2,556.58 (-0.1%) |
| Disk allocation, MiB | 1,351.64 | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) |
| Small write, ms | 4.91 | 4.93 (+0.5%) | 4.91 (-0.3%) | 4.98 (+1.3%) | 4.99 (+0.3%) | 4.85 (-2.7%) |
| Deferred fee, ms | 1,439.15 | 1,660.47 (+15.4%) | 1,631.82 (-1.7%) | 1,599.93 (-2.0%) | 1,758.52 (+9.9%) | 1,291.04 (-26.6%) |
| Dirty order, ms | 28.65 | 27.34 (-4.6%) | 27.66 (+1.2%) | 27.36 (-1.1%) | 27.90 (+2.0%) | 29.59 (+6.1%) |
| History reopen, ms | 4,048.17 | 4,054.47 (+0.2%) | 4,036.74 (-0.4%) | 4,050.58 (+0.3%) | 4,078.66 (+0.7%) | 4,134.44 (+1.4%) |

| Portable operation | PR 05 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Open graph, ms | 4,142.63 | 57.95 (-98.6%) | 52.09 (-10.1%) | 59.76 (+14.7%) | 57.43 (-3.9%) | 58.13 (+1.2%) |
| Capture A, ms | 397.32 | 487.34 (+22.7%) | 127.35 (-73.9%) | 127.57 (+0.2%) | 58.93 (-53.8%) | 56.32 (-4.4%) |
| Capture B, ms | 454.59 | 423.01 (-6.9%) | 73.48 (-82.6%) | 72.87 (-0.8%) | 19.25 (-73.6%) | 19.01 (-1.3%) |
| Capture process RSS, MiB | 1,138.09 | 246.73 (-78.3%) | 246.45 (-0.1%) | 246.69 (+0.1%) | 147.16 (-40.3%) | 147.25 (+0.1%) |
| Verify, ms | 3.07 | 3.08 (+0.4%) | 0.951 (-69.1%) | 0.947 (-0.4%) | 1.03 (+9.2%) | 0.992 (-4.1%) |
| Replay, ms | 2.83 | 2.90 (+2.6%) | 0.917 (-68.4%) | 0.879 (-4.2%) | 0.940 (+7.0%) | 0.915 (-2.6%) |
| Rebuild, ms | 52.09 | 52.18 (+0.2%) | 49.60 (-4.9%) | 51.08 (+3.0%) | 52.44 (+2.6%) | 52.80 (+0.7%) |
| Diff, ms | 0.092 | 0.091 (-1.2%) | 0.055 (-39.4%) | 0.053 (-4.0%) | 0.056 (+5.0%) | 0.056 (+1.6%) |
| Check current, ms | 8.00 | 57.40 (+617.8%) | 56.85 (-0.9%) | 56.92 (+0.1%) | 3.71 (-93.5%) | 3.64 (-1.9%) |
| Verify RSS, MiB | 7.62 | 7.78 (+2.1%) | 7.73 (-0.6%) | 7.81 (+1.0%) | 7.73 (-1.0%) | 7.84 (+1.4%) |
| Replay RSS, MiB | 7.62 | 7.80 (+2.4%) | 7.75 (-0.6%) | 7.86 (+1.4%) | 7.78 (-1.0%) | 7.89 (+1.4%) |
| Rebuild RSS, MiB | 9.28 | 9.44 (+1.7%) | 9.41 (-0.3%) | 9.52 (+1.2%) | 9.44 (-0.8%) | 9.41 (-0.3%) |
| Open plus capture A, ms | 4,544.13 | 548.66 (-87.9%) | 179.44 (-67.3%) | 188.71 (+5.2%) | 117.11 (-37.9%) | 113.38 (-3.2%) |
| Archive A, ms | — | — | — | 118.54 | 46.14 (-61.1%) | 48.13 (+4.3%) |
| Archive B, ms | — | — | — | 68.74 | 12.99 (-81.1%) | 13.04 (+0.4%) |
| Repeat B, ms | — | — | — | 57.48 | 3.14 (-94.5%) | 3.18 (+1.1%) |
| Export archived B, ms | — | — | — | 16.30 | 16.11 (-1.2%) | 16.25 (+0.9%) |
| Archive process RSS, MiB | — | — | — | 246.92 | 147.58 (-40.2%) | 147.50 (-0.1%) |

## Portable lock results

The selected closure contained ten bills, ten subtotals, 21 public
inputs and two definition guards at all sizes. The manifest was 25,383
bytes. Its 86 objects contained 28,214 bytes. A packed copy adds four
bytes for the ELP1 header. The number of files fell from 87 to 2.
Allocated file blocks for A fell from 372 to 56 KiB on this filesystem.
These figures exclude directory metadata.

At each size all 30 producers agreed on the pair of A and B lock IDs.
The final CLI rejected all 540 damaged inputs. We removed, truncated
and altered the render file or its pack. Both verify and replay had to
fail without producing any context. Restoring the bytes restored replay.

| Median in ms unless specified | 10K | 100K | 1M |
| --- | ---: | ---: | ---: |
| Open plus capture A, PR 05 | 431.89 | 765.09 | 4,544.13 |
| Open plus capture A, E | 32.98 | 61.85 | 113.38 |
| Speed ratio, PR 05 time divided by E time | 13.10 | 12.37 | 40.08 |
| Capture B on the same handle, E | 17.98 | 18.95 | 19.01 |
| Archive B after the edit, E | 12.93 | 13.00 | 13.04 |
| Archive B without an edit, E | 3.06 | 3.00 | 3.18 |

- **A.** At 1M, open time fell from 4,142.63 to 57.95 ms.
  The first selection now pays for the first adjacency read. Its
  capture time increased from 397.32 to 487.34 ms. The combined
  median fell to 548.66 ms. A current check rose to 57.40 ms.
- **B.** A single pack reduced 1M capture A to 127.35 ms. Replay
  including verification fell from 2.90 to 0.92 ms. Rebuild still
  includes opening a scratch database and evaluating 20 outputs.
- **C.** Saving A inserted 86 objects. After a price change, saving B
  inserted eight objects with 5,011 bytes of new payload. The archive
  reused 78 addresses. This reduced new object payload by 82.2%.
  The new manifest and database overhead are additional. The second
  save of B inserted no objects. Standalone exports still contain
  all required bytes.
- **D.** At 1M the cost of updating the archive fell from 68.74 to
  12.99 ms. The check of the current lock fell from 56.92 to 3.71 ms.
  Forward lookup also improved standalone capture. This stage combines
  a lookup correction and execution reuse. Their separate contributions
  were not measured.
- **E.** At 1M opening and exporting A met the 200 ms target. The
  producer peak of 147.25 MiB met the 250 MiB target. The warm
  standalone B export met the 50 ms target. The first capture after
  opening, excluding the open itself, still took 56.32 ms. The
  archive update missed the 10 ms target at all three sizes. All five
  1M samples were between 13.02 and 13.14 ms after rounding. Measure
  commit and flush time separately before changing the storage path.
  Keep synchronous durability for the comparison.

The selection size stayed fixed while the source graph grew. These
results do not predict the cost of exporting all nodes. A solver
selection, unavailable indexes or a walk above the sparse limit can
still require loading the full graph.

## Graph controls

- **First patch.** Time fell from 16.47 to 15.48 ms at 10K, from
  28.18 to 18.74 ms at 100K and from 118.24 to 46.31 ms at 1M.
  The major change at 1M occurred in D. The forward lookup change
  also applies to sparse mutations. The peak fell from 241.06 to
  141.80 MiB. The 1M medians now meet the earlier tentative limits
  of 111.21 ms and 207.67 MiB. The baseline here is the strict PR 05
  build. Check the compatibility path separately before a release.
- **Shared fee.** E improved on PR 05 in all five rounds at each
  size. Median time fell by 6.9% at 10K, 8.7% at 100K and 6.6% at
  1M. At 1M, D took 6.12 s and E took 5.96 s. The effect of E alone
  was 2.6%. This comparison uses a fresh baseline. Do not substitute
  the 6.69 s result from the earlier PR 05 run.
- **First unrelated write.** The 100K medians were 6.00 ms for PR 05
  and 6.01 ms for E. E was faster in three of five rounds. The
  earlier 7.78 ms result did not recur in the control. There is no
  evidence from this test that a particular change fixed that delay.
- **Other costs.** At 1M the 1% price batch moved from 401.94 to
  391.08 ms. A warm patch rose from 6.58 to 6.63 ms. At 100K a warm
  patch rose from 5.57 to 5.84 ms. At 1M the median time to order
  dirty outputs rose from 28.65 to 29.59 ms. Mixed graph edits still
  peaked near 2.5 GiB. Graph file allocation stayed at 1,351.64 MiB.
  The new archive is optional and separate from that file.

The results cover one Apple M1 Max with 32 GiB of RAM, macOS 27.2.1
and Rust 1.94.0. No provider, model or network request participated in
the graph operations. Repeat on other filesystems before generalizing
the costs of durable writes.
