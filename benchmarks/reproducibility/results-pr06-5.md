# PR 06.5 — Scalable selection locks

See the [reproduction steps](README.md#pr-065-scalable-selection-locks),
[measurement series](../results/scalable-selection.json) and
[CLI examples](../../crates/cli/README.md#large-selections-and-decision-packages).

## Builds

Each stage includes the previous changes. The new full export path
applies to strict local stores. The decision format also supports
model selections.

| Stage | Worker | Revision | Change |
| --- | --- | --- | --- |
| PR 06 | base | `8bfd674` | Full graph and a separate PR 05 proof |
| A | compact | `58d8f62` | Use graph inputs, definition bytes, record IDs and exceptions for reuse or equal output. Recreate canonical builds to check the record IDs. |
| B | pages | `6af4abe` | Store compressed pages with a length and digest. Limit the decoded stream to 2 GiB. |
| C | stream | `47f42d0` | Serialize into a page buffer. Read one page at a time and check the canonical stream digest. |
| D | decision | `2a86301` | Add a separate package for the solver, with no build records. Omit unrelated graph parts and repeated decision fields. |
| E | archive | `7a59aeb` | Store shared parts of compressed pages in a separate archive. Commit all additions and the manifest together. |

The full package keeps the original graph and byte boundary. A result
from the archived edition has the same standalone format as B. D and E
introduce optional operations. Compare the two package types within
D or E. The change in full export time between C and D does not measure
the cost of saving a decision package.

## Profile before the changes

We sampled the baseline in a separate process with macOS `sample`
at a 1 ms interval. The table gives inclusive counts for named frames
in the stack tree. A sample can enter several columns. Optimized builds
can inline functions. A missing frame does not imply zero work.

| Nodes | Capture | Old snapshot | Second key selection | Trace context | Result |
| ---: | ---: | ---: | ---: | ---: | --- |
| 10,000 | 408 | 208 | — | — | 21,000,444 bytes |
| 100,000 | 1,647 | 1,233 | 344 | 370 | Object limit |
| 1,000,000 | 13,010 | 7,479 | 6,982 | 5,052 | Render object limit |

We discarded an initial 1M profile that started before a temporary
database copy was complete. We repeated it on the complete fixture.
Only the successful profile run that reached the expected refusal
enters the table. Profile runs and development probes do not enter
the timing medians.

The original path serialized the visible result twice and resolved
its keys again. It stored a second copy of each selected node and
separate blobs for build data that the graph already identifies.
A reads record IDs in key order and derives the expected build from
the graph and its direct inputs. A changed execution decision needs
its original record. The 100K case then fits the old outer limit.
The 1M case still needs B. Its decoded stream is 667,581,069 bytes.

An initial archive probe stored whole compressed pages. One price
change affected all 13 pages at 10K. E splits those pages further for
storage. This change leaves the transfer bytes intact. The smaller
parts add archive lookups and index entries.

## Method and checks

The release workers ran in sequence on one Apple M1 Max with 32 GiB
of memory, macOS arm64 and Rust 1.94.0. The OS file cache stayed
enabled. At each size, five trials rotated the starting stage. This
does not balance all six positions exactly. The tables show medians.
Percentages compare the preceding available stage in the same row.
A dash means an unavailable operation or a refused export. The
rejected export row gives the peak memory for those refusals.

- Each build ran 30 trials of each of B1 code, B1 closure, B2 and B3.
  All 720 met the strict expectations. Checks found no incorrect
  values or read sets. Each build blocked 60 unsynchronized definitions.
- E05 compared 100 labeled contexts. The original release and final
  debug and release builds agreed on all 100 IDs. Exhaustive solver
  checks found 24 ties in 100 instances. All 400 budget checks passed.
- The 90 strict setups supplied separate mixed and history runs.
  The small write median pools 20 observations from each trial.
  The 90 explicit captures each selected ten bills and 43 evidence
  nodes. Each size preserved both original package IDs across builds.
  The 540 damage checks passed. They test the original PR 05 packages.
  Separate tests cover short, extra, changed and oversized selection
  pages, wrong IDs, different formulas and a missing full scope.
- The all-current fixture includes two private guards in addition to
  the public node count. Each normal, solver and render measurement
  opens a fresh process. The selection timer excludes open and the
  final digest. Peak RSS covers the entire process.
- Transfer workers use a disposable copy of one original fixture per
  size. Capture excludes open and callback registration. The driver
  removes the copy and any archive before starting the offline workers.
  Each scope opens the package independently and verifies it first.
  The verification row uses the decision process. Rebuild rows with
  verification add both times within each process before taking the
  median. Full rebuild runs both registered Rust callbacks as needed.
- Archive A uses the original price. B changes one price from 100 to
  101 and recomputes both affected outputs. Save B, repeat B on the
  same handle, reopen the archive, export B and compare the offline
  full rebuild with a fresh normal context. Save and update exclude
  the actual graph edit. Export includes reopening the archive.
  Added bytes count distinct object payloads. They exclude manifests,
  database pages and indexes. The complete exported package can have
  multiple copies of the same part.
- Each process in the selection experiment has a 120 s limit. We
  measured on one machine. The results do not test cross-platform
  exchange, live models or external tools.

## Results

All 270 all-current selections agreed on the length and BLAKE3 digest
of the normal JSON for each graph size. There were 75 complete source
transfers, 30 decision transfers and 15 transfers after an archive
edit. All 105 decision rebuilds and 90 full rebuilds matched the
expected bytes. No selection worker timed out. The 15 expected
refusals occurred in the baseline at 100K and 1M and in A at 1M.
We did not assign successful times or speed ratios to those operations.

- **A.** At 10K the proof change cut capture from 551 to 109 ms and
  package size from 20.03 to 6.35 MiB. A completed the full transfer
  at 100K. At 1M it refused the export before constructing a proof.
- **B.** The first successful 1M transfer took 13.46 s to capture.
  The 10K and 100K packages used about half the bytes of A. The
  reader checked both compressed and decoded lengths. The full lock
  ID stayed the same from B through E at each size.
- **C.** Streaming reduced the median capture peak at 1M from 2,884
  to 2,205 MiB. The range was wide, 2,610–3,267 MiB in B and
  1,965–2,836 MiB in C. Capture took 8.2% longer. Verification took
  19.13 s instead of 14.96 s. The decision process peak increased
  from 2,822 to 2,969 MiB. It still holds the graph, verified rows and
  solver state. The capture improvement does not apply to all reads.
- **D.** A separate decision package keeps the recorded byte boundary.
  On E at 1M it used 205.42 MiB instead of 327.41 MiB and took 7.12 s
  to capture instead of 14.31 s. Use it only when the consumer does
  not need to execute the calculations.
- **E.** At 1M the archive added 25.25 MiB after the price change,
  90.3% less than the first 259.81 MiB of distinct objects. The
  reductions at 10K and 100K were 57.0% and 85.5%. Repeating an
  unchanged revision on the same handle added zero objects and took
  516 ms at 1M. An edit still took 14.51 s. Sharing storage does not
  eliminate the new solve or the proof checks.

For a first transfer use the standalone command. Use the archive to
keep many related versions. For a fixed list of keys without solver
evidence the original PR 05 package still avoids the all-current
selection. At 1M it took 110 ms to open and capture ten bills on E.
The all-current full rebuild with verification took 43.01 s. The
same operation without verification took 24.39 s on an open package.

### Follow-up on store timings

Two original store operations crossed both investigation thresholds
from PR 06 to E, 10% and 2 ms. We repeated those measurements in six
additional pairs. Each pair used fresh copies of the same strict
fixture. The first worker alternated between the baseline and E.
The follow-up used APFS clones for both workers. It did not replace
any sample in the original series.

| Operation | Original PR 06 → E, ms | Paired PR 06 → E, ms | Median paired difference, ms | E slower |
| --- | ---: | ---: | ---: | ---: |
| First manifest, 100K | 61.98 → 70.14 | 54.76 → 52.72 | −2.35 | 2/6 |
| Unrelated setting edit, 1M | 7.98 → 10.01 | 14.91 → 15.90 | +0.09 | 3/6 |

Neither increase crossed both thresholds again. Copy strategy and
cache state can change the absolute times. A small effect could remain.
The regular first patch at 1M took 45.57 ms in PR 06 and 46.68 ms
in E. Its peak RSS changed from 141.75 to 141.81 MiB.

## Measurements

### 10K application nodes

| All current nodes | PR 06 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Open (off), ms | 36.48 | 37.34 (+2.4%) | 37.36 (+0.0%) | 37.14 (-0.6%) | 35.72 (-3.8%) | 37.81 (+5.8%) |
| Select and render (off), ms | 28.16 | 28.67 (+1.8%) | 27.86 (-2.8%) | 28.47 (+2.2%) | 28.25 (-0.8%) | 28.57 (+1.1%) |
| Peak RSS (off), MiB | 34.33 | 35.53 (+3.5%) | 35.09 (-1.2%) | 35.81 (+2.0%) | 35.06 (-2.1%) | 35.06 (+0.0%) |
| Open (solver), ms | 36.97 | 36.11 (-2.3%) | 36.15 (+0.1%) | 36.26 (+0.3%) | 35.80 (-1.3%) | 35.54 (-0.7%) |
| Select and render (solver), ms | 30.50 | 30.53 (+0.1%) | 30.22 (-1.0%) | 29.73 (-1.6%) | 29.74 (+0.0%) | 30.52 (+2.6%) |
| Peak RSS (solver), MiB | 37.97 | 38.44 (+1.2%) | 37.12 (-3.4%) | 37.11 (-0.0%) | 37.30 (+0.5%) | 37.39 (+0.3%) |
| Open (render), ms | 36.65 | 36.00 (-1.8%) | 36.92 (+2.6%) | 36.18 (-2.0%) | 36.35 (+0.5%) | 36.83 (+1.3%) |
| Select and render (render), ms | 32.74 | 32.62 (-0.3%) | 32.46 (-0.5%) | 32.26 (-0.6%) | 32.66 (+1.2%) | 34.01 (+4.1%) |
| Peak RSS (render), MiB | 38.48 | 39.41 (+2.4%) | 38.62 (-2.0%) | 38.98 (+0.9%) | 39.88 (+2.3%) | 39.45 (-1.1%) |
| Full size, MiB | 20.03 | 6.35 (-68.3%) | 3.25 (-48.9%) | 3.25 (+0.0%) | 3.25 (+0.0%) | 3.25 (+0.0%) |
| Full capture, ms | 550.83 | 108.53 (-80.3%) | 114.65 (+5.6%) | 125.68 (+9.6%) | 126.68 (+0.8%) | 125.22 (-1.2%) |
| Full capture RSS, MiB | 206.39 | 56.12 (-72.8%) | 50.17 (-10.6%) | 45.97 (-8.4%) | 46.23 (+0.6%) | 45.52 (-1.6%) |
| Full verification, ms | 271.57 | 97.48 (-64.1%) | 102.33 (+5.0%) | 138.52 (+35.4%) | 140.86 (+1.7%) | 140.32 (-0.4%) |
| Full / decision rebuild, ms | 47.52 | 46.81 (-1.5%) | 47.30 (+1.1%) | 47.82 (+1.1%) | 46.66 (-2.4%) | 45.36 (-2.8%) |
| Full / decision with verify, ms | 319.09 | 143.12 (-55.1%) | 149.63 (+4.5%) | 188.19 (+25.8%) | 187.52 (-0.4%) | 186.70 (-0.4%) |
| Full / decision RSS, MiB | 180.17 | 61.05 (-66.1%) | 59.55 (-2.5%) | 47.67 (-19.9%) | 50.16 (+5.2%) | 49.08 (-2.1%) |
| Full / full rebuild, ms | 192.34 | 189.61 (-1.4%) | 195.64 (+3.2%) | 183.08 (-6.4%) | 184.22 (+0.6%) | 191.29 (+3.8%) |
| Full / full with verify, ms | 465.72 | 290.76 (-37.6%) | 297.54 (+2.3%) | 325.17 (+9.3%) | 325.61 (+0.1%) | 328.99 (+1.0%) |
| Full / full RSS, MiB | 179.58 | 76.97 (-57.1%) | 73.88 (-4.0%) | 61.39 (-16.9%) | 60.64 (-1.2%) | 61.45 (+1.3%) |
| Decision only size, MiB | — | — | — | — | 2.03 | 2.03 (+0.0%) |
| Decision only capture, ms | — | — | — | — | 72.68 | 75.65 (+4.1%) |
| Decision only capture RSS, MiB | — | — | — | — | 40.62 | 40.48 (-0.3%) |
| Decision only verification, ms | — | — | — | — | 88.96 | 88.99 (+0.0%) |
| Decision only / decision rebuild, ms | — | — | — | — | 46.54 | 47.81 (+2.7%) |
| Decision only / decision with verify, ms | — | — | — | — | 135.83 | 137.15 (+1.0%) |
| Decision only / decision RSS, MiB | — | — | — | — | 43.12 | 41.88 (-2.9%) |
| Archive save, ms | — | — | — | — | — | 152.34 |
| Archive update, ms | — | — | — | — | — | 121.08 |
| Archive repeat, ms | — | — | — | — | — | 5.14 |
| Archive export, ms | — | — | — | — | — | 54.41 |
| Archive process RSS, MiB | — | — | — | — | — | 61.66 |
| Initial objects, MiB | — | — | — | — | — | 2.65 |
| New objects, MiB | — | — | — | — | — | 1.14 |
| Repeat objects, MiB | — | — | — | — | — | 0.000 |
| Edited export, MiB | — | — | — | — | — | 3.25 |
| Edited full rebuild, ms | — | — | — | — | — | 191.02 |

| Strict store | PR 06 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 119.94 | 119.93 (-0.0%) | 121.16 (+1.0%) | 121.86 (+0.6%) | 116.95 (-4.0%) | 123.10 (+5.3%) |
| Compute outputs, ms | 34.55 | 34.13 (-1.2%) | 34.73 (+1.8%) | 34.50 (-0.7%) | 34.08 (-1.2%) | 34.50 (+1.2%) |
| Commit outputs, ms | 51.06 | 52.05 (+1.9%) | 50.88 (-2.3%) | 51.78 (+1.8%) | 49.47 (-4.5%) | 51.94 (+5.0%) |
| First manifest, ms | 12.17 | 12.72 (+4.5%) | 12.54 (-1.4%) | 12.08 (-3.7%) | 12.30 (+1.8%) | 11.72 (-4.7%) |
| First patch, ms | 15.68 | 15.46 (-1.4%) | 16.51 (+6.8%) | 14.86 (-10.0%) | 16.09 (+8.3%) | 16.26 (+1.1%) |
| No change, ms | 0.011 | 0.013 (+23.9%) | 0.012 (-8.9%) | 0.009 (-29.3%) | 0.013 (+48.3%) | 0.012 (-5.4%) |
| First unrelated edit, ms | 4.84 | 4.63 (-4.3%) | 5.15 (+11.2%) | 5.38 (+4.5%) | 5.07 (-5.7%) | 4.93 (-2.9%) |
| Warm patch, ms | 5.09 | 5.26 (+3.5%) | 4.97 (-5.6%) | 5.10 (+2.6%) | 5.25 (+3.0%) | 5.02 (-4.4%) |
| 1% batch, ms | 6.63 | 7.01 (+5.7%) | 6.83 (-2.6%) | 6.80 (-0.4%) | 6.52 (-4.2%) | 6.69 (+2.6%) |
| Shared fee, ms | 38.78 | 39.93 (+3.0%) | 37.51 (-6.1%) | 37.30 (-0.6%) | 37.64 (+0.9%) | 40.25 (+6.9%) |
| Full reopen, ms | 43.86 | 45.82 (+4.5%) | 43.56 (-4.9%) | 44.27 (+1.6%) | 44.69 (+0.9%) | 45.19 (+1.1%) |
| Setup RSS, MiB | 37.44 | 37.52 (+0.2%) | 37.38 (-0.4%) | 37.75 (+1.0%) | 37.41 (-0.9%) | 37.48 (+0.2%) |
| First patch RSS, MiB | 10.88 | 10.81 (-0.6%) | 10.97 (+1.5%) | 10.92 (-0.5%) | 10.92 (+0.0%) | 10.86 (-0.5%) |
| Mixed edits RSS, MiB | 37.72 | 38.11 (+1.0%) | 37.95 (-0.4%) | 37.73 (-0.6%) | 38.03 (+0.8%) | 37.89 (-0.4%) |
| Disk allocation, MiB | 16.54 | 16.54 (+0.0%) | 16.54 (+0.0%) | 16.54 (+0.0%) | 16.54 (+0.0%) | 16.54 (+0.0%) |
| Small write, ms | 4.81 | 4.95 (+3.1%) | 4.89 (-1.3%) | 4.90 (+0.2%) | 4.93 (+0.7%) | 4.90 (-0.7%) |
| Deferred fee, ms | 14.27 | 14.70 (+3.0%) | 14.41 (-2.0%) | 14.94 (+3.7%) | 14.24 (-4.7%) | 13.75 (-3.5%) |
| Dirty order, ms | 0.085 | 0.101 (+19.7%) | 0.090 (-11.1%) | 0.088 (-2.8%) | 0.083 (-5.5%) | 0.097 (+16.7%) |
| History reopen, ms | 40.57 | 40.35 (-0.5%) | 41.52 (+2.9%) | 38.51 (-7.2%) | 39.43 (+2.4%) | 40.14 (+1.8%) |

| Explicit selection of 10 bills | PR 06 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Open graph, ms | 12.27 | 12.35 (+0.7%) | 12.15 (-1.6%) | 11.71 (-3.7%) | 12.80 (+9.3%) | 11.36 (-11.2%) |
| Capture A, ms | 19.99 | 27.79 (+39.0%) | 19.88 (-28.5%) | 21.34 (+7.4%) | 21.23 (-0.5%) | 20.09 (-5.4%) |
| Capture B, ms | 20.39 | 20.36 (-0.2%) | 18.93 (-7.0%) | 19.01 (+0.4%) | 18.95 (-0.3%) | 18.57 (-2.0%) |
| Capture process RSS, MiB | 15.11 | 15.14 (+0.2%) | 15.19 (+0.3%) | 15.25 (+0.4%) | 14.98 (-1.8%) | 15.19 (+1.4%) |
| Verify, ms | 0.961 | 0.976 (+1.5%) | 1.03 (+5.9%) | 0.945 (-8.5%) | 0.963 (+1.9%) | 0.963 (-0.0%) |
| Replay, ms | 0.891 | 0.926 (+4.0%) | 0.906 (-2.2%) | 0.921 (+1.6%) | 0.946 (+2.7%) | 0.923 (-2.4%) |
| Rebuild, ms | 52.03 | 50.52 (-2.9%) | 47.81 (-5.4%) | 50.30 (+5.2%) | 50.12 (-0.4%) | 52.53 (+4.8%) |
| Diff, ms | 0.057 | 0.060 (+4.1%) | 0.058 (-2.0%) | 0.058 (-0.4%) | 0.058 (-1.2%) | 0.062 (+8.5%) |
| Check current, ms | 3.29 | 3.30 (+0.3%) | 3.61 (+9.4%) | 3.47 (-3.9%) | 3.36 (-3.1%) | 3.56 (+5.9%) |
| Verify RSS, MiB | 7.80 | 7.78 (-0.3%) | 7.75 (-0.4%) | 7.84 (+1.2%) | 7.83 (-0.1%) | 7.80 (-0.4%) |
| Replay RSS, MiB | 7.75 | 7.83 (+1.0%) | 7.81 (-0.3%) | 7.86 (+0.6%) | 7.84 (-0.3%) | 7.81 (-0.4%) |
| Rebuild RSS, MiB | 9.42 | 9.39 (-0.3%) | 9.48 (+1.0%) | 9.53 (+0.5%) | 9.47 (-0.6%) | 9.47 (+0.0%) |
| Open plus capture A, ms | 32.26 | 39.83 (+23.5%) | 32.03 (-19.6%) | 32.68 (+2.0%) | 34.03 (+4.1%) | 33.73 (-0.9%) |
| Archive A, ms | 16.11 | 14.08 (-12.6%) | 15.07 (+7.1%) | 15.22 (+1.0%) | 15.09 (-0.8%) | 15.09 (-0.0%) |
| Archive B, ms | 13.03 | 13.00 (-0.2%) | 12.06 (-7.3%) | 13.30 (+10.3%) | 13.02 (-2.1%) | 13.04 (+0.1%) |
| Repeat B, ms | 3.02 | 2.82 (-6.6%) | 2.83 (+0.2%) | 3.03 (+7.2%) | 2.99 (-1.4%) | 3.22 (+7.7%) |
| Export archived B, ms | 17.07 | 16.89 (-1.0%) | 16.29 (-3.6%) | 16.35 (+0.4%) | 16.99 (+3.9%) | 16.13 (-5.0%) |
| Archive process RSS, MiB | 15.39 | 15.28 (-0.7%) | 15.38 (+0.7%) | 15.47 (+0.6%) | 15.52 (+0.3%) | 15.55 (+0.2%) |

### 100K application nodes

| All current nodes | PR 06 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Open (off), ms | 321.75 | 317.24 (-1.4%) | 309.17 (-2.5%) | 309.99 (+0.3%) | 305.28 (-1.5%) | 313.17 (+2.6%) |
| Select and render (off), ms | 337.90 | 348.80 (+3.2%) | 329.38 (-5.6%) | 342.94 (+4.1%) | 337.68 (-1.5%) | 346.79 (+2.7%) |
| Peak RSS (off), MiB | 227.89 | 225.64 (-1.0%) | 225.83 (+0.1%) | 225.64 (-0.1%) | 224.72 (-0.4%) | 226.70 (+0.9%) |
| Open (solver), ms | 311.43 | 306.79 (-1.5%) | 300.11 (-2.2%) | 309.43 (+3.1%) | 309.12 (-0.1%) | 310.42 (+0.4%) |
| Select and render (solver), ms | 372.01 | 351.37 (-5.5%) | 385.29 (+9.7%) | 366.25 (-4.9%) | 369.23 (+0.8%) | 352.35 (-4.6%) |
| Peak RSS (solver), MiB | 242.38 | 244.03 (+0.7%) | 244.89 (+0.4%) | 244.08 (-0.3%) | 243.22 (-0.4%) | 244.28 (+0.4%) |
| Open (render), ms | 313.54 | 310.36 (-1.0%) | 313.81 (+1.1%) | 300.23 (-4.3%) | 302.82 (+0.9%) | 310.33 (+2.5%) |
| Select and render (render), ms | 393.12 | 386.68 (-1.6%) | 378.86 (-2.0%) | 384.14 (+1.4%) | 383.31 (-0.2%) | 385.52 (+0.6%) |
| Peak RSS (render), MiB | 281.78 | 291.45 (+3.4%) | 288.78 (-0.9%) | 280.56 (-2.8%) | 287.00 (+2.3%) | 281.62 (-1.9%) |
| Rejected export RSS, MiB | 431.28 | — | — | — | — | — |
| Full size, MiB | — | 63.65 | 32.75 (-48.6%) | 32.75 (+0.0%) | 32.75 (+0.0%) | 32.75 (+0.0%) |
| Full capture, ms | — | 1,096.17 | 1,101.03 (+0.4%) | 1,218.06 (+10.6%) | 1,192.12 (-2.1%) | 1,199.84 (+0.6%) |
| Full capture RSS, MiB | — | 456.67 | 395.86 (-13.3%) | 328.45 (-17.0%) | 341.42 (+3.9%) | 330.47 (-3.2%) |
| Full verification, ms | — | 1,152.90 | 1,142.34 (-0.9%) | 1,579.34 (+38.3%) | 1,539.28 (-2.5%) | 1,550.59 (+0.7%) |
| Full / decision rebuild, ms | — | 550.81 | 578.69 (+5.1%) | 575.02 (-0.6%) | 573.97 (-0.2%) | 580.20 (+1.1%) |
| Full / decision with verify, ms | — | 1,713.68 | 1,728.16 (+0.8%) | 2,139.36 (+23.8%) | 2,113.24 (-1.2%) | 2,148.52 (+1.7%) |
| Full / decision RSS, MiB | — | 364.06 | 357.00 (-1.9%) | 357.00 (+0.0%) | 363.34 (+1.8%) | 362.55 (-0.2%) |
| Full / full rebuild, ms | — | 1,758.18 | 1,771.87 (+0.8%) | 1,697.45 (-4.2%) | 1,742.12 (+2.6%) | 1,777.90 (+2.1%) |
| Full / full with verify, ms | — | 2,940.08 | 2,934.57 (-0.2%) | 3,256.78 (+11.0%) | 3,315.58 (+1.8%) | 3,318.92 (+0.1%) |
| Full / full RSS, MiB | — | 528.41 | 513.70 (-2.8%) | 536.33 (+4.4%) | 513.84 (-4.2%) | 550.47 (+7.1%) |
| Decision only size, MiB | — | — | — | — | 20.54 | 20.54 (+0.0%) |
| Decision only capture, ms | — | — | — | — | 602.28 | 617.81 (+2.6%) |
| Decision only capture RSS, MiB | — | — | — | — | 289.30 | 287.31 (-0.7%) |
| Decision only verification, ms | — | — | — | — | 975.44 | 970.67 (-0.5%) |
| Decision only / decision rebuild, ms | — | — | — | — | 585.45 | 572.83 (-2.2%) |
| Decision only / decision with verify, ms | — | — | — | — | 1,545.94 | 1,547.50 (+0.1%) |
| Decision only / decision RSS, MiB | — | — | — | — | 317.83 | 315.17 (-0.8%) |
| Archive save, ms | — | — | — | — | — | 1,352.70 |
| Archive update, ms | — | — | — | — | — | 1,211.97 |
| Archive repeat, ms | — | — | — | — | — | 49.45 |
| Archive export, ms | — | — | — | — | — | 109.50 |
| Archive process RSS, MiB | — | — | — | — | — | 476.52 |
| Initial objects, MiB | — | — | — | — | — | 26.14 |
| New objects, MiB | — | — | — | — | — | 3.78 |
| Repeat objects, MiB | — | — | — | — | — | 0.000 |
| Edited export, MiB | — | — | — | — | — | 32.75 |
| Edited full rebuild, ms | — | — | — | — | — | 1,759.28 |

| Strict store | PR 06 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 1,049.05 | 1,021.83 (-2.6%) | 1,048.19 (+2.6%) | 1,027.86 (-1.9%) | 1,001.47 (-2.6%) | 1,039.28 (+3.8%) |
| Compute outputs, ms | 376.19 | 354.36 (-5.8%) | 349.31 (-1.4%) | 365.82 (+4.7%) | 349.39 (-4.5%) | 383.79 (+9.8%) |
| Commit outputs, ms | 437.76 | 428.85 (-2.0%) | 445.05 (+3.8%) | 430.93 (-3.2%) | 431.71 (+0.2%) | 428.70 (-0.7%) |
| First manifest, ms | 61.98 | 65.46 (+5.6%) | 63.26 (-3.4%) | 59.61 (-5.8%) | 61.44 (+3.1%) | 70.14 (+14.2%) |
| First patch, ms | 18.12 | 19.28 (+6.4%) | 19.04 (-1.2%) | 19.76 (+3.8%) | 20.39 (+3.2%) | 19.87 (-2.6%) |
| No change, ms | 0.027 | 0.025 (-6.7%) | 0.029 (+14.3%) | 0.013 (-54.9%) | 0.029 (+119.2%) | 0.030 (+7.0%) |
| First unrelated edit, ms | 6.26 | 6.05 (-3.3%) | 6.03 (-0.4%) | 6.08 (+0.7%) | 6.05 (-0.5%) | 6.09 (+0.8%) |
| Warm patch, ms | 5.96 | 6.00 (+0.7%) | 6.03 (+0.6%) | 6.01 (-0.5%) | 6.02 (+0.2%) | 6.16 (+2.3%) |
| 1% batch, ms | 26.21 | 23.81 (-9.1%) | 24.93 (+4.7%) | 24.80 (-0.5%) | 26.53 (+7.0%) | 25.28 (-4.7%) |
| Shared fee, ms | 501.95 | 464.02 (-7.6%) | 461.45 (-0.6%) | 472.54 (+2.4%) | 471.42 (-0.2%) | 466.41 (-1.1%) |
| Full reopen, ms | 424.78 | 408.81 (-3.8%) | 404.12 (-1.1%) | 429.26 (+6.2%) | 411.89 (-4.0%) | 407.32 (-1.1%) |
| Setup RSS, MiB | 296.02 | 297.39 (+0.5%) | 295.81 (-0.5%) | 293.92 (-0.6%) | 295.02 (+0.4%) | 295.67 (+0.2%) |
| First patch RSS, MiB | 25.58 | 25.50 (-0.3%) | 25.67 (+0.7%) | 25.56 (-0.4%) | 25.59 (+0.1%) | 25.62 (+0.1%) |
| Mixed edits RSS, MiB | 287.19 | 285.28 (-0.7%) | 285.84 (+0.2%) | 285.11 (-0.3%) | 286.73 (+0.6%) | 285.25 (-0.5%) |
| Disk allocation, MiB | 141.46 | 141.46 (+0.0%) | 141.46 (+0.0%) | 141.46 (+0.0%) | 141.46 (+0.0%) | 141.46 (+0.0%) |
| Small write, ms | 4.95 | 4.85 (-2.0%) | 5.00 (+3.0%) | 4.98 (-0.3%) | 4.99 (+0.1%) | 4.97 (-0.3%) |
| Deferred fee, ms | 110.08 | 110.34 (+0.2%) | 111.85 (+1.4%) | 110.64 (-1.1%) | 114.47 (+3.5%) | 111.70 (-2.4%) |
| Dirty order, ms | 1.75 | 1.75 (-0.2%) | 1.64 (-6.3%) | 1.63 (-0.5%) | 1.85 (+13.7%) | 1.67 (-9.9%) |
| History reopen, ms | 294.05 | 296.61 (+0.9%) | 310.37 (+4.6%) | 297.12 (-4.3%) | 314.01 (+5.7%) | 315.61 (+0.5%) |

| Explicit selection of 10 bills | PR 06 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Open graph, ms | 35.31 | 34.41 (-2.6%) | 34.20 (-0.6%) | 33.91 (-0.9%) | 34.88 (+2.9%) | 31.15 (-10.7%) |
| Capture A, ms | 26.74 | 27.79 (+3.9%) | 28.16 (+1.3%) | 27.98 (-0.6%) | 27.74 (-0.9%) | 25.77 (-7.1%) |
| Capture B, ms | 19.02 | 18.99 (-0.1%) | 18.87 (-0.7%) | 18.95 (+0.4%) | 18.97 (+0.2%) | 17.96 (-5.3%) |
| Capture process RSS, MiB | 30.77 | 30.64 (-0.4%) | 30.55 (-0.3%) | 30.91 (+1.2%) | 30.67 (-0.8%) | 30.66 (-0.0%) |
| Verify, ms | 0.964 | 0.948 (-1.6%) | 0.951 (+0.3%) | 0.947 (-0.4%) | 0.935 (-1.3%) | 0.947 (+1.3%) |
| Replay, ms | 0.898 | 0.920 (+2.5%) | 0.887 (-3.6%) | 0.876 (-1.2%) | 0.894 (+2.0%) | 0.889 (-0.5%) |
| Rebuild, ms | 56.69 | 54.97 (-3.0%) | 57.44 (+4.5%) | 56.76 (-1.2%) | 53.60 (-5.6%) | 53.01 (-1.1%) |
| Diff, ms | 0.064 | 0.061 (-5.4%) | 0.060 (-1.5%) | 0.060 (+0.5%) | 0.052 (-13.2%) | 0.059 (+12.7%) |
| Check current, ms | 3.39 | 3.41 (+0.7%) | 3.65 (+7.0%) | 3.54 (-3.0%) | 3.42 (-3.5%) | 3.61 (+5.7%) |
| Verify RSS, MiB | 7.77 | 7.77 (+0.0%) | 7.75 (-0.3%) | 7.88 (+1.7%) | 7.81 (-0.9%) | 7.78 (-0.4%) |
| Replay RSS, MiB | 7.80 | 7.88 (+1.0%) | 7.75 (-1.6%) | 7.88 (+1.7%) | 7.86 (-0.3%) | 7.81 (-0.6%) |
| Rebuild RSS, MiB | 9.53 | 9.41 (-1.3%) | 9.45 (+0.4%) | 9.53 (+0.8%) | 9.45 (-0.8%) | 9.47 (+0.2%) |
| Open plus capture A, ms | 62.06 | 61.61 (-0.7%) | 62.75 (+1.8%) | 62.46 (-0.5%) | 67.62 (+8.3%) | 57.95 (-14.3%) |
| Archive A, ms | 19.00 | 19.06 (+0.3%) | 18.16 (-4.7%) | 18.09 (-0.4%) | 19.07 (+5.4%) | 17.95 (-5.9%) |
| Archive B, ms | 12.94 | 12.04 (-7.0%) | 12.98 (+7.9%) | 13.00 (+0.1%) | 12.98 (-0.2%) | 14.54 (+12.0%) |
| Repeat B, ms | 3.10 | 2.97 (-4.3%) | 2.89 (-2.7%) | 3.03 (+4.9%) | 3.01 (-0.6%) | 2.77 (-7.9%) |
| Export archived B, ms | 15.98 | 16.12 (+0.9%) | 16.34 (+1.4%) | 15.33 (-6.2%) | 16.13 (+5.3%) | 16.16 (+0.2%) |
| Archive process RSS, MiB | 30.95 | 30.81 (-0.5%) | 30.83 (+0.1%) | 31.05 (+0.7%) | 30.92 (-0.4%) | 30.97 (+0.2%) |

### 1M application nodes

| All current nodes | PR 06 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Open (off), ms | 5,007.46 | 5,053.44 (+0.9%) | 4,762.97 (-5.7%) | 5,084.79 (+6.8%) | 5,183.98 (+2.0%) | 4,959.78 (-4.3%) |
| Select and render (off), ms | 4,459.00 | 4,356.14 (-2.3%) | 4,487.41 (+3.0%) | 4,506.67 (+0.4%) | 4,577.86 (+1.6%) | 4,493.56 (-1.8%) |
| Peak RSS (off), MiB | 1,968.61 | 1,968.92 (+0.0%) | 1,986.47 (+0.9%) | 1,971.61 (-0.7%) | 1,967.42 (-0.2%) | 1,967.34 (-0.0%) |
| Open (solver), ms | 4,218.82 | 4,340.27 (+2.9%) | 4,156.96 (-4.2%) | 4,298.72 (+3.4%) | 4,338.67 (+0.9%) | 4,179.61 (-3.7%) |
| Select and render (solver), ms | 4,797.84 | 4,976.45 (+3.7%) | 4,728.34 (-5.0%) | 4,895.39 (+3.5%) | 4,906.11 (+0.2%) | 4,943.95 (+0.8%) |
| Peak RSS (solver), MiB | 2,149.77 | 2,182.73 (+1.5%) | 2,166.69 (-0.7%) | 2,131.83 (-1.6%) | 2,142.91 (+0.5%) | 2,147.98 (+0.2%) |
| Open (render), ms | 4,172.65 | 4,424.86 (+6.0%) | 4,222.69 (-4.6%) | 4,285.74 (+1.5%) | 4,464.05 (+4.2%) | 4,207.69 (-5.7%) |
| Select and render (render), ms | 4,918.34 | 5,216.75 (+6.1%) | 5,037.01 (-3.4%) | 5,262.48 (+4.5%) | 5,247.47 (-0.3%) | 5,093.63 (-2.9%) |
| Peak RSS (render), MiB | 2,442.33 | 2,555.06 (+4.6%) | 2,472.22 (-3.2%) | 2,457.48 (-0.6%) | 2,515.39 (+2.4%) | 2,546.78 (+1.2%) |
| Rejected export RSS, MiB | 2,838.23 | 2,438.02 (-14.1%) | — | — | — | — |
| Full size, MiB | — | — | 327.41 | 327.41 (+0.0%) | 327.41 (+0.0%) | 327.41 (+0.0%) |
| Full capture, ms | — | — | 13,464.40 | 14,562.82 (+8.2%) | 14,246.25 (-2.2%) | 14,314.21 (+0.5%) |
| Full capture RSS, MiB | — | — | 2,884.28 | 2,205.20 (-23.5%) | 2,826.42 (+28.2%) | 2,685.06 (-5.0%) |
| Full verification, ms | — | — | 14,962.96 | 19,134.28 (+27.9%) | 19,168.16 (+0.2%) | 18,140.92 (-5.4%) |
| Full / decision rebuild, ms | — | — | 9,021.72 | 8,740.77 (-3.1%) | 8,578.49 (-1.9%) | 7,860.18 (-8.4%) |
| Full / decision with verify, ms | — | — | 23,631.41 | 27,893.70 (+18.0%) | 27,848.54 (-0.2%) | 26,227.78 (-5.8%) |
| Full / decision RSS, MiB | — | — | 2,822.20 | 2,968.61 (+5.2%) | 2,938.44 (-1.0%) | 3,101.80 (+5.6%) |
| Full / full rebuild, ms | — | — | 25,471.52 | 25,781.98 (+1.2%) | 24,576.57 (-4.7%) | 24,391.75 (-0.8%) |
| Full / full with verify, ms | — | — | 40,475.04 | 44,721.06 (+10.5%) | 43,294.15 (-3.2%) | 43,012.39 (-0.7%) |
| Full / full RSS, MiB | — | — | 3,809.52 | 3,661.53 (-3.9%) | 3,790.88 (+3.5%) | 3,788.05 (-0.1%) |
| Decision only size, MiB | — | — | — | — | 205.42 | 205.42 (+0.0%) |
| Decision only capture, ms | — | — | — | — | 7,147.68 | 7,117.90 (-0.4%) |
| Decision only capture RSS, MiB | — | — | — | — | 2,511.97 | 2,526.28 (+0.6%) |
| Decision only verification, ms | — | — | — | — | 12,050.39 | 11,520.94 (-4.4%) |
| Decision only / decision rebuild, ms | — | — | — | — | 8,259.89 | 8,022.43 (-2.9%) |
| Decision only / decision with verify, ms | — | — | — | — | 20,451.95 | 19,683.81 (-3.8%) |
| Decision only / decision RSS, MiB | — | — | — | — | 2,722.23 | 2,845.45 (+4.5%) |
| Archive save, ms | — | — | — | — | — | 15,472.14 |
| Archive update, ms | — | — | — | — | — | 14,512.27 |
| Archive repeat, ms | — | — | — | — | — | 515.63 |
| Archive export, ms | — | — | — | — | — | 774.07 |
| Archive process RSS, MiB | — | — | — | — | — | 3,068.08 |
| Initial objects, MiB | — | — | — | — | — | 259.81 |
| New objects, MiB | — | — | — | — | — | 25.25 |
| Repeat objects, MiB | — | — | — | — | — | 0.000 |
| Edited export, MiB | — | — | — | — | — | 327.41 |
| Edited full rebuild, ms | — | — | — | — | — | 24,524.60 |

| Strict store | PR 06 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 10,854.55 | 10,762.10 (-0.9%) | 10,581.96 (-1.7%) | 10,717.46 (+1.3%) | 11,232.02 (+4.8%) | 10,817.05 (-3.7%) |
| Compute outputs, ms | 4,305.06 | 4,310.77 (+0.1%) | 4,330.90 (+0.5%) | 4,334.32 (+0.1%) | 4,302.03 (-0.7%) | 4,327.84 (+0.6%) |
| Commit outputs, ms | 3,649.80 | 3,748.18 (+2.7%) | 3,706.32 (-1.1%) | 3,885.78 (+4.8%) | 4,069.61 (+4.7%) | 3,688.30 (-9.4%) |
| First manifest, ms | 96.80 | 68.56 (-29.2%) | 140.07 (+104.3%) | 60.23 (-57.0%) | 69.41 (+15.2%) | 64.52 (-7.0%) |
| First patch, ms | 45.57 | 48.21 (+5.8%) | 46.37 (-3.8%) | 45.61 (-1.6%) | 47.47 (+4.1%) | 46.68 (-1.7%) |
| No change, ms | 0.075 | 0.061 (-18.1%) | 0.078 (+27.9%) | 0.063 (-19.3%) | 0.068 (+7.0%) | 0.072 (+6.1%) |
| First unrelated edit, ms | 7.98 | 12.86 (+61.2%) | 8.91 (-30.7%) | 9.18 (+3.0%) | 7.86 (-14.4%) | 10.01 (+27.5%) |
| Warm patch, ms | 6.85 | 8.40 (+22.6%) | 7.63 (-9.2%) | 7.76 (+1.7%) | 7.66 (-1.2%) | 7.36 (-4.0%) |
| 1% batch, ms | 388.78 | 386.49 (-0.6%) | 390.42 (+1.0%) | 412.00 (+5.5%) | 408.60 (-0.8%) | 417.54 (+2.2%) |
| Shared fee, ms | 5,943.50 | 5,853.97 (-1.5%) | 5,909.28 (+0.9%) | 6,293.65 (+6.5%) | 5,957.72 (-5.3%) | 5,973.35 (+0.3%) |
| Full reopen, ms | 5,624.22 | 5,561.26 (-1.1%) | 5,544.47 (-0.3%) | 5,819.13 (+5.0%) | 5,641.11 (-3.1%) | 5,591.24 (-0.9%) |
| Setup RSS, MiB | 2,810.20 | 2,671.61 (-4.9%) | 2,728.33 (+2.1%) | 2,811.11 (+3.0%) | 2,710.59 (-3.6%) | 2,720.86 (+0.4%) |
| First patch RSS, MiB | 141.75 | 141.69 (-0.0%) | 141.75 (+0.0%) | 141.77 (+0.0%) | 141.78 (+0.0%) | 141.81 (+0.0%) |
| Mixed edits RSS, MiB | 2,477.91 | 2,479.12 (+0.0%) | 2,267.02 (-8.6%) | 2,474.78 (+9.2%) | 2,498.81 (+1.0%) | 2,478.67 (-0.8%) |
| Disk allocation, MiB | 1,351.64 | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) |
| Small write, ms | 5.06 | 5.10 (+0.8%) | 5.22 (+2.3%) | 5.14 (-1.5%) | 5.13 (-0.2%) | 5.05 (-1.6%) |
| Deferred fee, ms | 1,679.20 | 1,368.31 (-18.5%) | 1,679.31 (+22.7%) | 1,497.11 (-10.8%) | 1,721.65 (+15.0%) | 1,709.95 (-0.7%) |
| Dirty order, ms | 28.68 | 29.10 (+1.5%) | 28.62 (-1.6%) | 30.54 (+6.7%) | 28.10 (-8.0%) | 27.35 (-2.7%) |
| History reopen, ms | 4,122.69 | 4,312.04 (+4.6%) | 4,231.75 (-1.9%) | 4,098.90 (-3.1%) | 4,457.22 (+8.7%) | 4,264.54 (-4.3%) |

| Explicit selection of 10 bills | PR 06 | A | B | C | D | E |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Open graph, ms | 54.38 | 51.85 (-4.7%) | 58.51 (+12.8%) | 54.69 (-6.5%) | 57.76 (+5.6%) | 56.07 (-2.9%) |
| Capture A, ms | 54.71 | 54.88 (+0.3%) | 58.70 (+7.0%) | 53.76 (-8.4%) | 56.68 (+5.4%) | 55.17 (-2.7%) |
| Capture B, ms | 18.98 | 18.01 (-5.1%) | 19.02 (+5.6%) | 19.08 (+0.3%) | 18.37 (-3.7%) | 19.01 (+3.5%) |
| Capture process RSS, MiB | 147.34 | 147.20 (-0.1%) | 147.20 (+0.0%) | 147.41 (+0.1%) | 147.23 (-0.1%) | 147.38 (+0.1%) |
| Verify, ms | 0.965 | 0.964 (-0.1%) | 1.00 (+4.0%) | 0.931 (-7.1%) | 0.941 (+1.1%) | 0.983 (+4.5%) |
| Replay, ms | 0.898 | 0.878 (-2.2%) | 0.933 (+6.2%) | 0.913 (-2.1%) | 0.888 (-2.8%) | 0.894 (+0.7%) |
| Rebuild, ms | 50.04 | 51.59 (+3.1%) | 52.02 (+0.8%) | 51.03 (-1.9%) | 49.11 (-3.8%) | 47.38 (-3.5%) |
| Diff, ms | 0.057 | 0.060 (+4.7%) | 0.058 (-3.6%) | 0.054 (-6.4%) | 0.056 (+3.8%) | 0.056 (-0.4%) |
| Check current, ms | 3.74 | 3.62 (-3.5%) | 4.13 (+14.2%) | 3.65 (-11.7%) | 3.66 (+0.5%) | 3.87 (+5.7%) |
| Verify RSS, MiB | 7.73 | 7.78 (+0.6%) | 7.77 (-0.1%) | 7.83 (+0.8%) | 7.81 (-0.3%) | 7.86 (+0.6%) |
| Replay RSS, MiB | 7.75 | 7.83 (+1.0%) | 7.78 (-0.6%) | 7.84 (+0.8%) | 7.84 (+0.0%) | 7.84 (+0.0%) |
| Rebuild RSS, MiB | 9.47 | 9.38 (-1.0%) | 9.53 (+1.6%) | 9.55 (+0.2%) | 9.44 (-1.2%) | 9.47 (+0.3%) |
| Open plus capture A, ms | 109.09 | 107.38 (-1.6%) | 117.21 (+9.1%) | 106.87 (-8.8%) | 114.90 (+7.5%) | 110.39 (-3.9%) |
| Archive A, ms | 47.99 | 46.20 (-3.7%) | 48.09 (+4.1%) | 47.05 (-2.2%) | 47.19 (+0.3%) | 48.09 (+1.9%) |
| Archive B, ms | 12.86 | 12.15 (-5.5%) | 12.84 (+5.7%) | 12.88 (+0.3%) | 13.01 (+1.0%) | 12.12 (-6.8%) |
| Repeat B, ms | 3.03 | 2.93 (-3.1%) | 3.04 (+3.6%) | 3.04 (-0.1%) | 3.00 (-1.2%) | 3.26 (+8.6%) |
| Export archived B, ms | 16.06 | 16.23 (+1.1%) | 15.45 (-4.8%) | 16.21 (+4.9%) | 16.15 (-0.3%) | 16.41 (+1.6%) |
| Archive process RSS, MiB | 147.50 | 147.70 (+0.1%) | 147.50 (-0.1%) | 147.61 (+0.1%) | 147.59 (-0.0%) | 147.66 (+0.0%) |
