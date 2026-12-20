# PR 05 — Portable local context results

Use the [commands](README.md#pr-05-portable-local-locks) to repeat the
measurements. The [sample file](../results/portable-lock.json) contains
the series, case counts, IDs and binary digests. See the
[CLI guide](../../crates/cli/README.md) for the supported scope.

## Revisions and checks

| Stage | Commit | Worker | New operation | B1 code | B1 capture | B2 | B3 |
| --- | --- | --- | --- | ---: | ---: | ---: | ---: |
| PR 04.1 | `354d62a` | base | Strict control | 30/30 | 30/30 | 30/30 | 30/30 |
| PR 05.1 | `912eb5d` | capture | Export a selected closure | 30/30 | 30/30 | 30/30 | 30/30 |
| PR 05.2 | `047b7e3` | verify | Check evidence before publication, verify and replay | 30/30 | 30/30 | 30/30 | 30/30 |
| PR 05.3 | `ed32355` | rebuild | Rebuild, compare and check current results | 30/30 | 30/30 | 30/30 | 30/30 |
| PR 05.4 | `557b88a` | cli | Add CLI and Python operations. Flush up to eight groups of blobs concurrently | 30/30 | 30/30 | 30/30 | 30/30 |

All 600 strict case trials matched the independent expected values and
reads. Both B1 variants blocked every stale pre-sync read. The separate
final history test checked 10,000 operations on five graph shapes with
20 seeds and 100 steps per shape and seed. These are regression controls.
Only the portable tests exercise the new lock operations.

The [order fixture](../../crates/cli/tests/order-v1/context.lock) has a
price of 100 and a factor of two. The CLI test changed the factor to
three. The first reported difference was the definition. The old lock
failed the current check. The new one passed. Both checks kept the
head at generation 3. The test removed the database and rebuilt 200
and 300. A separate Python reader matched the fixture ID, all seven
object digests, the recorded field read, the spec and the build. It
multiplied the source price by the stored factor and obtained 200.
The Python callback test also rebuilt a nested bill of 205 in a separate
workspace. A missing or changed callback failed the rebuild. Replay
still worked.

## Method

We used Rust 1.94.0 release builds on macOS 27.2.1 on an Apple M1 Max
with 32 GiB of RAM.
The OS file cache stayed enabled. The old workload tests use the unchanged
`local_scale.rs` and strict atomic mode. Each of the 75 control trials
creates a graph and runs mixed and history workers on independent
copies. The strict graph adds two definition guards to the stated size.
The small write row pools 20 writes per trial. Other rows show the
median of five trials. Each percentage compares two adjacent available
medians. A dash means the operation was unavailable. Small changes can
come from the host, filesystem or process start. The sample count does
not establish statistical significance.

The first sequential run overlapped builds and other tests. In that
run PR 05.3 took 12.24 s to build 1M nodes, compared with 10.72 s for
the control. We retained all five initial series under `excluded_pilot`.
For the reported control run we stopped other project work, alternated
the order of graph sizes and rotated all five versions through each
position. No portable operation runs in that workload.

The new workload holds the selection fixed at 10 bills. It copies one
base setup per graph size to each fresh producer process. A includes
20 outputs, 21 public fields and two private guards. Increase the first
price from 100 to 101, recompute the subtotal and bill, then export B.
The bill increases from 205 to 207. The timer for B excludes the edit.
The second export writes an independent directory. Shared addresses
measure potential reuse. There are no hard links or shared files.

The open timer includes full graph recovery. The capture timers exclude
open and callback registration. Peak capture RSS covers the complete
producer process, including open, both exports, the patch and any
current checks. Diff compares two verified packages. The current
check uses an already open engine and a verified B. Offline verify,
replay and rebuild each start in a separate process after the working
copy of the database is removed. Timers exclude process start and
include verification. Rebuild uses approved Rust callbacks in a new
temporary store. It checks all 20 output IDs, actual reads and final
JSON bytes. The measurements use Rust calls. CLI startup is outside
the timed path.

## Measurements

### 10K application nodes

| Measure | PR 04.1 | PR 05.1 | PR 05.2 | PR 05.3 | PR 05.4 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 124.75 | 121.94 (-2.3%) | 123.88 (+1.6%) | 122.77 (-0.9%) | 121.66 (-0.9%) |
| Compute outputs, ms | 35.79 | 36.18 (+1.1%) | 35.66 (-1.4%) | 36.53 (+2.4%) | 36.24 (-0.8%) |
| Commit outputs, ms | 51.27 | 49.45 (-3.6%) | 52.69 (+6.6%) | 50.06 (-5.0%) | 50.96 (+1.8%) |
| First manifest, ms | 11.78 | 12.31 (+4.6%) | 12.69 (+3.0%) | 12.11 (-4.6%) | 11.98 (-1.0%) |
| First patch, ms | 16.70 | 17.09 (+2.4%) | 17.18 (+0.5%) | 16.31 (-5.1%) | 16.95 (+3.9%) |
| No change, ms | 0.018 | 0.018 (+1.7%) | 0.014 (-19.6%) | 0.014 (+0.0%) | 0.015 (+4.9%) |
| First unrelated edit, ms | 5.22 | 4.96 (-4.9%) | 4.89 (-1.4%) | 4.80 (-1.8%) | 4.62 (-3.9%) |
| Warm patch, ms | 4.79 | 5.08 (+6.0%) | 5.16 (+1.5%) | 4.86 (-5.9%) | 4.78 (-1.5%) |
| 1% batch, ms | 6.65 | 6.91 (+3.9%) | 6.46 (-6.6%) | 6.83 (+5.9%) | 7.00 (+2.5%) |
| Shared fee, ms | 42.73 | 43.76 (+2.4%) | 42.12 (-3.7%) | 43.62 (+3.6%) | 42.12 (-3.4%) |
| Full reopen, ms | 46.06 | 44.84 (-2.6%) | 44.74 (-0.2%) | 45.39 (+1.4%) | 44.65 (-1.6%) |
| Setup RSS, MiB | 38.19 | 37.88 (-0.8%) | 38.48 (+1.6%) | 37.84 (-1.7%) | 37.91 (+0.2%) |
| First patch RSS, MiB | 11.81 | 11.84 (+0.3%) | 11.81 (-0.3%) | 11.83 (+0.2%) | 11.94 (+0.9%) |
| Mixed edits RSS, MiB | 37.94 | 38.08 (+0.4%) | 38.28 (+0.5%) | 38.27 (-0.0%) | 38.09 (-0.5%) |
| Disk allocation, MiB | 16.54 | 16.54 (+0.0%) | 16.54 (+0.0%) | 16.54 (+0.0%) | 16.54 (+0.0%) |
| Small write, ms | 4.83 | 4.76 (-1.5%) | 4.69 (-1.5%) | 4.77 (+1.6%) | 4.79 (+0.5%) |
| Deferred fee, ms | 14.90 | 14.51 (-2.7%) | 14.72 (+1.5%) | 14.04 (-4.6%) | 14.21 (+1.2%) |
| Dirty order, ms | 0.105 | 0.113 (+7.2%) | 0.126 (+11.2%) | 0.134 (+6.5%) | 0.127 (-5.3%) |
| History reopen, ms | 39.59 | 40.79 (+3.0%) | 38.70 (-5.1%) | 38.60 (-0.3%) | 39.50 (+2.3%) |

| Portable operation | PR 05.1 | PR 05.2 | PR 05.3 | PR 05.4 |
| --- | ---: | ---: | ---: | ---: |
| Open graph, ms | 37.54 | 36.72 (-2.2%) | 40.08 (+9.2%) | 36.28 (-9.5%) |
| Capture A, ms | 467.01 | 475.90 (+1.9%) | 499.60 (+5.0%) | 420.02 (-15.9%) |
| Capture B, ms | 518.13 | 522.87 (+0.9%) | 527.65 (+0.9%) | 439.65 (-16.7%) |
| Capture process RSS, MiB | 22.61 | 22.34 (-1.2%) | 23.39 (+4.7%) | 22.61 (-3.3%) |
| Verify, ms | — | 5.13 | 4.69 (-8.6%) | 4.55 (-2.9%) |
| Replay, ms | — | 3.83 | 3.84 (+0.1%) | 3.81 (-0.7%) |
| Rebuild, ms | — | — | 53.94 | 52.21 (-3.2%) |
| Diff, ms | — | — | 0.085 | 0.070 (-17.8%) |
| Check current, ms | — | — | 3.26 | 2.88 (-11.6%) |
| Verify RSS, MiB | — | 7.55 | 7.72 (+2.3%) | 7.62 (-1.3%) |
| Replay RSS, MiB | — | 7.56 | 7.70 (+1.9%) | 7.61 (-1.2%) |
| Rebuild RSS, MiB | — | — | 9.33 | 9.28 (-0.5%) |

### 100K application nodes

| Measure | PR 04.1 | PR 05.1 | PR 05.2 | PR 05.3 | PR 05.4 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 1,058.15 | 1,065.01 (+0.6%) | 1,039.01 (-2.4%) | 1,075.06 (+3.5%) | 1,065.83 (-0.9%) |
| Compute outputs, ms | 386.51 | 409.59 (+6.0%) | 398.20 (-2.8%) | 397.99 (-0.1%) | 404.59 (+1.7%) |
| Commit outputs, ms | 426.34 | 419.63 (-1.6%) | 422.65 (+0.7%) | 435.41 (+3.0%) | 441.11 (+1.3%) |
| First manifest, ms | 55.55 | 57.57 (+3.6%) | 60.48 (+5.0%) | 61.03 (+0.9%) | 58.69 (-3.8%) |
| First patch, ms | 28.58 | 28.46 (-0.4%) | 27.61 (-3.0%) | 28.79 (+4.3%) | 29.04 (+0.9%) |
| No change, ms | 0.028 | 0.029 (+2.1%) | 0.030 (+5.9%) | 0.025 (-16.4%) | 0.030 (+16.5%) |
| First unrelated edit, ms | 5.41 | 5.93 (+9.6%) | 6.12 (+3.2%) | 5.93 (-3.0%) | 7.78 (+31.2%) |
| Warm patch, ms | 5.84 | 5.77 (-1.1%) | 5.60 (-3.0%) | 5.74 (+2.5%) | 6.46 (+12.7%) |
| 1% batch, ms | 26.76 | 26.01 (-2.8%) | 28.07 (+7.9%) | 26.60 (-5.3%) | 26.13 (-1.8%) |
| Shared fee, ms | 525.41 | 525.30 (-0.0%) | 547.55 (+4.2%) | 521.55 (-4.7%) | 544.99 (+4.5%) |
| Full reopen, ms | 426.43 | 417.61 (-2.1%) | 435.97 (+4.4%) | 425.27 (-2.5%) | 428.68 (+0.8%) |
| Setup RSS, MiB | 296.03 | 296.16 (+0.0%) | 295.83 (-0.1%) | 295.47 (-0.1%) | 297.06 (+0.5%) |
| First patch RSS, MiB | 35.45 | 35.42 (-0.1%) | 35.42 (+0.0%) | 35.42 (+0.0%) | 35.52 (+0.3%) |
| Mixed edits RSS, MiB | 287.84 | 285.05 (-1.0%) | 285.17 (+0.0%) | 285.64 (+0.2%) | 286.61 (+0.3%) |
| Disk allocation, MiB | 141.46 | 141.46 (+0.0%) | 141.46 (+0.0%) | 141.46 (+0.0%) | 141.46 (+0.0%) |
| Small write, ms | 4.77 | 4.83 (+1.2%) | 4.72 (-2.2%) | 4.85 (+2.8%) | 4.82 (-0.6%) |
| Deferred fee, ms | 113.80 | 115.95 (+1.9%) | 117.17 (+1.0%) | 117.52 (+0.3%) | 114.90 (-2.2%) |
| Dirty order, ms | 1.73 | 1.78 (+3.0%) | 1.93 (+8.2%) | 1.92 (-0.6%) | 1.79 (-6.3%) |
| History reopen, ms | 309.50 | 317.95 (+2.7%) | 309.21 (-2.7%) | 312.17 (+1.0%) | 308.79 (-1.1%) |

| Portable operation | PR 05.1 | PR 05.2 | PR 05.3 | PR 05.4 |
| --- | ---: | ---: | ---: | ---: |
| Open graph, ms | 337.27 | 354.80 (+5.2%) | 337.21 (-5.0%) | 336.26 (-0.3%) |
| Capture A, ms | 486.76 | 503.25 (+3.4%) | 505.54 (+0.5%) | 339.95 (-32.8%) |
| Capture B, ms | 522.01 | 574.62 (+10.1%) | 523.46 (-8.9%) | 416.77 (-20.4%) |
| Capture process RSS, MiB | 124.84 | 124.67 (-0.1%) | 125.20 (+0.4%) | 125.25 (+0.0%) |
| Verify, ms | — | 5.46 | 3.01 (-44.8%) | 3.57 (+18.5%) |
| Replay, ms | — | 4.78 | 3.06 (-36.1%) | 3.89 (+27.2%) |
| Rebuild, ms | — | — | 58.09 | 57.39 (-1.2%) |
| Diff, ms | — | — | 0.057 | 0.061 (+7.3%) |
| Check current, ms | — | — | 2.99 | 2.49 (-16.8%) |
| Verify RSS, MiB | — | 7.58 | 7.69 (+1.5%) | 7.62 (-0.9%) |
| Replay RSS, MiB | — | 7.55 | 7.70 (+2.0%) | 7.67 (-0.4%) |
| Rebuild RSS, MiB | — | — | 9.34 | 9.19 (-1.6%) |

### 1M application nodes

| Measure | PR 04.1 | PR 05.1 | PR 05.2 | PR 05.3 | PR 05.4 |
| --- | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 11,228.50 | 11,130.03 (-0.9%) | 11,085.59 (-0.4%) | 11,050.21 (-0.3%) | 11,123.19 (+0.7%) |
| Compute outputs, ms | 4,604.97 | 4,668.14 (+1.4%) | 4,597.89 (-1.5%) | 4,577.68 (-0.4%) | 4,638.60 (+1.3%) |
| Commit outputs, ms | 3,867.09 | 3,792.94 (-1.9%) | 3,760.89 (-0.8%) | 3,795.17 (+0.9%) | 3,784.02 (-0.3%) |
| First manifest, ms | 66.39 | 54.12 (-18.5%) | 57.45 (+6.2%) | 59.86 (+4.2%) | 42.40 (-29.2%) |
| First patch, ms | 119.39 | 120.64 (+1.0%) | 121.29 (+0.5%) | 120.29 (-0.8%) | 122.75 (+2.0%) |
| No change, ms | 0.076 | 0.077 (+1.4%) | 0.080 (+3.5%) | 0.081 (+0.6%) | 0.077 (-4.3%) |
| First unrelated edit, ms | 8.08 | 8.13 (+0.6%) | 7.99 (-1.6%) | 8.00 (+0.1%) | 9.01 (+12.5%) |
| Warm patch, ms | 7.34 | 7.40 (+0.8%) | 8.21 (+11.0%) | 7.20 (-12.3%) | 6.83 (-5.1%) |
| 1% batch, ms | 416.85 | 426.43 (+2.3%) | 420.05 (-1.5%) | 393.78 (-6.3%) | 406.46 (+3.2%) |
| Shared fee, ms | 6,340.62 | 6,445.76 (+1.7%) | 6,477.65 (+0.5%) | 6,353.88 (-1.9%) | 6,685.25 (+5.2%) |
| Full reopen, ms | 5,968.51 | 5,964.53 (-0.1%) | 5,695.72 (-4.5%) | 5,689.37 (-0.1%) | 5,987.07 (+5.2%) |
| Setup RSS, MiB | 3,001.84 | 2,924.50 (-2.6%) | 3,008.47 (+2.9%) | 2,998.89 (-0.3%) | 2,861.89 (-4.6%) |
| First patch RSS, MiB | 241.03 | 241.12 (+0.0%) | 241.19 (+0.0%) | 241.19 (+0.0%) | 241.08 (-0.0%) |
| Mixed edits RSS, MiB | 2,567.28 | 2,557.11 (-0.4%) | 2,553.95 (-0.1%) | 2,557.91 (+0.2%) | 2,555.56 (-0.1%) |
| Disk allocation, MiB | 1,351.64 | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) |
| Small write, ms | 5.40 | 5.38 (-0.3%) | 5.02 (-6.6%) | 5.33 (+6.2%) | 5.41 (+1.4%) |
| Deferred fee, ms | 1,683.82 | 1,682.12 (-0.1%) | 1,643.99 (-2.3%) | 1,672.32 (+1.7%) | 1,675.88 (+0.2%) |
| Dirty order, ms | 28.81 | 28.73 (-0.3%) | 29.09 (+1.2%) | 28.79 (-1.0%) | 28.49 (-1.0%) |
| History reopen, ms | 4,520.88 | 4,273.07 (-5.5%) | 4,258.30 (-0.3%) | 4,208.69 (-1.2%) | 4,293.62 (+2.0%) |

| Portable operation | PR 05.1 | PR 05.2 | PR 05.3 | PR 05.4 |
| --- | ---: | ---: | ---: | ---: |
| Open graph, ms | 4,461.45 | 4,595.69 (+3.0%) | 4,608.74 (+0.3%) | 4,535.07 (-1.6%) |
| Capture A, ms | 491.11 | 505.99 (+3.0%) | 484.19 (-4.3%) | 410.39 (-15.2%) |
| Capture B, ms | 513.71 | 503.78 (-1.9%) | 514.66 (+2.2%) | 449.73 (-12.6%) |
| Capture process RSS, MiB | 1,138.44 | 1,139.91 (+0.1%) | 1,139.61 (-0.0%) | 1,138.66 (-0.1%) |
| Verify, ms | — | 4.36 | 3.03 (-30.4%) | 3.10 (+2.1%) |
| Replay, ms | — | 3.33 | 3.02 (-9.4%) | 3.30 (+9.2%) |
| Rebuild, ms | — | — | 55.70 | 51.94 (-6.7%) |
| Diff, ms | — | — | 0.077 | 0.077 (-0.6%) |
| Check current, ms | — | — | 6.74 | 8.59 (+27.4%) |
| Verify RSS, MiB | — | 7.61 | 7.67 (+0.8%) | 7.66 (-0.1%) |
| Replay RSS, MiB | — | 7.55 | 7.70 (+2.0%) | 7.67 (-0.4%) |
| Rebuild RSS, MiB | — | — | 9.31 | 9.31 (+0.0%) |

## Portable results

Each of the 60 producer processes generated the same pair of lock IDs
for its graph size, including across the four stages. The sizes have
different source revisions. We do not expect identical lock IDs across
different graph sizes. The final CLI refused all 360 checks on damaged
bundles. Each of the 60 copies had a missing, truncated and altered
render. We ran verify and replay for each fault. After restoration,
replay returned exactly the saved bytes in all 60 cases.

| Quantity | 10K | 100K | 1M |
| --- | ---: | ---: | ---: |
| Manifest A, bytes | 25,383 | 25,383 | 25,383 |
| Objects A, bytes | 28,214 | 28,214 | 28,214 |
| Total A, bytes | 53,597 | 53,597 | 53,597 |
| Common object addresses | 78/86 | 78/86 | 78/86 |
| B objects absent from A, bytes | 5,011 | 5,011 | 5,011 |

These are logical file lengths. Allocated space can be larger. The
90.7% overlap is a count of shared addresses. It does not measure disk
savings. The current second export writes the complete set again.

PR 05.4 lowered the median time to publish A from PR 05.3 by 15.9%
at 10K, 32.8% at 100K and 15.2% at 1M. The time to publish B fell by
16.7%, 20.4% and 12.6%. Each file still has a durability barrier. At
1M the five A times at PR 05.4 ranged from 392.5 to 434.9 ms. The
directory contains 86 objects for 43 nodes. This workload favors a
future comparison with a packed export format.

Independent replay used less than 8 MiB of peak RSS at each final
median. The median time for a clean rebuild was 52 to 58 ms. Opening
the 1M graph took 4.54 s and the producer process reached 1,138.66 MiB.
For a one-shot capture, opening the store costs more than writing the
selected closure. Measure an indexed capture path before increasing the
number of selected outputs. These results cover a fixed selection.
They do not measure exporting a million selected nodes. The current
object and size limits prevent such an export.


## Control results and limits

- At 1M the median initial build moved from 11.23 to 11.12 s.
  A 1% batch moved from 416.85 to 406.46 ms. The ranges overlap.
  The peak for mixed edits changed by less than 1% at every size.
  Disk allocation after mixed edits stayed the same.
- At 1M the shared fee refresh was slower in all five paired rounds.
  Its median increased by 5.4%, from 6.34 to 6.69 s. The ranges
  were 6.18–6.45 and 6.41–6.87 s. The last stage alone added 5.2%
  relative to PR 05.3. At 100K the first unrelated edit was also
  slower in all five rounds. The median increased from 5.41 to
  7.78 ms. These workloads do not call export. Profile the two
  binaries before assigning a cause to either difference.
- The 1M current check rose from 6.74 to 8.59 ms in PR 05.4. Its
  five-sample ranges overlap at 5.75–9.12 and 6.77–9.14 ms.
  Separate index lookup from evidence reconstruction in a follow-up.
- The first 1M patch took 122.75 ms with 241.08 MiB peak RSS.
  The [earlier tentative budgets](results-pr04-1.md) are 111.21 ms
  and 207.67 MiB. The control here is PR 04.1 in strict mode.
  Repeat the comparison with the released compatibility path before
  changing the default.

PR 05 rebuilds the recorded selection. Independent solver decisions,
model receipts, remote exchange, signing and historical database
reconstruction are outside this test. The measurements cover one
machine. The independent Python digest check ran locally. The CI
matrix must pass before claiming cross-platform agreement.
