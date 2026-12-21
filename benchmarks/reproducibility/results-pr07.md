# PR 07 — Offline model and tool replay

See the [Rust guide](../../crates/runtime/OFFLINE.md),
[reproduction steps](README.md#pr-07-offline-model-and-tool-replay)
and [measurement series](../results/offline-replay.json).

## Stages

Each column includes the preceding changes.

| Stage | Worker | Revision | Change |
| --- | --- | --- | --- |
| PR 06.5 | base | `15b9c49` | Selection locks and local rebuilds |
| A | observe | `faf2b61` | Record resolved oracle, embedding, runner and tool calls. Capture HTTP attempts where available. |
| B | task | `04d0815` | Save the prepared lock and a separate task receipt. Replay recompute plans, proposed values and early cutoffs. |
| C | rules | `48ea2b8` | Record served, omitted and trial contexts. Replay branch trajectories, evaluations and gate verdicts. |

## E06. Model and tool observations

The cold and warm tests used four System 1 methods, three System 2
methods, embeddings and a custom runner. The cache runs included
repeated items in one batch. The caller recorded resolved values
outside each cache. The warm clients were set to fail on a new call.
Both passes had the same observation ID. After removal of the source
store, both packages reproduced all nine results twice.

A barrier forced two misses for the same runner key. The workers
proposed different answers. Both recorded the one answer that the
cache returned. A separate local HTTP test recorded an unsuccessful
request and a retry. It ran apart from the isolated replay tests.

The fake charge ran once. Thirty replays returned the saved result
and a recorded failure without another action. A task test compared
a normal task with the recorded model result. A custom runner used
the same context lock, recorded a different execution and declared
its own tool call. Another task recorded a provider failure. Each
of the three tasks replayed 30 times after the source was removed.
The custom action ran once. A repeated destination failed before the
runner. Changed arguments, versions, order, missing calls, unused calls,
wrong IDs, a damaged pack and a missing lock object all failed checks.

The experiment uses deterministic fixtures. The recording can prove
which bytes went into the measured boundary. It cannot establish
the history inside a private tool, the truth of the response, or the
output that a live service would produce now.

## E07. DUNE and missing inputs

The two builds emitted the same 612 rows and receipt IDs. Each arm
used all 168 generated scenarios, with 204 updates, including the
second change in 36 multi-update scenarios. The 108 affected cases
contain 72 single updates and those 36 multi-updates. The other cases
are 36 controls and 24 cosmetic changes. The missing-edge arm removes
references to the changed input in the affected cases only.

| Manifest | Direct edge recall | Direct edge precision | Exact repeats | Correct after each step | Correct final conclusion in affected cases | Stale outputs across steps |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Full | 696/696 | 696/696 | 204/204 | 204/204 | 108/108 | 0 |
| Prior agent | 663/696 | 663/734 | 204/204 | 204/204 | 108/108 | 0 |
| Missing input | 588/696 | 588/588 | 204/204 | 60/204 | 0/108 | 288 |

The oracle compared the last conclusion with the independent fixture
text after each update. The last column includes intermediate outputs
as well. No current node remained dirty or referenced a superseded
input in the declared graph. Historical dirty nodes were excluded.
The agent arm uses the previous run's edge labels only. Its synthetic
writer receives the labeled result for an output only when its
declared inputs cause a rebuild. The experiment isolates dependency
coverage. It does not measure language model answer quality. The old
live score of 52/108 on missing edges used a different answer reader.

An additional test made the semantic judge incorrectly equate a
proposed total of 6 with a previous total of 4. The replay retained
4, reproduced the new direct input and kept the proposal in the
record. This is faithful replay of an incorrect decision.

## E08. Rule history

Six deterministic fixtures covered an accepted edit, a rejected edit,
a shorter playbook at equal score, prior UCB statistics and two
routing probabilities for one rule text. All six reproduced the
production plan, scores and resulting graph. The rejected candidate
remained visible only in its trial. A leave-out probe can still update
statistics. A changed evaluator version changed the receipt ID and
failed comparison against the earlier receipt. Debug and release
produced the same six IDs.

Each trial lock was also exported through the PR 06 model API and
checked against its recorded ID. A separate custom runner delayed one
sampled branch. The four tool logs retained the original branch order.
Three replays made no new calls. The read-only planner did not commit
an edit to the source. The test ran the ordinary committing path
separately to check the plan against production behavior.

## Measurement method

One Apple M1 Max machine with 32 GiB of memory ran release builds
with the OS file cache enabled. No timed workers ran in parallel.
Each size used five rounds with rotating start positions. The tables
show medians. Percentages compare adjacent available columns. Individual
samples and worker digests are in the measurement series.

- The four builds ran 30 strict cases each for B1 code, B1 closure, B2
  and B3. All 480 trials met expectations. The two B1 cases blocked
  changed definitions before synchronization.
- The original local graph workloads do not invoke external models.
  They measure the cost of integrating optional receipt support while
  the recording path is off. The PR 06.5 protocol applies, including
  two private guards, 20 history writes per trial, removal of working
  source files before offline checks and the 120 s selection limit.
- The separate model workload uses a local mock. Each batch has 250
  ordered entries from 100 different rule texts. Each run also records
  one declared tool action. The three receipt builds must return the
  same ordered score digest and package ID at a given size. The
  baseline has no adapter. Direct mock time excludes the tool.
  Recording includes the tool and sealing the sequence. Open checks
  the package. Replay checks the tape, consumes all entries and compares
  the results. Batch item counts are independent of the graph sizes.
  These timings do not estimate a live provider's latency.

## Findings

The 60 strict graph trials each included a mixed and a history run.
The 60 ten-bill transfers preserved the original IDs within each
graph size. All 360 PR 05 damage checks passed. The 180 normal and
traced all-current selections agreed on the JSON digest and length.
There were 60 full packages, 60 decision packages and 60 archive
updates. All 120 decision and 120 full rebuilds matched the expected
bytes after the source copy and archive were removed. The separate
100 E05 release IDs also matched the PR 06.5 release run.

On the final build, one million routing items in 4,000 batches plus
one declared action used 17,676,176 bytes. In the same process, the
direct mock took 42.65 ms, capture took 128.41 ms and offline replay
took 65.73 ms after opening. Recording cost about three times the
direct mock time in this CPU-only test. Replay verifies the sequence
again before consumption. The results do not measure one million
network requests.

At 1M nodes the normal JSON selection took 4.49 s on C after open,
compared with 4.61 s in the baseline. Full export took 14.20 s
compared with 14.36 s. Full rebuild including verification took
44.96 s compared with 45.77 s. These operations do not record
model observations. Do not attribute small timing changes to a
specific implementation difference.

### Follow-up on store timings

Three store timings increased by both 10% and 2 ms. We repeated
them in ten pairs on copies of the same original fixtures. The
first worker alternated between the baseline and C. These additional
runs do not replace the primary samples.

| Measure | Original baseline → C, ms | Follow-up baseline → C, ms | Median paired difference, ms | C slower |
| --- | ---: | ---: | ---: | ---: |
| First manifest at 1M | 52.62 → 77.54 | 216.33 → 201.62 | −4.57 | 4/10 |
| Explicit archive export at 100K | 15.14 → 17.40 | 16.10 → 16.32 | +0.70 | 7/10 |
| Open before ten-bill capture at 1M | 60.23 → 73.67 | 56.15 → 51.02 | −6.07 | 3/10 |

None of the repeated pairs of medians crossed both thresholds.
The follow-up used APFS clones for the first manifest instead of
a file copy from a fresh setup. Its absolute times changed markedly.
This test cannot exclude a small regression.

### Memory at 1M

We repeated the two largest peak RSS increases in four alternating
pairs. Both builds used one unchanged source for full rendering and
one standalone baseline package for full rebuild. The tests checked
the lock ID and the output digest on every run.

| Peak RSS, MiB | Primary baseline → C | Follow-up baseline → C | Change in follow-up medians | C higher |
| --- | ---: | ---: | ---: | ---: |
| Selection with full trace | 2,014.73 → 2,536.19 | 1,999.58 → 2,513.97 | +25.7% | 2/4 |
| Verification and full rebuild | 3,126.09 → 3,484.56 | 3,206.76 → 3,388.09 | +5.7% | 4/4 |

The increase in median memory for full tracing remains unresolved.
The paired differences vary widely. The median of the four individual
differences was +142 MiB for rendering and +323 MiB for full rebuild.
These figures include the whole process. They cannot identify which
allocations caused the difference. The original first patch stayed
near 142 MiB. No external recorder was active in these local tests.

### Process isolation

On macOS we denied network access to the compiled test processes
with a temporary process policy. All seven E06–E08 tests passed.
The isolated DUNE run reproduced the same 612 rows byte for byte.
The example captured a task in one process, dropped the temporary
database and replayed it in another process. Both ran with the
network denied. The recorded answer included the expected fee.
This check covers the tested executables only. The ordinary Rust
and Python suites use their own local test servers.

## Measurements

### Batched observations

| Items and operation | A | B | C |
| --- | ---: | ---: | ---: |
| 10,000 / Direct mock, ms | 0.472 | 0.516 (+9.3%) | 0.548 (+6.2%) |
| 10,000 / Mock and recording, ms | 1.50 | 1.51 (+0.4%) | 1.59 (+5.5%) |
| 10,000 / Save, ms | 15.77 | 16.44 (+4.2%) | 16.00 (-2.7%) |
| 10,000 / Open and verify, ms | 0.975 | 0.976 (+0.1%) | 1.04 (+6.3%) |
| 10,000 / Replay and compare, ms | 0.757 | 0.761 (+0.5%) | 0.816 (+7.2%) |
| 10,000 / Transfer, MiB | 0.169 | 0.169 (+0.0%) | 0.169 (+0.0%) |
| 100,000 / Direct mock, ms | 4.40 | 4.35 (-1.2%) | 4.21 (-3.1%) |
| 100,000 / Mock and recording, ms | 12.76 | 12.83 (+0.5%) | 12.55 (-2.2%) |
| 100,000 / Save, ms | 22.34 | 21.98 (-1.6%) | 23.62 (+7.4%) |
| 100,000 / Open and verify, ms | 7.08 | 7.18 (+1.4%) | 7.28 (+1.4%) |
| 100,000 / Replay and compare, ms | 6.78 | 6.88 (+1.5%) | 6.96 (+1.1%) |
| 100,000 / Transfer, MiB | 1.69 | 1.69 (+0.0%) | 1.69 (+0.0%) |
| 1,000,000 / Direct mock, ms | 43.64 | 43.45 (-0.4%) | 42.65 (-1.8%) |
| 1,000,000 / Mock and recording, ms | 128.27 | 128.89 (+0.5%) | 128.41 (-0.4%) |
| 1,000,000 / Save, ms | 89.00 | 86.62 (-2.7%) | 91.31 (+5.4%) |
| 1,000,000 / Open and verify, ms | 71.17 | 71.38 (+0.3%) | 71.39 (+0.0%) |
| 1,000,000 / Replay and compare, ms | 63.81 | 66.03 (+3.5%) | 65.73 (-0.5%) |
| 1,000,000 / Transfer, MiB | 16.86 | 16.86 (+0.0%) | 16.86 (+0.0%) |

### 10K application nodes

| All current nodes | PR 06.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Open (off), ms | 36.83 | 36.69 (-0.4%) | 37.43 (+2.0%) | 36.69 (-2.0%) |
| Select and render (off), ms | 28.46 | 29.92 (+5.2%) | 29.10 (-2.7%) | 28.29 (-2.8%) |
| Peak RSS (off), MiB | 34.78 | 34.83 (+0.1%) | 34.25 (-1.7%) | 35.00 (+2.2%) |
| Open (solver), ms | 36.86 | 36.48 (-1.0%) | 36.77 (+0.8%) | 37.35 (+1.6%) |
| Select and render (solver), ms | 30.43 | 31.21 (+2.6%) | 31.36 (+0.5%) | 30.45 (-2.9%) |
| Peak RSS (solver), MiB | 37.33 | 37.08 (-0.7%) | 37.36 (+0.8%) | 38.23 (+2.3%) |
| Open (render), ms | 36.47 | 36.83 (+1.0%) | 36.12 (-1.9%) | 36.30 (+0.5%) |
| Select and render (render), ms | 32.76 | 32.61 (-0.5%) | 33.31 (+2.2%) | 32.12 (-3.6%) |
| Peak RSS (render), MiB | 38.95 | 38.86 (-0.2%) | 39.38 (+1.3%) | 39.89 (+1.3%) |
| Full size, MiB | 3.25 | 3.25 (+0.0%) | 3.25 (+0.0%) | 3.25 (+0.0%) |
| Full capture, ms | 127.52 | 125.72 (-1.4%) | 120.92 (-3.8%) | 118.95 (-1.6%) |
| Full capture RSS, MiB | 47.14 | 46.31 (-1.8%) | 46.33 (+0.0%) | 45.44 (-1.9%) |
| Full verification, ms | 138.68 | 139.53 (+0.6%) | 138.76 (-0.6%) | 141.39 (+1.9%) |
| Full / decision rebuild, ms | 46.64 | 47.90 (+2.7%) | 46.23 (-3.5%) | 46.41 (+0.4%) |
| Full / decision with verify, ms | 183.44 | 187.35 (+2.1%) | 184.63 (-1.5%) | 188.92 (+2.3%) |
| Full / decision RSS, MiB | 49.14 | 47.97 (-2.4%) | 47.58 (-0.8%) | 48.50 (+1.9%) |
| Full / full rebuild, ms | 184.81 | 186.21 (+0.8%) | 178.85 (-4.0%) | 185.25 (+3.6%) |
| Full / full with verify, ms | 324.01 | 327.21 (+1.0%) | 328.98 (+0.5%) | 328.47 (-0.2%) |
| Full / full RSS, MiB | 62.06 | 60.67 (-2.2%) | 63.44 (+4.6%) | 63.45 (+0.0%) |
| Decision only size, MiB | 2.03 | 2.03 (+0.0%) | 2.03 (+0.0%) | 2.03 (+0.0%) |
| Decision only capture, ms | 68.87 | 72.62 (+5.4%) | 69.10 (-4.8%) | 74.40 (+7.7%) |
| Decision only capture RSS, MiB | 40.89 | 40.16 (-1.8%) | 40.80 (+1.6%) | 41.08 (+0.7%) |
| Decision only verification, ms | 91.21 | 90.55 (-0.7%) | 91.66 (+1.2%) | 90.00 (-1.8%) |
| Decision only / decision rebuild, ms | 45.34 | 45.86 (+1.2%) | 46.39 (+1.1%) | 45.91 (-1.0%) |
| Decision only / decision with verify, ms | 136.83 | 135.44 (-1.0%) | 138.23 (+2.1%) | 137.01 (-0.9%) |
| Decision only / decision RSS, MiB | 41.17 | 41.16 (-0.0%) | 42.78 (+3.9%) | 42.22 (-1.3%) |
| Archive save, ms | 151.28 | 147.41 (-2.6%) | 150.46 (+2.1%) | 155.69 (+3.5%) |
| Archive update, ms | 121.40 | 125.09 (+3.0%) | 128.14 (+2.4%) | 122.06 (-4.7%) |
| Archive repeat, ms | 5.08 | 5.11 (+0.6%) | 5.10 (-0.2%) | 4.99 (-2.3%) |
| Archive export, ms | 48.63 | 48.71 (+0.2%) | 53.70 (+10.3%) | 50.50 (-6.0%) |
| Archive process RSS, MiB | 61.84 | 63.98 (+3.5%) | 60.34 (-5.7%) | 61.72 (+2.3%) |
| Initial objects, MiB | 2.65 | 2.65 (+0.0%) | 2.65 (+0.0%) | 2.65 (+0.0%) |
| New objects, MiB | 1.14 | 1.14 (+0.0%) | 1.14 (+0.0%) | 1.14 (+0.0%) |
| Repeat objects, MiB | 0.000 | 0.000 | 0.000 | 0.000 |
| Edited export, MiB | 3.25 | 3.25 (+0.0%) | 3.25 (+0.0%) | 3.25 (+0.0%) |
| Edited full rebuild, ms | 189.10 | 184.39 (-2.5%) | 184.34 (-0.0%) | 183.74 (-0.3%) |

| Strict store | PR 06.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Initial build, ms | 122.12 | 123.08 (+0.8%) | 124.66 (+1.3%) | 127.96 (+2.6%) |
| Compute outputs, ms | 35.12 | 35.31 (+0.6%) | 35.39 (+0.2%) | 35.45 (+0.2%) |
| Commit outputs, ms | 52.91 | 52.44 (-0.9%) | 52.63 (+0.4%) | 52.89 (+0.5%) |
| First manifest, ms | 12.01 | 12.42 (+3.4%) | 12.01 (-3.2%) | 11.69 (-2.7%) |
| First patch, ms | 15.89 | 16.24 (+2.2%) | 15.84 (-2.5%) | 15.68 (-1.0%) |
| No change, ms | 0.017 | 0.017 (+0.6%) | 0.013 (-21.3%) | 0.017 (+26.3%) |
| First unrelated edit, ms | 5.32 | 5.11 (-3.9%) | 4.94 (-3.5%) | 5.29 (+7.1%) |
| Warm patch, ms | 5.67 | 5.58 (-1.6%) | 5.14 (-8.0%) | 4.97 (-3.3%) |
| 1% batch, ms | 7.03 | 6.71 (-4.5%) | 7.23 (+7.7%) | 7.13 (-1.4%) |
| Shared fee, ms | 40.52 | 41.00 (+1.2%) | 40.85 (-0.4%) | 42.62 (+4.3%) |
| Full reopen, ms | 45.64 | 50.93 (+11.6%) | 46.09 (-9.5%) | 45.91 (-0.4%) |
| Setup RSS, MiB | 38.47 | 38.16 (-0.8%) | 37.36 (-2.1%) | 37.53 (+0.5%) |
| First patch RSS, MiB | 10.89 | 10.86 (-0.3%) | 10.94 (+0.7%) | 10.88 (-0.5%) |
| Mixed edits RSS, MiB | 38.08 | 37.81 (-0.7%) | 38.02 (+0.6%) | 37.97 (-0.1%) |
| Disk allocation, MiB | 16.54 | 16.54 (+0.0%) | 16.54 (+0.0%) | 16.54 (+0.0%) |
| Small write, ms | 4.95 | 4.93 (-0.4%) | 4.91 (-0.4%) | 4.91 (+0.1%) |
| Deferred fee, ms | 14.41 | 14.72 (+2.2%) | 15.90 (+8.0%) | 14.69 (-7.6%) |
| Dirty order, ms | 0.100 | 0.114 (+14.1%) | 0.154 (+34.8%) | 0.130 (-15.5%) |
| History reopen, ms | 41.36 | 38.56 (-6.8%) | 39.39 (+2.2%) | 38.65 (-1.9%) |

| Explicit selection of 10 bills | PR 06.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Open graph, ms | 12.87 | 12.06 (-6.3%) | 12.24 (+1.5%) | 11.35 (-7.3%) |
| Capture A, ms | 20.57 | 21.11 (+2.6%) | 22.18 (+5.1%) | 20.83 (-6.1%) |
| Capture B, ms | 18.98 | 19.01 (+0.2%) | 18.94 (-0.4%) | 18.50 (-2.3%) |
| Capture process RSS, MiB | 15.33 | 15.41 (+0.5%) | 15.19 (-1.4%) | 15.05 (-0.9%) |
| Verify, ms | 0.961 | 0.926 (-3.6%) | 1.01 (+9.0%) | 0.940 (-6.9%) |
| Replay, ms | 0.896 | 0.940 (+4.9%) | 0.880 (-6.4%) | 0.945 (+7.4%) |
| Rebuild, ms | 51.15 | 47.54 (-7.1%) | 49.68 (+4.5%) | 51.18 (+3.0%) |
| Diff, ms | 0.060 | 0.051 (-15.1%) | 0.058 (+14.4%) | 0.055 (-5.5%) |
| Check current, ms | 3.28 | 3.15 (-4.1%) | 3.26 (+3.7%) | 3.31 (+1.3%) |
| Verify RSS, MiB | 7.80 | 7.86 (+0.8%) | 7.86 (+0.0%) | 7.81 (-0.6%) |
| Replay RSS, MiB | 7.81 | 7.78 (-0.4%) | 7.83 (+0.6%) | 7.73 (-1.3%) |
| Rebuild RSS, MiB | 9.44 | 9.50 (+0.6%) | 9.44 (-0.6%) | 9.44 (+0.0%) |
| Open plus capture A, ms | 34.94 | 31.97 (-8.5%) | 34.78 (+8.8%) | 32.43 (-6.8%) |
| Archive A, ms | 15.15 | 15.49 (+2.2%) | 15.05 (-2.9%) | 15.05 (+0.0%) |
| Archive B, ms | 13.10 | 12.07 (-7.9%) | 13.06 (+8.2%) | 12.06 (-7.6%) |
| Repeat B, ms | 2.92 | 3.05 (+4.5%) | 2.66 (-12.7%) | 2.89 (+8.6%) |
| Export archived B, ms | 19.17 | 15.26 (-20.4%) | 15.36 (+0.6%) | 16.50 (+7.4%) |
| Archive process RSS, MiB | 15.53 | 15.56 (+0.2%) | 15.47 (-0.6%) | 15.36 (-0.7%) |

### 100K application nodes

| All current nodes | PR 06.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Open (off), ms | 353.00 | 315.43 (-10.6%) | 316.18 (+0.2%) | 325.15 (+2.8%) |
| Select and render (off), ms | 365.38 | 336.41 (-7.9%) | 359.44 (+6.8%) | 345.71 (-3.8%) |
| Peak RSS (off), MiB | 225.64 | 226.02 (+0.2%) | 226.50 (+0.2%) | 226.25 (-0.1%) |
| Open (solver), ms | 312.46 | 305.47 (-2.2%) | 313.31 (+2.6%) | 326.22 (+4.1%) |
| Select and render (solver), ms | 368.59 | 375.98 (+2.0%) | 372.18 (-1.0%) | 380.22 (+2.2%) |
| Peak RSS (solver), MiB | 243.03 | 243.06 (+0.0%) | 245.53 (+1.0%) | 243.75 (-0.7%) |
| Open (render), ms | 311.74 | 311.18 (-0.2%) | 306.33 (-1.6%) | 308.68 (+0.8%) |
| Select and render (render), ms | 412.29 | 390.97 (-5.2%) | 399.36 (+2.1%) | 403.45 (+1.0%) |
| Peak RSS (render), MiB | 290.92 | 280.91 (-3.4%) | 291.00 (+3.6%) | 288.75 (-0.8%) |
| Full size, MiB | 32.75 | 32.75 (+0.0%) | 32.75 (+0.0%) | 32.75 (+0.0%) |
| Full capture, ms | 1,287.42 | 1,239.36 (-3.7%) | 1,225.95 (-1.1%) | 1,239.04 (+1.1%) |
| Full capture RSS, MiB | 331.38 | 331.61 (+0.1%) | 336.38 (+1.4%) | 335.12 (-0.4%) |
| Full verification, ms | 1,556.17 | 1,608.38 (+3.4%) | 1,568.76 (-2.5%) | 1,591.82 (+1.5%) |
| Full / decision rebuild, ms | 587.90 | 584.43 (-0.6%) | 563.40 (-3.6%) | 582.84 (+3.5%) |
| Full / decision with verify, ms | 2,144.07 | 2,158.88 (+0.7%) | 2,131.41 (-1.3%) | 2,182.38 (+2.4%) |
| Full / decision RSS, MiB | 360.61 | 356.16 (-1.2%) | 362.94 (+1.9%) | 361.64 (-0.4%) |
| Full / full rebuild, ms | 1,902.51 | 1,798.99 (-5.4%) | 1,812.28 (+0.7%) | 1,830.69 (+1.0%) |
| Full / full with verify, ms | 3,481.20 | 3,382.08 (-2.8%) | 3,433.16 (+1.5%) | 3,427.21 (-0.2%) |
| Full / full RSS, MiB | 546.98 | 516.92 (-5.5%) | 545.77 (+5.6%) | 547.62 (+0.3%) |
| Decision only size, MiB | 20.54 | 20.54 (+0.0%) | 20.54 (+0.0%) | 20.54 (+0.0%) |
| Decision only capture, ms | 630.76 | 642.97 (+1.9%) | 628.48 (-2.3%) | 628.65 (+0.0%) |
| Decision only capture RSS, MiB | 288.38 | 288.48 (+0.0%) | 288.84 (+0.1%) | 287.50 (-0.5%) |
| Decision only verification, ms | 981.26 | 986.60 (+0.5%) | 985.20 (-0.1%) | 1,017.65 (+3.3%) |
| Decision only / decision rebuild, ms | 597.64 | 593.32 (-0.7%) | 566.01 (-4.6%) | 582.43 (+2.9%) |
| Decision only / decision with verify, ms | 1,583.93 | 1,577.85 (-0.4%) | 1,566.75 (-0.7%) | 1,612.09 (+2.9%) |
| Decision only / decision RSS, MiB | 316.36 | 307.53 (-2.8%) | 317.41 (+3.2%) | 316.27 (-0.4%) |
| Archive save, ms | 1,414.45 | 1,399.57 (-1.1%) | 1,382.64 (-1.2%) | 1,403.53 (+1.5%) |
| Archive update, ms | 1,272.84 | 1,256.37 (-1.3%) | 1,246.38 (-0.8%) | 1,278.21 (+2.6%) |
| Archive repeat, ms | 50.68 | 49.92 (-1.5%) | 50.23 (+0.6%) | 50.40 (+0.4%) |
| Archive export, ms | 108.15 | 122.86 (+13.6%) | 107.95 (-12.1%) | 113.31 (+5.0%) |
| Archive process RSS, MiB | 473.55 | 486.22 (+2.7%) | 484.62 (-0.3%) | 481.53 (-0.6%) |
| Initial objects, MiB | 26.14 | 26.14 (+0.0%) | 26.14 (+0.0%) | 26.14 (+0.0%) |
| New objects, MiB | 3.78 | 3.78 (+0.0%) | 3.78 (+0.0%) | 3.78 (+0.0%) |
| Repeat objects, MiB | 0.000 | 0.000 | 0.000 | 0.000 |
| Edited export, MiB | 32.75 | 32.75 (+0.0%) | 32.75 (+0.0%) | 32.75 (+0.0%) |
| Edited full rebuild, ms | 1,857.11 | 1,806.76 (-2.7%) | 1,812.64 (+0.3%) | 1,815.75 (+0.2%) |

| Strict store | PR 06.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Initial build, ms | 1,111.34 | 1,072.58 (-3.5%) | 1,087.67 (+1.4%) | 1,081.01 (-0.6%) |
| Compute outputs, ms | 398.88 | 380.03 (-4.7%) | 381.50 (+0.4%) | 385.01 (+0.9%) |
| Commit outputs, ms | 447.06 | 445.54 (-0.3%) | 455.44 (+2.2%) | 462.89 (+1.6%) |
| First manifest, ms | 53.87 | 57.85 (+7.4%) | 66.84 (+15.5%) | 53.10 (-20.6%) |
| First patch, ms | 19.72 | 20.30 (+2.9%) | 20.43 (+0.6%) | 20.74 (+1.5%) |
| No change, ms | 0.028 | 0.024 (-16.4%) | 0.028 (+20.0%) | 0.023 (-18.4%) |
| First unrelated edit, ms | 7.13 | 6.01 (-15.6%) | 6.25 (+3.9%) | 5.80 (-7.3%) |
| Warm patch, ms | 6.32 | 5.90 (-6.7%) | 6.00 (+1.7%) | 5.79 (-3.5%) |
| 1% batch, ms | 27.81 | 27.16 (-2.3%) | 26.71 (-1.7%) | 25.64 (-4.0%) |
| Shared fee, ms | 499.01 | 490.28 (-1.8%) | 472.42 (-3.6%) | 483.03 (+2.2%) |
| Full reopen, ms | 425.81 | 432.92 (+1.7%) | 422.87 (-2.3%) | 423.43 (+0.1%) |
| Setup RSS, MiB | 295.94 | 292.39 (-1.2%) | 295.30 (+1.0%) | 295.86 (+0.2%) |
| First patch RSS, MiB | 25.61 | 25.64 (+0.1%) | 25.62 (-0.1%) | 25.62 (+0.0%) |
| Mixed edits RSS, MiB | 285.11 | 285.66 (+0.2%) | 285.30 (-0.1%) | 286.12 (+0.3%) |
| Disk allocation, MiB | 141.46 | 141.46 (+0.0%) | 141.46 (+0.0%) | 141.46 (+0.0%) |
| Small write, ms | 4.98 | 4.98 (+0.0%) | 4.93 (-1.0%) | 4.85 (-1.7%) |
| Deferred fee, ms | 118.22 | 115.46 (-2.3%) | 114.43 (-0.9%) | 114.63 (+0.2%) |
| Dirty order, ms | 1.93 | 1.97 (+1.8%) | 1.84 (-6.3%) | 1.94 (+5.6%) |
| History reopen, ms | 331.57 | 312.76 (-5.7%) | 334.78 (+7.0%) | 309.18 (-7.6%) |

| Explicit selection of 10 bills | PR 06.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Open graph, ms | 30.87 | 32.24 (+4.4%) | 34.91 (+8.3%) | 33.60 (-3.8%) |
| Capture A, ms | 25.74 | 26.77 (+4.0%) | 34.58 (+29.2%) | 25.77 (-25.5%) |
| Capture B, ms | 20.99 | 19.04 (-9.3%) | 22.91 (+20.3%) | 18.96 (-17.2%) |
| Capture process RSS, MiB | 30.84 | 30.86 (+0.1%) | 30.84 (-0.1%) | 30.66 (-0.6%) |
| Verify, ms | 0.987 | 0.946 (-4.2%) | 1.01 (+6.7%) | 0.934 (-7.4%) |
| Replay, ms | 0.881 | 0.903 (+2.5%) | 0.993 (+9.9%) | 0.874 (-12.0%) |
| Rebuild, ms | 52.34 | 53.27 (+1.8%) | 62.09 (+16.6%) | 52.74 (-15.1%) |
| Diff, ms | 0.059 | 0.051 (-12.4%) | 0.063 (+22.2%) | 0.058 (-8.2%) |
| Check current, ms | 3.77 | 3.23 (-14.4%) | 3.75 (+16.0%) | 3.53 (-5.9%) |
| Verify RSS, MiB | 7.80 | 7.78 (-0.3%) | 7.84 (+0.8%) | 7.78 (-0.8%) |
| Replay RSS, MiB | 7.77 | 7.80 (+0.4%) | 7.86 (+0.8%) | 7.78 (-1.0%) |
| Rebuild RSS, MiB | 9.48 | 9.59 (+1.2%) | 9.52 (-0.7%) | 9.59 (+0.7%) |
| Open plus capture A, ms | 59.84 | 60.14 (+0.5%) | 65.38 (+8.7%) | 60.62 (-7.3%) |
| Archive A, ms | 18.11 | 18.11 (+0.0%) | 22.42 (+23.8%) | 18.97 (-15.4%) |
| Archive B, ms | 13.01 | 13.00 (-0.1%) | 16.00 (+23.1%) | 13.02 (-18.6%) |
| Repeat B, ms | 2.91 | 2.94 (+1.2%) | 3.01 (+2.4%) | 2.95 (-2.0%) |
| Export archived B, ms | 15.14 | 16.15 (+6.6%) | 16.11 (-0.2%) | 17.40 (+8.0%) |
| Archive process RSS, MiB | 30.98 | 30.94 (-0.1%) | 30.97 (+0.1%) | 30.80 (-0.5%) |

### 1M application nodes

| All current nodes | PR 06.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Open (off), ms | 5,231.78 | 5,017.34 (-4.1%) | 5,157.69 (+2.8%) | 5,082.82 (-1.5%) |
| Select and render (off), ms | 4,614.56 | 4,567.67 (-1.0%) | 4,570.55 (+0.1%) | 4,486.04 (-1.8%) |
| Peak RSS (off), MiB | 1,816.16 | 1,979.38 (+9.0%) | 1,995.91 (+0.8%) | 1,967.59 (-1.4%) |
| Open (solver), ms | 4,390.18 | 4,393.39 (+0.1%) | 4,489.24 (+2.2%) | 4,255.56 (-5.2%) |
| Select and render (solver), ms | 5,026.40 | 4,967.75 (-1.2%) | 5,120.36 (+3.1%) | 4,884.86 (-4.6%) |
| Peak RSS (solver), MiB | 2,012.19 | 2,170.86 (+7.9%) | 1,987.45 (-8.4%) | 2,137.48 (+7.5%) |
| Open (render), ms | 4,453.23 | 4,470.06 (+0.4%) | 4,457.23 (-0.3%) | 4,204.13 (-5.7%) |
| Select and render (render), ms | 5,390.02 | 5,206.59 (-3.4%) | 5,327.81 (+2.3%) | 5,190.58 (-2.6%) |
| Peak RSS (render), MiB | 2,014.73 | 2,477.69 (+23.0%) | 2,404.19 (-3.0%) | 2,536.19 (+5.5%) |
| Full size, MiB | 327.41 | 327.41 (+0.0%) | 327.41 (+0.0%) | 327.41 (+0.0%) |
| Full capture, ms | 14,355.07 | 14,517.65 (+1.1%) | 14,590.36 (+0.5%) | 14,201.72 (-2.7%) |
| Full capture RSS, MiB | 2,442.56 | 2,509.73 (+2.8%) | 2,297.95 (-8.4%) | 2,498.59 (+8.7%) |
| Full verification, ms | 19,265.28 | 18,559.75 (-3.7%) | 19,348.41 (+4.2%) | 18,560.61 (-4.1%) |
| Full / decision rebuild, ms | 8,414.41 | 8,781.90 (+4.4%) | 8,601.35 (-2.1%) | 8,325.45 (-3.2%) |
| Full / decision with verify, ms | 27,679.68 | 27,190.40 (-1.8%) | 27,592.55 (+1.5%) | 26,886.06 (-2.6%) |
| Full / decision RSS, MiB | 2,888.36 | 2,852.17 (-1.3%) | 2,836.31 (-0.6%) | 3,004.81 (+5.9%) |
| Full / full rebuild, ms | 26,394.84 | 25,136.60 (-4.8%) | 26,750.00 (+6.4%) | 26,063.05 (-2.6%) |
| Full / full with verify, ms | 45,766.54 | 43,975.50 (-3.9%) | 45,980.45 (+4.6%) | 44,963.00 (-2.2%) |
| Full / full RSS, MiB | 3,126.09 | 3,753.27 (+20.1%) | 3,241.89 (-13.6%) | 3,484.56 (+7.5%) |
| Decision only size, MiB | 205.42 | 205.42 (+0.0%) | 205.42 (+0.0%) | 205.42 (+0.0%) |
| Decision only capture, ms | 7,542.00 | 7,474.24 (-0.9%) | 7,696.63 (+3.0%) | 7,616.25 (-1.0%) |
| Decision only capture RSS, MiB | 2,510.28 | 2,453.28 (-2.3%) | 2,520.89 (+2.8%) | 2,504.20 (-0.7%) |
| Decision only verification, ms | 12,430.60 | 12,420.68 (-0.1%) | 12,390.23 (-0.2%) | 12,371.91 (-0.1%) |
| Decision only / decision rebuild, ms | 8,399.14 | 8,681.49 (+3.4%) | 8,434.21 (-2.8%) | 8,763.07 (+3.9%) |
| Decision only / decision with verify, ms | 20,880.65 | 21,102.17 (+1.1%) | 20,814.07 (-1.4%) | 21,134.98 (+1.5%) |
| Decision only / decision RSS, MiB | 2,641.03 | 2,571.88 (-2.6%) | 2,600.69 (+1.1%) | 2,651.31 (+1.9%) |
| Archive save, ms | 16,414.43 | 15,898.93 (-3.1%) | 16,101.41 (+1.3%) | 16,456.83 (+2.2%) |
| Archive update, ms | 15,947.90 | 15,798.92 (-0.9%) | 15,651.27 (-0.9%) | 15,502.27 (-1.0%) |
| Archive repeat, ms | 561.30 | 546.47 (-2.6%) | 541.72 (-0.9%) | 536.51 (-1.0%) |
| Archive export, ms | 1,150.07 | 922.26 (-19.8%) | 1,001.23 (+8.6%) | 1,042.27 (+4.1%) |
| Archive process RSS, MiB | 2,737.88 | 2,803.48 (+2.4%) | 2,812.61 (+0.3%) | 2,808.23 (-0.2%) |
| Initial objects, MiB | 259.81 | 259.81 (+0.0%) | 259.81 (+0.0%) | 259.81 (+0.0%) |
| New objects, MiB | 25.25 | 25.25 (+0.0%) | 25.25 (+0.0%) | 25.25 (+0.0%) |
| Repeat objects, MiB | 0.000 | 0.000 | 0.000 | 0.000 |
| Edited export, MiB | 327.41 | 327.41 (+0.0%) | 327.41 (+0.0%) | 327.41 (+0.0%) |
| Edited full rebuild, ms | 26,101.11 | 26,985.45 (+3.4%) | 26,299.26 (-2.5%) | 26,913.13 (+2.3%) |

| Strict store | PR 06.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Initial build, ms | 11,810.91 | 11,605.18 (-1.7%) | 11,831.67 (+2.0%) | 11,765.27 (-0.6%) |
| Compute outputs, ms | 4,593.95 | 4,553.51 (-0.9%) | 4,649.32 (+2.1%) | 4,569.69 (-1.7%) |
| Commit outputs, ms | 4,486.10 | 4,290.28 (-4.4%) | 4,424.07 (+3.1%) | 4,466.48 (+1.0%) |
| First manifest, ms | 52.62 | 50.07 (-4.9%) | 50.72 (+1.3%) | 77.54 (+52.9%) |
| First patch, ms | 51.20 | 46.47 (-9.2%) | 48.88 (+5.2%) | 48.68 (-0.4%) |
| No change, ms | 0.070 | 0.075 (+6.0%) | 0.071 (-5.1%) | 0.069 (-2.4%) |
| First unrelated edit, ms | 11.96 | 7.93 (-33.7%) | 7.57 (-4.5%) | 8.55 (+13.0%) |
| Warm patch, ms | 9.35 | 8.80 (-5.9%) | 8.82 (+0.3%) | 9.07 (+2.8%) |
| 1% batch, ms | 454.83 | 413.83 (-9.0%) | 457.77 (+10.6%) | 438.08 (-4.3%) |
| Shared fee, ms | 6,091.61 | 6,104.87 (+0.2%) | 6,243.34 (+2.3%) | 6,535.04 (+4.7%) |
| Full reopen, ms | 6,042.36 | 5,992.59 (-0.8%) | 6,126.92 (+2.2%) | 5,978.62 (-2.4%) |
| Setup RSS, MiB | 2,551.89 | 2,523.72 (-1.1%) | 2,504.72 (-0.8%) | 2,570.42 (+2.6%) |
| First patch RSS, MiB | 141.89 | 141.77 (-0.1%) | 141.86 (+0.1%) | 141.77 (-0.1%) |
| Mixed edits RSS, MiB | 2,014.39 | 2,116.44 (+5.1%) | 2,150.81 (+1.6%) | 1,995.41 (-7.2%) |
| Disk allocation, MiB | 1,351.64 | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) | 1,351.64 (+0.0%) |
| Small write, ms | 5.07 | 5.52 (+8.9%) | 5.30 (-4.1%) | 5.29 (-0.2%) |
| Deferred fee, ms | 1,834.02 | 1,798.43 (-1.9%) | 1,776.68 (-1.2%) | 1,760.77 (-0.9%) |
| Dirty order, ms | 30.34 | 31.03 (+2.3%) | 31.25 (+0.7%) | 29.74 (-4.8%) |
| History reopen, ms | 4,647.40 | 4,596.28 (-1.1%) | 4,584.75 (-0.3%) | 4,550.05 (-0.8%) |

| Explicit selection of 10 bills | PR 06.5 | A | B | C |
| --- | ---: | ---: | ---: | ---: |
| Open graph, ms | 60.23 | 83.89 (+39.3%) | 64.18 (-23.5%) | 73.67 (+14.8%) |
| Capture A, ms | 54.94 | 58.73 (+6.9%) | 51.20 (-12.8%) | 57.09 (+11.5%) |
| Capture B, ms | 19.03 | 19.82 (+4.2%) | 19.81 (-0.1%) | 19.95 (+0.7%) |
| Capture process RSS, MiB | 147.33 | 147.45 (+0.1%) | 147.33 (-0.1%) | 147.39 (+0.0%) |
| Verify, ms | 0.970 | 0.933 (-3.8%) | 0.992 (+6.4%) | 0.969 (-2.4%) |
| Replay, ms | 0.906 | 0.992 (+9.4%) | 0.924 (-6.8%) | 0.955 (+3.3%) |
| Rebuild, ms | 52.73 | 56.75 (+7.6%) | 51.92 (-8.5%) | 54.39 (+4.8%) |
| Diff, ms | 0.058 | 0.060 (+3.6%) | 0.053 (-11.8%) | 0.059 (+11.0%) |
| Check current, ms | 3.97 | 3.99 (+0.5%) | 3.54 (-11.3%) | 3.91 (+10.5%) |
| Verify RSS, MiB | 7.80 | 7.78 (-0.3%) | 7.89 (+1.4%) | 7.75 (-1.8%) |
| Replay RSS, MiB | 7.81 | 7.91 (+1.3%) | 7.84 (-0.9%) | 7.77 (-0.9%) |
| Rebuild RSS, MiB | 9.48 | 9.53 (+0.5%) | 9.47 (-0.6%) | 9.45 (-0.2%) |
| Open plus capture A, ms | 114.85 | 137.77 (+20.0%) | 115.04 (-16.5%) | 123.75 (+7.6%) |
| Archive A, ms | 49.12 | 49.08 (-0.1%) | 46.06 (-6.2%) | 50.77 (+10.2%) |
| Archive B, ms | 13.22 | 13.90 (+5.2%) | 13.05 (-6.2%) | 13.08 (+0.2%) |
| Repeat B, ms | 3.29 | 3.43 (+4.5%) | 3.11 (-9.4%) | 3.29 (+5.9%) |
| Export archived B, ms | 16.22 | 16.34 (+0.7%) | 16.15 (-1.1%) | 17.33 (+7.3%) |
| Archive process RSS, MiB | 147.84 | 147.77 (-0.0%) | 147.78 (+0.0%) | 147.61 (-0.1%) |
