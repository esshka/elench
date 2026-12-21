# PR 06 — Selection and rendering

See the [reproduction steps](README.md#pr-06-selection-and-rendering),
[measurement series](../results/selection-rendering.json) and
[offline commands](../../crates/cli/README.md#repeat-the-selection).

## Builds and scope

Each column includes the previous changes. Tracing is optional.

| Stage | Worker | Revision | Change |
| --- | --- | --- | --- |
| PR 05.5 | base | `4da5c23` | Strict local store and portable selection by key |
| A | solver | `eea1903` | Record the MaxSAT choice, possible ties, exclusions, pruning and budget events |
| B | render | `4db4bc8` | Freeze the request, graph, ranking, renderer, byte spans and output |
| C | rebuild | `fe3941b` | Verify a separate selection package and repeat the decision or full selection |

The default solver still uses the first model. The trace tests for
another optimum only after the first choice. A tie means a different
set of positive-weight nodes at the same maximum score. A difference
only in unused zero-weight nodes does not count. The token limit uses
the existing greedy pass after optimization. It can remove and restore
nodes. The final set need not maximize weight under the limit.

Verification checks feasibility and the recorded transitions. A decision
rebuild repeats optimization on frozen candidates. A full selection
also recreates the inputs. For a local package this includes a check
of selected derivations with trusted evaluators. For a model package
it repeats BM25 and ranking with recorded routing. Other retrievers
can repeat the decision only. These results do not cover live model
calls, model answers, or execution of arbitrary tools.

## Correctness

- Each revision ran 30 trials each of B1 code, B1 closure, B2 and B3.
  All 480 trials met the strict expectations. Each revision blocked
  all 60 changed definitions before synchronization. There were no
  incorrect values or read sets.
- For 100 small solver instances, exhaustive enumeration checked
  feasibility, score and the existence of ties. There were 24 ties.
  An independent implementation of the budget policy checked 400
  outcomes at the original cost, one less, half and zero.
- E05 used ten hand-labeled graph patterns with ten input variations
  each. Expected IDs, section order, UTF-8 bytes and text offsets
  agreed with the normal path and the trace. Two captures had the
  same ID. Replay and both rebuild scopes returned the expected bytes.
  Debug and release produced the same 100 IDs on this machine.
- Separate tests varied query, compact state, logical time and rule
  bound. Two requests on the same generation kept distinct locks.
  A rollback between solve and render preserved the pinned graph.
  A stale engine rejected a new capture. A different tied choice and
  a different renderer version both failed the comparison.
- The original portable workload captured ten bills with 43 evidence
  nodes. All 60 producers returned the same pair of IDs within each
  graph size. The two versions shared 78 of 86 objects. The edit added
  eight objects and 5,011 bytes. A repeated save added zero objects.
  All 360 damage checks passed. These checks apply to the PR 05 pack.
  A separate CLI test rejected a changed PR 06 pack.

## Method

The release workers ran in sequence on one Apple M1 Max machine
with 32 GiB of memory, macOS arm64 and Rust 1.94.0. The OS file cache
was enabled. Five trials per size and arm used rotating start positions.
The order is only partly balanced. The tables show medians. Percentages
compare adjacent available stages within each row. A dash means that
a mode was unavailable. The data file includes individual samples.
Small differences and overlapping ranges do not establish a cause.

- The 60 strict atomic setups each supplied a mixed run and a separate
  history run. The small write row pools 20 writes per trial. The
  explicit portable workload used copies of one strict setup per size.
  Verification, replay and rebuild ran after deletion of the working
  source copy. The PR 05 replay and rebuild times include verification.
  Each open plus capture value is a sum within one trial.
- The new workload selected all current nodes. The two private guards
  have no public span. Each worker opened the same strict fixture in
  a fresh process. Open includes registration. Selection includes
  the JSON bytes and excludes the final digest. Peak RSS covers the
  process. Each selection process had a 120 s limit.
- `off` calls the normal solver and serializes the public response.
  `solver` adds a decision trace. `render` includes that trace, the
  complete graph snapshot and the ordered byte spans. Compare modes
  within C to measure the cost of tracing. The C render measurement
  excludes package creation, verification and rebuild.
- The additional C worker drops the engine before it repeats both
  choices from one in-memory snapshot. It alternates their order.
  Both paths restore the graph and compare the trace and bytes.
  Neither path executes local callbacks. Peak RSS includes the
  initial capture and both repeats.
- The separate 10K transfer writes the full local package. After the
  source copy is deleted, two new processes open it independently.
  The export time excludes opening the source. Each rebuild time
  excludes the preceding verification. Rows for the same process
  share its peak RSS. Only the full transfer rebuild runs callbacks.

## Findings

All 135 fresh selection processes finished within the limit. At each
size, the baseline, normal path and both trace modes returned the same
number of public nodes, byte length and BLAKE3 digest.

| Nodes | C vs baseline, off | C solver vs C off | C render vs C off | C render vs C off, peak RSS |
| --- | ---: | ---: | ---: | ---: |
| 10K | −13.4% | +9.1% | +17.5% | +6.6% |
| 100K | −20.9% | +10.4% | +15.4% | +25.1% |
| 1M | −26.4% | +9.0% | +15.4% | +24.8% |

The first three comparisons measure selection and JSON after open.
C can read a node manifest directly by the ID in the decision. Earlier
rendering looked up each key again. C also shares the rendering code
with the rebuild. This comparison measures all changes in each build.
It does not isolate the effect of that lookup. At 1M the median of
open plus normal selection went from 9.47 s to 7.99 s. Full tracing
in C added about 495 MiB of peak RSS compared with C off.

No original store or explicit portable timing increased by both 10%
and 2 ms from the baseline to C. Some adjacent stages crossed that
threshold. At 100K, B took 28.59 ms for capture A after 25.84 ms in A.
C took 26.79 ms. At 1M the first manifest ranged from 27 to 103 ms in
the baseline and from 49 to 156 ms in A. The median rose to 100.33 ms
in A and fell to 50.03 ms in C. These operations do not run the solver.
The ranges also overlap for the 100K output commit, the 1M deferred
fee and the 1M portable open. Retest with more repetitions before
attributing those differences to any implementation change.

All five 10K exports produced an identical lock ID. The two files
totaled 21,000,444 bytes for 2,243,730 bytes of JSON. Rebuild time
alone understates transfer cost. Verification took about 0.27 s in
each new process. Use a verified handle for repeated operations.

After the engine closed, all 15 in-memory fixtures reproduced the
selection and exact bytes in both scopes. These checks include 1M
public nodes. They do not show that a full package fits on disk.
The 100K and 1M all-current export probes both returned
`portable lock limit exceeded`. Neither created a partial destination.
The local proof needs at least one object per selected node, above
the limit of 65,536. At 1M the render also exceeds the 32 MiB limit
for one local object. The outer package has a 256 MiB total limit.
The failed processes still used 431 and 3,067 MiB of peak RSS.
Consider a size check before the solve for large known selections.
Use an explicit PR 05 selection for smaller transfers when solver
evidence is unnecessary.

## Timing and memory

### 10K application nodes

All 45 runs returned 10,000 public nodes and 2,243,730 bytes.

| All current nodes | PR 05.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Open, ms (off) | 38.01 | 38.97 (+2.5%) | 36.82 (-5.5%) | 37.40 (+1.6%) |
| Select and render, ms (off) | 32.00 | 33.04 (+3.2%) | 32.33 (-2.1%) | 27.72 (-14.3%) |
| Peak RSS, MiB (off) | 33.59 | 35.09 (+4.5%) | 33.84 (-3.6%) | 36.05 (+6.5%) |
| Open, ms (solver) | — | 36.75 | 36.55 (-0.6%) | 37.62 (+2.9%) |
| Select and render, ms (solver) | — | 34.58 | 33.68 (-2.6%) | 30.25 (-10.2%) |
| Peak RSS, MiB (solver) | — | 36.86 | 36.19 (-1.8%) | 37.97 (+4.9%) |
| Open, ms (render) | — | — | 36.24 | 35.72 (-1.4%) |
| Select and render, ms (render) | — | — | 35.62 | 32.57 (-8.5%) |
| Peak RSS, MiB (render) | — | — | 38.28 | 38.44 (+0.4%) |

| Strict store | PR 05.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Initial build, ms | 121.80 | 120.01 (-1.5%) | 123.47 (+2.9%) | 123.36 (-0.1%) |
| Compute outputs, ms | 34.42 | 33.89 (-1.5%) | 35.48 (+4.7%) | 35.46 (-0.1%) |
| Commit outputs, ms | 52.05 | 49.63 (-4.7%) | 51.58 (+3.9%) | 51.68 (+0.2%) |
| First manifest, ms | 11.61 | 12.35 (+6.3%) | 14.05 (+13.8%) | 12.44 (-11.5%) |
| First patch, ms | 16.28 | 14.76 (-9.3%) | 15.28 (+3.5%) | 15.71 (+2.8%) |
| No change, ms | 0.025 | 0.015 (-39.7%) | 0.013 (-13.4%) | 0.016 (+21.7%) |
| First unrelated edit, ms | 4.87 | 4.99 (+2.4%) | 4.82 (-3.4%) | 4.80 (-0.4%) |
| Warm patch, ms | 5.00 | 5.11 (+2.1%) | 5.01 (-1.9%) | 5.21 (+4.0%) |
| 1% batch, ms | 7.11 | 7.00 (-1.4%) | 7.07 (+1.0%) | 6.38 (-9.8%) |
| Shared fee, ms | 39.13 | 38.59 (-1.4%) | 38.64 (+0.1%) | 40.07 (+3.7%) |
| Full reopen, ms | 46.77 | 45.21 (-3.3%) | 44.89 (-0.7%) | 45.68 (+1.8%) |
| Setup RSS, MiB | 37.86 | 37.28 (-1.5%) | 37.91 (+1.7%) | 38.11 (+0.5%) |
| First patch RSS, MiB | 10.88 | 10.83 (-0.5%) | 10.91 (+0.7%) | 10.94 (+0.3%) |
| Mixed edits RSS, MiB | 37.89 | 37.61 (-0.7%) | 37.72 (+0.3%) | 37.72 (+0.0%) |
| Disk allocation, MiB | 16.54 | 16.54 (+0.0%) | 16.54 (+0.0%) | 16.54 (+0.0%) |
| Small write, ms | 4.91 | 4.94 (+0.6%) | 4.93 (-0.2%) | 4.96 (+0.5%) |
| Deferred fee, ms | 14.47 | 14.32 (-1.0%) | 15.02 (+4.9%) | 14.98 (-0.3%) |
| Dirty order, ms | 0.115 | 0.133 (+15.9%) | 0.113 (-14.6%) | 0.089 (-21.7%) |
| History reopen, ms | 39.63 | 40.10 (+1.2%) | 39.73 (-0.9%) | 40.40 (+1.7%) |

| Explicit selection of 10 bills | PR 05.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Open graph, ms | 11.29 | 11.22 (-0.7%) | 11.52 (+2.7%) | 11.29 (-2.0%) |
| Capture A, ms | 20.03 | 20.94 (+4.5%) | 18.88 (-9.9%) | 19.88 (+5.3%) |
| Capture B, ms | 19.01 | 17.05 (-10.3%) | 17.08 (+0.2%) | 19.03 (+11.5%) |
| Capture process RSS, MiB | 15.02 | 15.12 (+0.7%) | 15.23 (+0.7%) | 15.20 (-0.2%) |
| Verify, ms | 0.966 | 0.982 (+1.6%) | 0.986 (+0.5%) | 0.947 (-4.0%) |
| Replay, ms | 0.884 | 0.981 (+10.9%) | 0.894 (-8.8%) | 0.872 (-2.4%) |
| Rebuild, ms | 48.29 | 51.50 (+6.6%) | 49.03 (-4.8%) | 47.75 (-2.6%) |
| Diff, ms | 0.058 | 0.055 (-4.9%) | 0.055 (-0.4%) | 0.061 (+10.6%) |
| Check current, ms | 3.27 | 3.35 (+2.4%) | 3.27 (-2.4%) | 3.16 (-3.3%) |
| Verify RSS, MiB | 7.86 | 7.80 (-0.8%) | 7.75 (-0.6%) | 7.78 (+0.4%) |
| Replay RSS, MiB | 7.89 | 7.86 (-0.4%) | 7.77 (-1.1%) | 7.77 (+0.0%) |
| Rebuild RSS, MiB | 9.50 | 9.48 (-0.2%) | 9.47 (-0.1%) | 9.45 (-0.2%) |
| Open plus capture A, ms | 31.06 | 32.53 (+4.7%) | 29.82 (-8.3%) | 31.96 (+7.2%) |
| Archive A, ms | 15.08 | 15.07 (-0.1%) | 15.92 (+5.7%) | 16.04 (+0.7%) |
| Archive B, ms | 13.00 | 12.08 (-7.1%) | 13.06 (+8.1%) | 13.02 (-0.3%) |
| Repeat B, ms | 3.13 | 2.85 (-9.2%) | 2.84 (-0.1%) | 2.89 (+1.6%) |
| Export archived B, ms | 15.97 | 16.20 (+1.4%) | 15.99 (-1.3%) | 15.52 (-2.9%) |
| Archive process RSS, MiB | 15.34 | 15.45 (+0.7%) | 15.53 (+0.5%) | 15.52 (-0.1%) |

### 100K application nodes

All 45 runs returned 100,000 public nodes and 22,439,730 bytes.

| All current nodes | PR 05.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Open, ms (off) | 298.10 | 285.74 (-4.1%) | 308.04 (+7.8%) | 306.01 (-0.7%) |
| Select and render, ms (off) | 409.36 | 413.25 (+1.0%) | 427.95 (+3.6%) | 323.95 (-24.3%) |
| Peak RSS, MiB (off) | 220.25 | 224.97 (+2.1%) | 222.33 (-1.2%) | 226.44 (+1.8%) |
| Open, ms (solver) | — | 304.46 | 311.35 (+2.3%) | 310.14 (-0.4%) |
| Select and render, ms (solver) | — | 453.47 | 454.46 (+0.2%) | 357.74 (-21.3%) |
| Peak RSS, MiB (solver) | — | 243.36 | 240.41 (-1.2%) | 244.67 (+1.8%) |
| Open, ms (render) | — | — | 307.08 | 307.89 (+0.3%) |
| Select and render, ms (render) | — | — | 447.76 | 373.83 (-16.5%) |
| Peak RSS, MiB (render) | — | — | 284.66 | 283.22 (-0.5%) |

| Strict store | PR 05.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Initial build, ms | 1,033.21 | 1,022.25 (-1.1%) | 1,014.35 (-0.8%) | 1,071.56 (+5.6%) |
| Compute outputs, ms | 367.21 | 375.26 (+2.2%) | 372.56 (-0.7%) | 382.49 (+2.7%) |
| Commit outputs, ms | 428.32 | 422.95 (-1.3%) | 413.00 (-2.4%) | 456.75 (+10.6%) |
| First manifest, ms | 60.97 | 56.44 (-7.4%) | 59.81 (+6.0%) | 54.58 (-8.7%) |
| First patch, ms | 20.41 | 19.32 (-5.3%) | 18.68 (-3.3%) | 18.97 (+1.6%) |
| No change, ms | 0.030 | 0.025 (-15.0%) | 0.023 (-9.8%) | 0.030 (+30.9%) |
| First unrelated edit, ms | 7.27 | 6.03 (-17.1%) | 6.05 (+0.3%) | 6.14 (+1.5%) |
| Warm patch, ms | 6.17 | 5.92 (-4.1%) | 5.94 (+0.3%) | 6.02 (+1.3%) |
| 1% batch, ms | 26.86 | 26.27 (-2.2%) | 26.12 (-0.6%) | 26.18 (+0.2%) |
| Shared fee, ms | 476.31 | 458.64 (-3.7%) | 477.03 (+4.0%) | 476.48 (-0.1%) |
| Full reopen, ms | 404.52 | 409.97 (+1.3%) | 409.99 (+0.0%) | 411.24 (+0.3%) |
| Setup RSS, MiB | 294.28 | 295.02 (+0.3%) | 292.12 (-1.0%) | 295.34 (+1.1%) |
| First patch RSS, MiB | 25.58 | 25.52 (-0.2%) | 25.61 (+0.4%) | 25.61 (+0.0%) |
| Mixed edits RSS, MiB | 285.92 | 285.34 (-0.2%) | 287.88 (+0.9%) | 285.23 (-0.9%) |
| Disk allocation, MiB | 141.46 | 141.46 (+0.0%) | 141.46 (+0.0%) | 141.46 (+0.0%) |
| Small write, ms | 4.91 | 5.00 (+1.9%) | 4.98 (-0.5%) | 4.92 (-1.3%) |
| Deferred fee, ms | 115.44 | 112.44 (-2.6%) | 113.14 (+0.6%) | 113.18 (+0.0%) |
| Dirty order, ms | 1.83 | 1.71 (-6.6%) | 1.78 (+4.0%) | 1.67 (-6.3%) |
| History reopen, ms | 297.27 | 294.68 (-0.9%) | 302.27 (+2.6%) | 306.21 (+1.3%) |

| Explicit selection of 10 bills | PR 05.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Open graph, ms | 34.18 | 32.15 (-5.9%) | 30.95 (-3.7%) | 29.89 (-3.4%) |
| Capture A, ms | 24.65 | 25.84 (+4.9%) | 28.59 (+10.6%) | 26.79 (-6.3%) |
| Capture B, ms | 18.96 | 19.02 (+0.3%) | 19.01 (-0.0%) | 19.02 (+0.0%) |
| Capture process RSS, MiB | 30.59 | 30.72 (+0.4%) | 30.70 (-0.1%) | 30.81 (+0.4%) |
| Verify, ms | 0.969 | 0.994 (+2.6%) | 0.943 (-5.1%) | 1.00 (+6.1%) |
| Replay, ms | 0.893 | 0.923 (+3.4%) | 0.954 (+3.3%) | 0.903 (-5.3%) |
| Rebuild, ms | 54.31 | 55.37 (+2.0%) | 57.71 (+4.2%) | 56.58 (-2.0%) |
| Diff, ms | 0.060 | 0.057 (-4.0%) | 0.058 (+0.3%) | 0.054 (-6.6%) |
| Check current, ms | 3.48 | 3.40 (-2.4%) | 3.40 (+0.1%) | 3.45 (+1.6%) |
| Verify RSS, MiB | 7.84 | 7.78 (-0.8%) | 7.77 (-0.1%) | 7.83 (+0.8%) |
| Replay RSS, MiB | 7.89 | 7.83 (-0.8%) | 7.81 (-0.3%) | 7.80 (-0.1%) |
| Rebuild RSS, MiB | 9.45 | 9.45 (+0.0%) | 9.55 (+1.1%) | 9.52 (-0.3%) |
| Open plus capture A, ms | 60.97 | 57.82 (-5.2%) | 57.80 (-0.0%) | 57.69 (-0.2%) |
| Archive A, ms | 19.17 | 19.04 (-0.7%) | 19.06 (+0.1%) | 19.08 (+0.1%) |
| Archive B, ms | 13.04 | 13.03 (-0.1%) | 13.07 (+0.3%) | 13.01 (-0.4%) |
| Repeat B, ms | 2.75 | 3.09 (+12.4%) | 2.71 (-12.1%) | 2.94 (+8.2%) |
| Export archived B, ms | 16.17 | 16.28 (+0.7%) | 15.59 (-4.3%) | 16.16 (+3.7%) |
| Archive process RSS, MiB | 30.91 | 31.05 (+0.5%) | 31.03 (-0.1%) | 30.89 (-0.5%) |

### 1M application nodes

All 45 runs returned 1,000,000 public nodes and 224,399,730 bytes.

| All current nodes | PR 05.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Open, ms (off) | 3,833.43 | 3,828.14 (-0.1%) | 3,895.75 (+1.8%) | 3,813.40 (-2.1%) |
| Select and render, ms (off) | 5,669.39 | 5,830.59 (+2.8%) | 5,731.03 (-1.7%) | 4,175.34 (-27.1%) |
| Peak RSS, MiB (off) | 1,939.19 | 1,976.97 (+1.9%) | 1,952.11 (-1.3%) | 1,996.75 (+2.3%) |
| Open, ms (solver) | — | 3,852.70 | 3,820.80 (-0.8%) | 3,842.21 (+0.6%) |
| Select and render, ms (solver) | — | 5,991.90 | 6,062.88 (+1.2%) | 4,549.56 (-25.0%) |
| Peak RSS, MiB (solver) | — | 2,165.58 | 2,138.81 (-1.2%) | 2,186.30 (+2.2%) |
| Open, ms (render) | — | — | 3,873.32 | 3,867.56 (-0.1%) |
| Select and render, ms (render) | — | — | 6,347.09 | 4,817.40 (-24.1%) |
| Peak RSS, MiB (render) | — | — | 2,516.44 | 2,491.86 (-1.0%) |

| Strict store | PR 05.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Initial build, ms | 10,892.06 | 10,929.60 (+0.3%) | 11,250.46 (+2.9%) | 10,685.15 (-5.0%) |
| Compute outputs, ms | 4,329.05 | 4,451.00 (+2.8%) | 4,601.78 (+3.4%) | 4,187.38 (-9.0%) |
| Commit outputs, ms | 3,794.05 | 3,803.06 (+0.2%) | 3,804.02 (+0.0%) | 3,758.84 (-1.2%) |
| First manifest, ms | 61.73 | 100.33 (+62.5%) | 61.32 (-38.9%) | 50.03 (-18.4%) |
| First patch, ms | 49.05 | 46.82 (-4.5%) | 47.04 (+0.5%) | 48.09 (+2.2%) |
| No change, ms | 0.077 | 0.080 (+3.1%) | 0.070 (-11.5%) | 0.074 (+5.1%) |
| First unrelated edit, ms | 8.15 | 8.23 (+1.0%) | 7.83 (-4.8%) | 8.02 (+2.3%) |
| Warm patch, ms | 8.04 | 7.32 (-9.0%) | 6.75 (-7.8%) | 6.88 (+2.0%) |
| 1% batch, ms | 405.51 | 386.45 (-4.7%) | 391.29 (+1.3%) | 375.98 (-3.9%) |
| Shared fee, ms | 5,902.82 | 6,022.01 (+2.0%) | 6,147.30 (+2.1%) | 5,769.34 (-6.1%) |
| Full reopen, ms | 5,511.27 | 5,842.47 (+6.0%) | 5,431.60 (-7.0%) | 5,546.99 (+2.1%) |
| Setup RSS, MiB | 2,804.31 | 2,999.84 (+7.0%) | 2,975.34 (-0.8%) | 3,000.36 (+0.8%) |
| First patch RSS, MiB | 141.80 | 141.84 (+0.0%) | 141.78 (-0.0%) | 141.77 (-0.0%) |
| Mixed edits RSS, MiB | 2,555.12 | 2,558.77 (+0.1%) | 2,571.27 (+0.5%) | 2,557.98 (-0.5%) |
| Disk allocation, MiB | 1,351.64 | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) |
| Small write, ms | 5.05 | 5.47 (+8.4%) | 5.08 (-7.3%) | 5.11 (+0.6%) |
| Deferred fee, ms | 1,648.68 | 1,471.40 (-10.8%) | 1,637.21 (+11.3%) | 1,311.37 (-19.9%) |
| Dirty order, ms | 28.06 | 28.85 (+2.8%) | 27.63 (-4.2%) | 29.20 (+5.7%) |
| History reopen, ms | 4,415.30 | 4,500.23 (+1.9%) | 4,149.77 (-7.8%) | 4,351.02 (+4.8%) |

| Explicit selection of 10 bills | PR 05.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Open graph, ms | 57.53 | 58.47 (+1.6%) | 50.94 (-12.9%) | 59.51 (+16.8%) |
| Capture A, ms | 58.23 | 52.74 (-9.4%) | 54.44 (+3.2%) | 54.82 (+0.7%) |
| Capture B, ms | 19.08 | 18.91 (-0.9%) | 19.00 (+0.5%) | 18.94 (-0.3%) |
| Capture process RSS, MiB | 147.34 | 147.25 (-0.1%) | 147.36 (+0.1%) | 147.31 (-0.0%) |
| Verify, ms | 0.984 | 0.972 (-1.1%) | 0.967 (-0.6%) | 0.994 (+2.8%) |
| Replay, ms | 0.899 | 0.927 (+3.1%) | 0.898 (-3.1%) | 0.891 (-0.8%) |
| Rebuild, ms | 52.12 | 49.89 (-4.3%) | 47.00 (-5.8%) | 50.51 (+7.5%) |
| Diff, ms | 0.057 | 0.057 (-0.3%) | 0.055 (-4.1%) | 0.059 (+8.2%) |
| Check current, ms | 3.56 | 3.53 (-0.7%) | 3.56 (+0.8%) | 3.75 (+5.5%) |
| Verify RSS, MiB | 7.84 | 7.80 (-0.5%) | 7.75 (-0.6%) | 7.77 (+0.3%) |
| Replay RSS, MiB | 7.89 | 7.83 (-0.8%) | 7.78 (-0.6%) | 7.78 (+0.0%) |
| Rebuild RSS, MiB | 9.45 | 9.48 (+0.3%) | 9.50 (+0.2%) | 9.50 (+0.0%) |
| Open plus capture A, ms | 110.34 | 110.55 (+0.2%) | 109.95 (-0.5%) | 115.41 (+5.0%) |
| Archive A, ms | 48.00 | 49.07 (+2.2%) | 48.03 (-2.1%) | 49.06 (+2.2%) |
| Archive B, ms | 12.98 | 12.97 (-0.1%) | 12.87 (-0.8%) | 13.01 (+1.1%) |
| Repeat B, ms | 2.90 | 3.15 (+8.5%) | 3.18 (+0.9%) | 2.94 (-7.6%) |
| Export archived B, ms | 15.32 | 15.26 (-0.4%) | 16.08 (+5.4%) | 15.35 (-4.6%) |
| Archive process RSS, MiB | 147.59 | 147.52 (-0.0%) | 147.64 (+0.1%) | 147.45 (-0.1%) |

### Repeat from a snapshot in memory, C only

| Nodes | Frozen weights, ms | Recreate candidates, ms | Process peak RSS, MiB |
| --- | ---: | ---: | ---: |
| 10,000 | 43.7 | 46.2 | 47.1 |
| 100,000 | 537.6 | 560.7 | 374.4 |
| 1,000,000 | 7,404.8 | 7,669.9 | 3,545.8 |

### Offline all-current transfer at 10K

| Operation | Median, ms | Range, ms | Process peak RSS, MiB |
| --- | ---: | ---: | ---: |
| export / save | 527.0 | 525.4–564.2 | 208.0 |
| decision / verify | 267.3 | 251.2–279.5 | 180.5 |
| decision / rebuild | 46.1 | 43.9–47.9 | 180.5 |
| full / verify | 269.0 | 255.3–274.8 | 180.5 |
| full / rebuild | 189.9 | 181.2–200.9 | 180.5 |
