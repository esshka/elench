# Reproducible derivations · PR 01 and PR 02 results

20 December 2026. Local macOS 27.2.1 ARM64, CPython 3.13.0, Rust 1.94.0.
The [implementation plan](../../docs/plans/v0.3.0.md) defines the scope.
The baseline driver starts at `70e97bf`. The identity implementation is
`ad74c65`. This report includes the additional code and closure controls.

**Decision.** Proceed to the strict store prototype. The identity layer
distinguishes changes in declared inputs. The current runtime still uses
the old read path. Keep the B1 regression open until strict reads use the
new keys and reject a stale result after restart.

## Baseline on released 0.2.0 packages

Use [the driver instructions](README.md) with 30 repetitions. Each trial
has an empty store. Both Python sessions and both MCP sessions run in
separate processes for their respective restart tests. The reference
receives only the source log. Each expected public read set is checked
against the hand labels. No external models or tools participate.

| Case | Clean result | Released result | Trials with a wrong value |
| --- | --- | --- | ---: |
| B1, replace callback body | 200 → 300 | 200 → 200 | 30/30 |
| B1, change captured multiplier | 200 → 300 | 200 → 200 | 30/30 |
| B2, switch selector and edit both branches | 7 → 7 → 7 → 11 | 7 → 7 → 7 → 11 | 0/30 |
| B3, replace formula and roll back | 200 → 300 → 200 | 200 → 300 → 200 | 0/30 |

- B1 returned the old value with zero callback calls and an empty dirty
  list after restart in all 60 trials. The selected context stayed the
  same. A new callback name returned 300 each time. The public manifest
  still named the correct price. A check of field reads alone would miss
  both errors.
- B2 kept the output node ID when the selector changed. The manifest
  switched from `pick,x` to `pick,y`. The edit of x caused zero calls.
  The edit of y caused one call. This is a useful control for early cutoff.
- B3 observed generations 2, 3 and 2. This tests stored formulas and
  rollback in the original store. It does not test portable replay.
- All 120 trials matched the frozen behavior. This includes the known
  errors. The reference test also rejected a deliberately stale evaluator.
  These are repetitions of fixed inputs. They give no estimate of the
  error rate in other applications.

## E01 and E02 at the identity layer

Run `cargo test -p elench-core derivation`. The [Rust tests](../../crates/core/src/derivation/tests.rs)
construct typed inputs directly. Six variants independently change the
artifact, declared version, configuration, environment, runtime or
evaluator. A repeated definition is the unchanged control.

| Argument count | Changed keys / expected changes | Stable control keys |
| ---: | ---: | ---: |
| 1 | 6/6 | 1/1 |
| 100 | 600/600 | 100/100 |
| 1,000 | 6,000/6,000 | 1,000/1,000 |

All variant sets were pairwise disjoint within each size. These counts
refer to keys. No engine invalidations were measured. In the negative
control, the same declared inputs and two different output values had the
same build key and different record IDs. A cache hit alone cannot detect
a hidden change. Strict registration needs an artifact resolver and an
explicit policy for captured values and unverifiable code.

The equal-value fixture kept the value ID across two branches. The child
build and record IDs changed. A value-only parent kept its key and changed
its evidence. A parent that reads provenance changed its key. The tests
also separated missing fields from null, rejected an empty manifest and
built a producer and consumer before computing the revision ID.

## E04 on one host

Run [the identity checks](README.md#e04-identity-checks) with 30 pairs of
fresh Rust and Python processes. Use Python hash seeds 0 through 29,
three time zones and one through four Rust test threads. Each pair
has its own temporary working directory. Python uses `blake3==1.0.8`.
The two implementations of the encoding are independent. Both use
BLAKE3 libraries for the digest.

| Check | Result |
| --- | ---: |
| Process pairs with all checks complete | 30/30 |
| Correct byte and digest vectors per reader across repetitions | 1,920/1,920 |
| Malformed vectors rejected per reader across repetitions | 480/480 |
| Proper prefix checks across the 64 fixtures, including empty prefixes | 1,938/1,938 rejected by each reader |

The test corpus has 64 valid and 16 malformed vectors. The Rust tests
check each proper prefix on every execution. The Python offline suite
checks the same prefixes once. The workspace tests also passed the frozen
node ID, API cache key and stored snapshot checks.

The Linux, Windows and macOS matrix has a workflow definition. Only the
local macOS ARM64 result is available here. Cross-host lock exchange,
independent graph rebuild, live reads after a definition change, migration
and the 10K to 1M cost tests need later implementation steps.

## Run identifiers

- Source fixture SHA-256 `082d38facb8e69246ea6879aa202be14b630c28dc9c2f242d0cff5c7a90809c1`.
- Vector file SHA-256 `2889ad223c53878c10e67f2f8c460287ff3d9991717cc6d538744b47105c17f8`.
- Local output directories under `benchmarks/runs/` are `pr01-code-30`
  and `pr01-closure-30`. The final identity log is `pr02-final-30.jsonl`.
  These files are ignored by Git.
