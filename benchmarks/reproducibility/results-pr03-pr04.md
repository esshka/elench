# Strict local derivations and storage costs

20 December 2026. See the [implementation plan](../../docs/plans/v0.3.0.md),
[commands](README.md#strict-local-runs-for-pr-03-and-pr-04) and
[individual timing and memory samples](../results/strict-local.json).

**Decision.** Keep strict mode opt-in. It fixes the stale callback cases
with declared inputs. The first-patch memory budget fails at every size.
Measure and reduce record encoding and persistence costs before using
strict mode as a default.

## Behavior across three stages

The first column uses the released 0.2.0 Python package and MCP program.
PR 03 uses the v4 store with the original callback path. PR 04 adds
registration, guards and build records. Each trial starts with an empty
file. The reference calculates from the source log. The counts below
show agreement with the reference, including public reads.

| Test | Released 0.2.0 | PR 03 | PR 04 |
| --- | ---: | ---: | ---: |
| B1, change the Python function body | 0/30 | 0/30 | 30/30 |
| B1, change a captured multiplier | 0/30 | 0/30 | 30/30 |
| B2, switch equal branches and edit each field | 30/30 | 30/30 | 30/30 |
| B3, replace the stored formula and roll back | 30/30 | 30/30 | 30/30 |
| Total | 60/120 | 60/120 | 120/120 |

The old code returned 200 instead of 300 in both B1 cases. All stages
read the correct price field. PR 04 blocked all 60 obsolete indexed
reads before synchronization without loading the graph. The driver then
called `sync_definitions()` and observed one call and 300 in each case.
The strict worker counts calls outside the producer with a profile hook.
In B2 the selected node ID stayed the same, the evidence ID changed and
editing the abandoned field left the new record unchanged. Repeating
these fixed cases measures consistency. It cannot estimate the frequency
of stale results in arbitrary applications.

### Additional checks

- E01. A Rust test reopened strict files with 1, 100 and 1,000 argument
  instances. Every instance became dirty, including unopened instances.
  A stale batch could not commit. Rollback restored the earlier record
  and required the matching definition to read it.
- E02. Tests cover membership, missing fields, null, captured configuration,
  a changed Python helper, a nested output, equal-value cutoff, deferred
  refresh, a failed callback and an indexed patch after a restart.
- E03. The [history driver](history.py) ran 20 seeds with 100 operations
  per seed on chains, diamonds, fan-out, disconnected components and
  dynamic branches. It checked values and public manifests after each
  operation, including reopen, rollback and writes on a new branch. It
  checked dirty sets and refused stale reads before deferred refresh.
  All 10,000 operations passed. Separate transaction tests cover stale
  batches. The driver uses one writer and provides no concurrency model.
- Storage. The migration test copied 34 generations, including a checkpoint,
  deltas, a branch, saved locks and a synthetic paid cache entry. The
  source bytes stayed unchanged. A separate run used a file from the
  published 0.2.0 wheel. Import left its producer unknown until a fresh
  calculation. The released MCP binary failed to open the new file.
  Transaction tests cover a conflicting build and damaged bytes. These
  tests do not simulate every possible power loss.

## Scale protocol

Use the same [release worker](../../crates/runtime/examples/local_scale.rs)
and [measurement harness](../local_scale.py) on macOS ARM64 with Rust
1.94.0. The baseline uses `9fa52ea`. The storage run uses the PR 03
writer from the `a2de573` stage. The final run uses the PR 04 writer.
No models, network calls or embedding providers participate in the runs.

Five trials per size and stage cover mixed edits and five cover history.
That gives 90 scale trials. The size order alternates. Stage order is
fixed. The filesystem cache stays active. Some builds and tests ran on
the same machine during measurement. In particular, PR 03 had a wide
range for the 1M warm patch (10.16 to 23.90 ms) and batch edit (153.28
to 634.37 ms). Do not infer a speed improvement from a reversal of small
timings. Compare large differences and rerun on an idle host for release.

The sizes count application nodes. PR 04 adds two private definition
nodes, one registration generation and one dependency per output. The
number of orders and public outputs stays fixed. Setup includes the first
definition sync. Cold operations include opening the file. The worker
rejects full graph loads on the first manifest and first patch. The
1% edit excludes the row already changed by the single patch. Changing
the fee affects 199,999 bills at 1M. History uses 20 edits to an unused
setting and a deferred change of the fee.

Each cell is a median. A small write uses 100 individual observations
per size and stage. Other times use five observations. Percentages use
the unrounded medians of the compact samples. A positive change is a
cost increase. The allocation is the file space in use after mixed edits.

### Atomic writes and recovery

All times are in milliseconds.

| Nodes | Operation | Baseline | PR 03 | PR 04 | 03 vs baseline | 04 vs 03 | 04 vs baseline |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10K | Initial build | 81.93 | 81.52 | 172.54 | -0.5% | +111.7% | +110.6% |
| 10K | First manifest | 11.23 | 10.34 | 11.43 | -7.9% | +10.5% | +1.7% |
| 10K | First patch | 17.22 | 15.56 | 17.71 | -9.6% | +13.8% | +2.8% |
| 10K | Warm patch | 5.05 | 4.97 | 5.46 | -1.5% | +9.8% | +8.2% |
| 10K | 1% batch | 5.16 | 5.80 | 7.71 | +12.4% | +32.9% | +49.3% |
| 10K | Shared fee | 17.16 | 19.21 | 93.65 | +11.9% | +387.6% | +445.8% |
| 10K | Full reopen | 38.60 | 41.50 | 47.54 | +7.5% | +14.6% | +23.2% |
| 100K | Initial build | 499.37 | 519.84 | 1,501.59 | +4.1% | +188.9% | +200.7% |
| 100K | First manifest | 26.43 | 28.69 | 66.81 | +8.5% | +132.9% | +152.8% |
| 100K | First patch | 21.39 | 20.19 | 30.66 | -5.6% | +51.8% | +43.3% |
| 100K | Warm patch | 4.99 | 5.53 | 6.52 | +10.8% | +17.8% | +30.5% |
| 100K | 1% batch | 12.19 | 14.56 | 68.50 | +19.5% | +370.4% | +462.0% |
| 100K | Shared fee | 159.82 | 181.14 | 1,881.01 | +13.3% | +938.4% | +1077.0% |
| 100K | Full reopen | 324.96 | 356.66 | 410.42 | +9.8% | +15.1% | +26.3% |
| 1M | Initial build | 6,069.89 | 6,806.78 | 20,909.52 | +12.1% | +207.2% | +244.5% |
| 1M | First manifest | 132.04 | 157.84 | 94.43 | +19.5% | -40.2% | -28.5% |
| 1M | First patch | 88.97 | 69.83 | 148.86 | -21.5% | +113.2% | +67.3% |
| 1M | Warm patch | 6.61 | 16.50 | 7.33 | +149.8% | -55.6% | +11.0% |
| 1M | 1% batch | 108.94 | 159.60 | 1,392.36 | +46.5% | +772.4% | +1178.1% |
| 1M | Shared fee | 2,448.04 | 3,249.18 | 16,545.06 | +32.7% | +409.2% | +575.8% |
| 1M | Full reopen | 4,671.12 | 5,097.60 | 5,636.97 | +9.1% | +10.6% | +20.7% |

### History and deferred invalidation

All times are in milliseconds.

| Nodes | Operation | Baseline | PR 03 | PR 04 | 03 vs baseline | 04 vs 03 | 04 vs baseline |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10K | Small write | 4.60 | 4.72 | 4.84 | +2.6% | +2.6% | +5.2% |
| 10K | Shared fee without refresh | 15.52 | 15.72 | 21.18 | +1.3% | +34.7% | +36.5% |
| 10K | Dirty order | 0.08 | 0.07 | 0.10 | -12.4% | +39.0% | +21.8% |
| 10K | Full reopen after 20 edits | 33.98 | 33.03 | 37.92 | -2.8% | +14.8% | +11.6% |
| 100K | Small write | 4.78 | 5.01 | 4.82 | +4.9% | -3.9% | +0.8% |
| 100K | Shared fee without refresh | 84.56 | 88.51 | 117.21 | +4.7% | +32.4% | +38.6% |
| 100K | Dirty order | 1.48 | 1.42 | 1.69 | -4.5% | +19.2% | +13.9% |
| 100K | Full reopen after 20 edits | 252.63 | 269.78 | 305.62 | +6.8% | +13.3% | +21.0% |
| 1M | Small write | 5.07 | 5.21 | 5.38 | +2.8% | +3.4% | +6.2% |
| 1M | Shared fee without refresh | 1,050.53 | 1,043.79 | 1,803.01 | -0.6% | +72.7% | +71.6% |
| 1M | Dirty order | 22.44 | 21.61 | 26.31 | -3.7% | +21.7% | +17.2% |
| 1M | Full reopen after 20 edits | 3,861.41 | 3,623.97 | 4,137.42 | -6.1% | +14.2% | +7.1% |

### Memory and storage

All sizes are in MiB.

| Nodes | Operation | Baseline | PR 03 | PR 04 | 03 vs baseline | 04 vs 03 | 04 vs baseline |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10K | Peak RSS during setup | 27.70 | 29.66 | 48.66 | +7.1% | +64.1% | +75.7% |
| 10K | Peak RSS on the first patch | 9.22 | 9.30 | 12.33 | +0.9% | +32.6% | +33.7% |
| 10K | Peak RSS during mixed edits | 23.75 | 23.66 | 54.17 | -0.4% | +129.0% | +128.1% |
| 10K | Allocated file after edits | 8.27 | 8.27 | 33.07 | +0.0% | +299.9% | +299.9% |
| 100K | Peak RSS during setup | 208.64 | 213.28 | 409.34 | +2.2% | +91.9% | +96.2% |
| 100K | Peak RSS on the first patch | 27.77 | 27.83 | 39.53 | +0.2% | +42.0% | +42.3% |
| 100K | Peak RSS during mixed edits | 192.77 | 195.45 | 448.55 | +1.4% | +129.5% | +132.7% |
| 100K | Allocated file after edits | 78.87 | 78.89 | 248.71 | +0.0% | +215.3% | +215.3% |
| 1M | Peak RSS during setup | 2,158.20 | 2,267.45 | 3,810.06 | +5.1% | +68.0% | +76.5% |
| 1M | Peak RSS on the first patch | 173.06 | 173.22 | 305.33 | +0.1% | +76.3% | +76.4% |
| 1M | Peak RSS during mixed edits | 1,817.17 | 1,753.22 | 3,668.05 | -3.5% | +109.2% | +101.9% |
| 1M | Allocated file after edits | 773.21 | 773.21 | 2,570.06 | +0.0% | +232.4% | +232.4% |

## Interpretation and next measurements

The proposed first-patch budget allows 25% more time and 20% more peak
RSS than the baseline. PR 04 passes the time budget only at 10K. It
misses the memory budget at 10K, 100K and 1M. The sparse path still
avoids full recovery. At 1M its first patch takes 148.86 ms and peaks at
305.33 MiB. Reopening the full graph remains much more expensive.

At 1M the median initial derivation compute phase rose from 1.70 s to
7.57 s. Its commit phase rose from 1.96 s to 10.60 s. These measurements
show costs in both phases. They do not isolate individual functions.
The next profile should separate canonical encoding, duplicate build
hashes, child record lookup, revision verification and redb page writes.
Check the cost of holding all encoded bodies until commit. Compare the
same workloads with bounded buffers and a compact revision directory.
Keep the tests for rollback, atomicity and deterministic conflict rejection.

The application must still declare external inputs. Python inspects
code, ordinary captures, defaults and statically referenced helpers.
A dynamic lookup, external service or undeclared runtime side effect can
escape these checks. Rust callers supply their own artifact identities.
No portable context export, execution receipt or independent lock rebuild
is claimed by these results.
