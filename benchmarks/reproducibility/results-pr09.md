# PR 08 and PR 09. Interface agreement and release checks

**Decision. Hold the stable release.** The local candidate targets macOS
ARM64. A local success cannot certify the full producer and consumer
matrix. See [compatibility and migration](../../docs/release-candidate.md)
and [reproduction instructions](README.md#candidate-checks).

## Test boundaries

The historical reference is release `v0.2.0` at `bb8d408`. The interface
change is `931147a`. A saved lock proves what the engine recorded. In the
[missing-edge experiment](results-pr07.md) the engine failed to update a
stale conclusion and reproduced it exactly. No replay can discover a
dependency that the producer did not record.

The synthetic order fixture pins the local lock ID independently of the
producer. Each MCP program stores an explicit selection and exits. The
CLI exports the selection after restart. Python and the CLI compare
the manifest, original bytes, fresh calculation, direct reads and first
changed dependency. After a price change, the old lock returns 200 and
the current check reports a mismatch. A second empty store cannot
resolve the same ID. The check uses only synthetic data.

The held-out fixture uses two field selectors that can point to the same
input and a noncommutative join. It differs from the five development
shapes. Its 20 seeds, 91001 through 91020, include edits, deferred reads,
restarts and rollbacks. The reference computes the two selected values
and the join directly from the source log. Five checkpoints in
each trial use a portable replay and callback rebuild. This is an
internal held-out set, with no claim of external review.

## Migration finding

The first E10 trial rejected the new file with the correct error code
but **changed the disposable file**. On a callback fixture the length
increased from 110592 to 122880 bytes. The old reader had already opened
redb for writing when it checked the table type. All eight disposable
files changed on a diagnostic repeat. The original source files stayed
unchanged. This is a failure of the original no-write requirement.

New strict files reserve a 4096-byte prefix with their own signature.
The database library checks the signature before opening its tables.
The strict backend uses the same native file lock ranges as redb. It
also reads earlier unprefixed strict development files in their existing
layout. They retain the original limitation. Keep old programs away
from those files. Use conversion on a closed 0.2 file for a new store.


## Local evidence on macOS ARM64

Use the [individual fixture records](../results/rc1-interfaces.json) to
separate the released control from the candidate. Tests used CPython
3.13.0 and Rust 1.94.0 on an Apple Silicon host.

| Check | Result | Interpretation |
| --- | --- | --- |
| B1 implementation and captured multiplier | 60/60 candidate, 0/60 released | The released control returned 200 instead of 300. |
| B2 equal branch and B3 formula rollback | 60/60 on both versions | The reference uses the operation log. |
| Held-out selectors and join | 2000/2000 operations, 100/100 rebuilds | Includes the first read after rollback, cold opens and deferred refresh. |
| E04 canonical vectors | 30/30 process pairs, 64 positive and 16 negative vectors each | The Rust and Python readers used three time zones. |
| E04 local package exchange | 30/30 runs on one platform | Both MCP servers produced equal manifests and packed objects. Their SHA-256 values stayed constant across runs. |
| E05 to E08 | Workspace tests passed | Includes solver enumeration, retry and cache paths, tool branches, stale evidence and rule gates. No live API calls. |
| E09 damaged local package | 19/19 rejected by four CLI operations and three Python methods | Includes a missing pack, duplicate field, wrong format, excessive depth, trailing data and removal or damage of each of seven objects. |
| E09 interrupted publication | 12/12 subprocess exits | Before and after a graph commit, rollback, local archive commit, selection commit, conversion publication and export rename. |
| E10 migration | 8/8 conversions | Two imports each of callbacks, formulas, a mock model store and a separate cache. The released reader exited with code 2 and all eight disposable copies kept identical bytes. |
| E10 rollback | Passed | The released wheel read 302 from a restored copy. The source files stayed unchanged. Two abrupt application exits exposed complete states. |

Each callback conversion checked the source and recalculated total in
generations 2 through 34. The unregistered producer stayed unknown
until refresh. A separate Rust fixture checks all 34 graph snapshots,
parent links, locks and a synthetic cache entry. The separate 0.2 cache
fixture is empty. The model and cache imports test storage compatibility,
not model execution in strict local mode.

The process tests simulate termination without cleanup. They do not
simulate controller or disk loss. The disposable order transfer ran
under a macOS process profile that denied networking. The same
restriction does not apply to ordinary local HTTP test servers.

## Cross-platform status

One of 16 required platform pairs has local evidence (macOS ARM64 to
macOS ARM64). The remaining 15 pairs are untested. The manual
[workflow](../../.github/workflows/identity.yml) includes Linux x86-64,
Linux ARM64, macOS ARM64 and Windows x86-64. Each consumer downloads
its own package and the two exported order bundles from one producer.
The runner never receives a producer database, cache or callback.
The held-out results and local package checks cannot replace this matrix.
