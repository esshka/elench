# PR 04.1 · Derivation performance

20 December 2026 · macOS ARM64 · Rust 1.94.0 · release builds

See the [protocol and commands](README.md#pr-041-performance-comparison),
[per-trial measurements](../results/derivation-performance.json)
and [earlier PR 03 and PR 04 results](results-pr03-pr04.md).

**Decision.** Keep E for the general strict workload. Use D as a
comparison when profiling the largest fan-out case. E gave the shortest
1M initial build and first patch, and the smallest allocation at 1M.
D had the fastest 1M shared fee refresh. Strict mode stays opt-in.

## Profile before and after

Use separate 1M setup and mixed workers outside the measured series.
The macOS `sample` interval was 3 ms. The rows below are counts of
main-thread stack samples. A leaf identifies the sampled instruction.
An inclusive count includes calls under that frame. Inclusive counts
can overlap. Samples include waits and instrument overhead. They are
neither CPU seconds nor counts of system calls.

| Observation | PR 04 setup | E setup | PR 04 mixed | E mixed |
| --- | ---: | ---: | ---: | ---: |
| Samples | 8,049 | 3,719 | 8,636 | 3,532 |
| `pwrite` leaf | 1,950 | 231 | 2,061 | 250 |
| `__fcntl` leaf | 632 | 120 | 2,245 | 212 |
| `_platform_memmove` leaf | 1,310 | 161 | 200 | 119 |
| `Journal::record` inclusive | 2,303 | 1,121 | 646 | 235 |
| `Store::write_generation` inclusive | 4,144 | 1,313 | 5,345 | 1,007 |

Code inspection found four build-body encodings for one staged record.
The original mixed profile also showed repeated table opens and
ancestor traversal under `Tracker::prior`. These observations motivated
A and B. Write and copy costs motivated C. Large canonical revision
reads and the first unrelated edit motivated D and E.

The macOS heap snapshots contained 4,798,477 live allocations
(1,404,234,464 bytes) at 10 seconds in the original setup and 3,512,555
(791,801,776 bytes) at 5 seconds in E. Both snapshots were taken during
derivation, at different levels of progress. Compare the worker peak
RSS below for a common boundary.

## What changed

Each row includes the changes in the preceding rows. The comparison
starts from a fresh strict PR 04 run on the same machine. The 0.2
compatibility engine is a separate historical reference.

| Stage | Commit | Change under test |
| --- | --- | --- |
| PR 04 | `759f123` | Original strict writer, eager revision check and individual record lookups |
| A | `abad0fa` | Encode a build and its record together. Reuse the material input bytes and the graph digest. Write the canonical revision directly from sorted maps. |
| B | `0ed3ad4` | Reuse one pinned table and parent chain across all child lookups in a batch. Resolve the view only when a saved record is necessary. |
| C | `0137b6b` | Combine canonical objects into 64 KiB LZ4 blocks. Group address and conflict checks by digest prefix. Spill compressed blocks after 8 MiB. |
| D | `a509d27` | Index up to 256 output mappings per checked page. Load pages on demand. Keep a bounded decoded cache for each pinned reader. |
| E | `5026890` | Store large canonical revisions in separate compressed chunks. Keep only a descriptor in the small object table. |

C uses block compression to share repeated byte sequences within a block,
including repeated manifest fields. The address index retains one location
per object ID. A new block can still contain bytes that also occur in a
previous block. The 8 MiB threshold applies to staged compressed bytes.
Output names, IDs, unsaved graph edits and temporary index entries still
use memory proportional to the batch. The page cache counts up to 32 MiB
of decoded row storage per reader, plus collection overhead.

## Format and correctness

Back up a closed strict development file before writing to it. This
reader accepts v4, v5 and v6 files. New strict files use v7. A commit
with a new output directory or a segmented revision updates the writer
version atomically. Earlier strict writers refuse a v7 file. The inner
generation codec, canonical object IDs and API cache keys stay the same.
An ordinary 0.2 file still uses the compatibility path.

Opening the local runtime verifies the layer metadata and registered
definitions. A point lookup checks the page it uses. Call
`Store::revision` for the full revision digest and all its mapping pages.
Use `Store::object` to verify a specific record or build. A lazy open
alone does not certify the unopened pages.

The [identity comparison](../../crates/runtime/examples/strict_compare.rs)
ran the setup, mixed edits and verification on new 10K stores from all
six binaries. The final reader checked seven revisions and 19,990
record and build pairs per binary. All revision and record IDs agreed.
Each record contains the key of its build. Five more runs created a
database with each earlier worker and continued writing with E. The
upgraded histories also matched their original worker. The final head was
`6022a3c38ad3f75780b17894ad3d52da8ea90b77daf068a111f9492dd7f7d583`.

Tests include duplicate inputs, signed values, different evidence for the
same material read, a stale writer, a build conflict with v4 data, missing
chunks, a damaged output page, reads across rollback, a legacy checkpoint
and a forced temporary file. The independent Python and Rust identity
checks agreed in 30 process pairs. The final strict release build passed
all 120 fixed callback, branch and formula trials. The E03 history driver
also passed 10,000 operations across five shapes and 20 seeds per shape.
No live providers ran.

## Measurement protocol

Each stage ran five trials at each application size. Each graph has two
additional private definition nodes. The number of orders is 1,999,
19,999 or 199,999. The same setup feeds two independent copies for mixed
edits and history. Cold operations use a third copy. The original worker
checks outputs and rejects a full load on the indexed first patch and
manifest. The two suites share the setup measurement. This gives 90
setups and 180 workload runs. Timing excludes file copies.

Binary runs were sequential by stage. Size order alternated. Some local
compilation and tests overlapped the measurement campaign. The OS file
cache stayed active. Cold means a new process. Differences can include
filesystem and scheduling noise. See the individual trials before
interpreting small changes. The first unrelated edit follows full graph
loading. It is separate from the warm edit of one price and the first
indexed patch. The batch changes 1% of prices after one edit. A shared
fee affects all bills. History measures 20 writes per trial followed by
a deferred fee edit after reopen.

Each cell shows the median followed by the percentage change from the
previous column. Total change uses PR 04. Negative values mean lower
cost. The small-write row includes all 100 individual writes per size
and stage. Other rows have five observations. RSS is the peak for an
isolated worker. Disk allocation counts filesystem blocks after the
mixed fee change. The compute and commit medians are independent.

## Measurements

### 10K application nodes

| Measure | PR 04 | A | B | C | D | E | Total change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 163.20 | 143.57 (-12.0%) | 138.31 (-3.7%) | 120.53 (-12.9%) | 124.00 (+2.9%) | 123.16 (-0.7%) | -24.5% |
| Compute outputs, ms | 64.85 | 34.76 (-46.4%) | 35.14 (+1.1%) | 34.34 (-2.3%) | 34.55 (+0.6%) | 34.54 (-0.0%) | -46.7% |
| Commit outputs, ms | 65.28 | 59.99 (-8.1%) | 65.85 (+9.8%) | 51.32 (-22.1%) | 54.07 (+5.4%) | 50.97 (-5.7%) | -21.9% |
| First manifest, ms | 18.10 | 13.08 (-27.7%) | 14.41 (+10.2%) | 12.57 (-12.7%) | 12.27 (-2.4%) | 11.75 (-4.2%) | -35.1% |
| First patch, ms | 19.08 | 17.06 (-10.6%) | 17.01 (-0.3%) | 16.12 (-5.2%) | 16.25 (+0.8%) | 17.36 (+6.9%) | -9.0% |
| No change, ms | 0.02 | 0.02 (+3.9%) | 0.01 (-6.8%) | 0.01 (-20.7%) | 0.01 (+15.1%) | 0.01 (+9.5%) | -3.2% |
| First unrelated edit, ms | 5.75 | 5.13 (-10.8%) | 4.63 (-9.6%) | 5.31 (+14.5%) | 5.22 (-1.6%) | 5.30 (+1.4%) | -7.9% |
| Warm patch, ms | 5.37 | 5.45 (+1.5%) | 4.85 (-11.1%) | 5.17 (+6.7%) | 5.08 (-1.9%) | 4.85 (-4.4%) | -9.7% |
| 1% batch, ms | 8.73 | 7.86 (-10.0%) | 7.22 (-8.1%) | 6.98 (-3.4%) | 7.18 (+3.0%) | 6.96 (-3.1%) | -20.2% |
| Shared fee, ms | 97.71 | 75.30 (-22.9%) | 67.95 (-9.8%) | 44.05 (-35.2%) | 44.00 (-0.1%) | 42.96 (-2.4%) | -56.0% |
| Full reopen, ms | 45.66 | 45.33 (-0.7%) | 44.40 (-2.1%) | 44.38 (-0.0%) | 45.14 (+1.7%) | 45.33 (+0.4%) | -0.7% |
| Setup RSS, MiB | 47.97 | 46.86 (-2.3%) | 46.41 (-1.0%) | 37.30 (-19.6%) | 37.88 (+1.6%) | 37.55 (-0.9%) | -21.7% |
| First patch RSS, MiB | 12.31 | 12.23 (-0.6%) | 12.22 (-0.1%) | 12.31 (+0.7%) | 11.84 (-3.8%) | 11.81 (-0.3%) | -4.1% |
| Mixed edits RSS, MiB | 52.56 | 53.25 (+1.3%) | 51.83 (-2.7%) | 38.12 (-26.5%) | 37.77 (-0.9%) | 37.83 (+0.2%) | -28.0% |
| Disk allocation, MiB | 33.07 | 33.07 (+0.0%) | 33.07 (+0.0%) | 16.54 (-50.0%) | 16.54 (+0.0%) | 16.54 (+0.0%) | -50.0% |
| Small write, ms | 5.09 | 4.99 (-2.1%) | 4.83 (-3.2%) | 4.72 (-2.2%) | 4.71 (-0.3%) | 4.96 (+5.3%) | -2.7% |
| Deferred fee, ms | 25.35 | 21.23 (-16.2%) | 21.49 (+1.2%) | 14.55 (-32.3%) | 14.52 (-0.2%) | 15.06 (+3.8%) | -40.6% |
| Dirty order, ms | 0.11 | 0.14 (+20.0%) | 0.11 (-16.0%) | 0.13 (+12.1%) | 0.09 (-25.7%) | 0.12 (+28.9%) | +8.2% |
| History reopen, ms | 38.01 | 37.06 (-2.5%) | 38.31 (+3.4%) | 37.97 (-0.9%) | 37.67 (-0.8%) | 37.77 (+0.3%) | -0.6% |

### 100K application nodes

| Measure | PR 04 | A | B | C | D | E | Total change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 1,478.23 | 1,051.77 (-28.8%) | 1,050.41 (-0.1%) | 935.75 (-10.9%) | 940.70 (+0.5%) | 1,074.72 (+14.2%) | -27.3% |
| Compute outputs, ms | 695.67 | 360.99 (-48.1%) | 351.96 (-2.5%) | 377.39 (+7.2%) | 373.77 (-1.0%) | 381.00 (+1.9%) | -45.2% |
| Commit outputs, ms | 535.28 | 462.26 (-13.6%) | 461.47 (-0.2%) | 332.83 (-27.9%) | 331.94 (-0.3%) | 467.54 (+40.9%) | -12.7% |
| First manifest, ms | 126.83 | 137.41 (+8.3%) | 144.46 (+5.1%) | 69.09 (-52.2%) | 64.97 (-6.0%) | 66.73 (+2.7%) | -47.4% |
| First patch, ms | 31.89 | 37.66 (+18.1%) | 29.57 (-21.5%) | 30.20 (+2.1%) | 27.26 (-9.7%) | 30.32 (+11.2%) | -4.9% |
| No change, ms | 0.03 | 0.03 (+3.2%) | 0.02 (-17.8%) | 0.02 (+10.8%) | 0.03 (+9.4%) | 0.02 (-6.6%) | -4.0% |
| First unrelated edit, ms | 7.71 | 5.94 (-23.0%) | 5.77 (-2.9%) | 8.66 (+50.1%) | 7.44 (-14.0%) | 6.21 (-16.6%) | -19.5% |
| Warm patch, ms | 6.61 | 6.48 (-2.0%) | 6.39 (-1.4%) | 5.16 (-19.2%) | 5.45 (+5.6%) | 6.14 (+12.7%) | -7.1% |
| 1% batch, ms | 37.77 | 33.63 (-11.0%) | 32.78 (-2.5%) | 25.71 (-21.6%) | 25.82 (+0.4%) | 28.70 (+11.2%) | -24.0% |
| Shared fee, ms | 1,953.76 | 1,750.42 (-10.4%) | 1,545.54 (-11.7%) | 505.71 (-67.3%) | 538.80 (+6.5%) | 497.44 (-7.7%) | -74.5% |
| Full reopen, ms | 417.97 | 408.38 (-2.3%) | 413.08 (+1.1%) | 401.35 (-2.8%) | 411.69 (+2.6%) | 420.41 (+2.1%) | +0.6% |
| Setup RSS, MiB | 416.16 | 397.42 (-4.5%) | 397.16 (-0.1%) | 293.59 (-26.1%) | 297.34 (+1.3%) | 296.27 (-0.4%) | -28.8% |
| First patch RSS, MiB | 39.59 | 39.41 (-0.5%) | 39.45 (+0.1%) | 39.44 (-0.0%) | 39.48 (+0.1%) | 35.39 (-10.4%) | -10.6% |
| Mixed edits RSS, MiB | 453.14 | 448.39 (-1.0%) | 446.48 (-0.4%) | 280.48 (-37.2%) | 285.17 (+1.7%) | 285.98 (+0.3%) | -36.9% |
| Disk allocation, MiB | 254.68 | 254.68 (+0.0%) | 254.68 (+0.0%) | 143.08 (-43.8%) | 144.93 (+1.3%) | 141.46 (-2.4%) | -44.5% |
| Small write, ms | 5.02 | 5.08 (+1.1%) | 5.31 (+4.6%) | 4.70 (-11.6%) | 4.81 (+2.5%) | 4.84 (+0.6%) | -3.6% |
| Deferred fee, ms | 117.73 | 125.08 (+6.2%) | 113.00 (-9.7%) | 105.80 (-6.4%) | 116.77 (+10.4%) | 112.63 (-3.6%) | -4.3% |
| Dirty order, ms | 2.00 | 1.91 (-4.9%) | 1.71 (-10.5%) | 1.67 (-2.3%) | 1.76 (+5.5%) | 1.76 (+0.4%) | -12.0% |
| History reopen, ms | 315.42 | 299.50 (-5.0%) | 303.37 (+1.3%) | 293.58 (-3.2%) | 302.85 (+3.2%) | 311.04 (+2.7%) | -1.4% |

### 1M application nodes

| Measure | PR 04 | A | B | C | D | E | Total change |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 23,348.00 | 18,740.11 (-19.7%) | 19,856.56 (+6.0%) | 12,526.64 (-36.9%) | 11,204.39 (-10.6%) | 10,754.91 (-4.0%) | -53.9% |
| Compute outputs, ms | 7,627.10 | 4,090.59 (-46.4%) | 4,065.07 (-0.6%) | 4,384.75 (+7.9%) | 4,369.08 (-0.4%) | 4,536.63 (+3.8%) | -40.5% |
| Commit outputs, ms | 12,686.11 | 12,158.75 (-4.2%) | 13,187.96 (+8.5%) | 5,593.42 (-57.6%) | 4,327.55 (-22.6%) | 3,678.52 (-15.0%) | -71.0% |
| First manifest, ms | 146.35 | 95.74 (-34.6%) | 133.59 (+39.5%) | 98.04 (-26.6%) | 128.84 (+31.4%) | 131.71 (+2.2%) | -10.0% |
| First patch, ms | 171.53 | 175.73 (+2.4%) | 166.52 (-5.2%) | 182.82 (+9.8%) | 163.90 (-10.3%) | 117.58 (-28.3%) | -31.5% |
| No change, ms | 0.07 | 0.06 (-8.0%) | 0.08 (+18.6%) | 0.07 (-3.0%) | 0.08 (+9.3%) | 0.08 (-2.0%) | +13.4% |
| First unrelated edit, ms | 10.08 | 7.88 (-21.9%) | 7.90 (+0.3%) | 37.18 (+370.7%) | 37.17 (-0.0%) | 7.88 (-78.8%) | -21.8% |
| Warm patch, ms | 8.74 | 9.28 (+6.1%) | 8.73 (-5.9%) | 6.76 (-22.5%) | 6.58 (-2.7%) | 7.05 (+7.2%) | -19.3% |
| 1% batch, ms | 1,378.90 | 1,367.56 (-0.8%) | 1,367.92 (+0.0%) | 396.83 (-71.0%) | 383.87 (-3.3%) | 401.01 (+4.5%) | -70.9% |
| Shared fee, ms | 20,978.59 | 18,355.87 (-12.5%) | 17,686.18 (-3.6%) | 5,986.82 (-66.1%) | 5,343.51 (-10.7%) | 6,275.67 (+17.4%) | -70.1% |
| Full reopen, ms | 5,547.03 | 5,358.47 (-3.4%) | 6,772.66 (+26.4%) | 5,423.59 (-19.9%) | 5,418.56 (-0.1%) | 5,668.25 (+4.6%) | +2.2% |
| Setup RSS, MiB | 3,814.70 | 3,783.38 (-0.8%) | 3,675.72 (-2.8%) | 2,981.08 (-18.9%) | 2,878.56 (-3.4%) | 3,004.59 (+4.4%) | -21.2% |
| First patch RSS, MiB | 305.33 | 305.25 (-0.0%) | 305.28 (+0.0%) | 368.94 (+20.9%) | 369.05 (+0.0%) | 241.05 (-34.7%) | -21.1% |
| Mixed edits RSS, MiB | 3,827.80 | 3,896.45 (+1.8%) | 3,581.36 (-8.1%) | 2,566.06 (-28.3%) | 2,617.89 (+2.0%) | 2,557.47 (-2.3%) | -33.2% |
| Disk allocation, MiB | 2,526.58 | 2,526.58 (+0.0%) | 2,526.58 (+0.0%) | 1,404.96 (-44.4%) | 1,422.82 (+1.3%) | 1,351.64 (-5.0%) | -46.5% |
| Small write, ms | 5.73 | 5.83 (+1.8%) | 6.07 (+4.2%) | 5.22 (-14.0%) | 5.37 (+2.9%) | 5.16 (-3.9%) | -9.8% |
| Deferred fee, ms | 2,032.59 | 1,885.90 (-7.2%) | 2,020.43 (+7.1%) | 1,472.48 (-27.1%) | 1,591.37 (+8.1%) | 1,788.04 (+12.4%) | -12.0% |
| Dirty order, ms | 29.13 | 27.12 (-6.9%) | 28.01 (+3.3%) | 26.30 (-6.1%) | 29.01 (+10.3%) | 30.34 (+4.6%) | +4.1% |
| History reopen, ms | 4,098.67 | 4,055.16 (-1.1%) | 4,041.62 (-0.3%) | 4,039.57 (-0.1%) | 4,161.55 (+3.0%) | 4,305.77 (+3.5%) | +5.1% |

## Interpretation

- **A.** At 1M the initial compute phase fell by 46.4%. The database
  allocation stayed unchanged through B. The canonical format and
  the evidence sets stayed identical.
- **B.** The fee refresh fell by 9.8%, 11.7% and 3.6% at the three sizes.
  The initial build at 1M rose by 6.0%. The reader opens only on a
  lookup of an existing producer. It cannot explain every timing shift.
- **C.** At 1M the 1% batch fell by 71.0% and the shared refresh by
  66.1% relative to B. The first unrelated write after graph recovery
  rose from 7.90 to 37.18 ms. First-patch RSS rose by 20.9%.
- **D.** At 1M the initial output commit fell by 22.6% relative to C.
  The shared refresh fell by 10.7%. The unrelated edit stayed slow.
- **E.** Separating large revision bodies reduced the first unrelated
  edit from 37.17 to 7.88 ms at 1M. Its five samples ranged from 7.3 to
  10.6 ms, compared with 36.2 to 54.8 ms for D. First-patch RSS fell by
  34.7%. The shared refresh at 1M rose by 17.4% relative to D. D ranged
  from 5.23 to 6.27 seconds and E from 6.19 to 6.47 seconds. The two
  ranges overlap. At 100K the initial build rose by 14.2% relative to D.
  The extra chunk writes and compression need a separate controlled
  test before attributing the entire difference to this change.

Relative to PR 04, E reduced 1M mixed peak RSS by 33.2% and allocated
file space by 46.5%. Full graph reopen at 1M increased by 2.2% and
dirty ordering by 4.1%. First-manifest timings had wide ranges. At
1M they spanned 56.3–196.8 ms in PR 04 and 21.8–170.2 ms in E.

The proposed release budgets use the 0.2 compatibility path as reference.
The previous 1M comparison gave 88.97 ms and 173.06 MiB for the first
patch. The corresponding limits are 111.21 ms and 207.67 MiB. E still
exceeds both at 117.58 ms and 241.05 MiB. These older controls are
an indication only. Repeat the paired compatibility comparison on an
idle host before release. Next, profile the first sparse patch and test
a bounded revision chunk policy on the shared refresh. Keep the full
identity and migration checks in that comparison.
