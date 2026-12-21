# PR 08 and PR 09. Interface agreement and release checks

**Decision. The 0.3.0-rc.1 order exchange passed all 16 pairs.** Keep
strict mode opt-in. The compatibility claim covers the synthetic order
and supported operations below. Publication of a stable version is a
separate decision. See [compatibility and migration](../../docs/release-candidate.md)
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

The [first run](https://github.com/esshka/elench/actions/runs/50840849060)
completed the identity vectors on all four platforms. Its separate
macOS build did not acquire a hosted ARM64 runner. The
[second run](https://github.com/esshka/elench/actions/runs/50844711948)
at `0b4631d` passed all 21 jobs. It used the local macOS ARM64 build
for the fourth platform. The workflow changes after `f372535` affected
only CI, test code and instructions. The Rust and Python products
were unchanged. See the [job IDs and artifact digests](../results/rc1-exchange.json).

Rows identify the producer. Columns identify the consumer. Both MCP
programs created the order on each producer. Each consumer used the
local CLI and wheel to verify, replay and rebuild both packages.

| Producer | Linux x86-64 | Linux ARM64 | macOS ARM64 | Windows x86-64 |
| --- | --- | --- | --- | --- |
| Linux x86-64 | [Pass](https://github.com/esshka/elench/actions/runs/50844711948/job/156928853154) | [Pass](https://github.com/esshka/elench/actions/runs/50844711948/job/156928853144) | Pass locally | [Pass](https://github.com/esshka/elench/actions/runs/50844711948/job/156928853212) |
| Linux ARM64 | [Pass](https://github.com/esshka/elench/actions/runs/50844711948/job/156928853247) | [Pass](https://github.com/esshka/elench/actions/runs/50844711948/job/156928853158) | Pass locally | [Pass](https://github.com/esshka/elench/actions/runs/50844711948/job/156928853131) |
| macOS ARM64 | [Pass](https://github.com/esshka/elench/actions/runs/50844711948/job/156928853318) | [Pass](https://github.com/esshka/elench/actions/runs/50844711948/job/156928853124) | Pass locally | [Pass](https://github.com/esshka/elench/actions/runs/50844711948/job/156928853229) |
| Windows x86-64 | [Pass](https://github.com/esshka/elench/actions/runs/50844711948/job/156928853355) | [Pass](https://github.com/esshka/elench/actions/runs/50844711948/job/156928853256) | Pass locally | [Pass](https://github.com/esshka/elench/actions/runs/50844711948/job/156928853172) |

The twelve hosted consumers and four local consumers ran with network
restrictions. The macOS consumer downloaded only the three synthetic
order artifacts before entering the offline profile. All eight packages
had identical manifests and packed objects. All 32 replays matched the
golden bytes. Each rebuild produced 200. The exchange covers a portable
local formula lock. The platform matrix does not certify arbitrary Python
callbacks, live model output, every trace format or every receipt.

The six Rust source packages passed `cargo package --workspace --locked
--exclude elench-py` with access to the registry index. In offline mode,
Cargo 1.94.0 and 1.91.0 failed to resolve a hash in their temporary
registry. A separate offline build from the six extracted archives
passed both CLI integration tests. The local macOS archive passed an
offline wheel installation and the worked example in a new directory.

## E11. Five paired trials per size and arm

See the [timings and memory samples](../results/rc1-cost.json).
The source for the candidate is `d6422dd`. The release worker comes
from tag `v0.2.0`. A is the release. B is the candidate in compatibility
mode. C is strict mode. D adds explicit capture and full selection
work to a strict setup. A, B and C include both mixed edits and the
20-write history. The workers alternate sizes and rotate arms. Timings
exclude fixture copies. They include file system cache effects. The
host also ran short checks during the first small-size trials. A and
B contain the requested number of nodes. C and D have two additional
private guards.

### Existing work

Medians are in ms. The cold peak is the process high-water mark in
MiB during the first patch. The warm single patch and the bulk price
change include recompute. A shared fee reaches all bills. Write is the
median of five per-trial medians of 20 writes.

| Size | Arm | Cold patch | Cold peak | Warm patch | 1% change | Fee | Write |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10K | A | 13.94 | 9.25 | 5.21 | 5.33 | 17.16 | 4.81 |
| 10K | B | 14.22 | 9.11 | 5.01 | 6.09 | 17.15 | 4.62 |
| 10K | C | 15.57 | 10.84 | 5.13 | 6.83 | 37.98 | 4.77 |
| 100K | A | 21.55 | 27.78 | 5.12 | 12.40 | 157.20 | 4.72 |
| 100K | B | 19.15 | 24.69 | 5.00 | 11.97 | 170.51 | 4.77 |
| 100K | C | 19.17 | 25.53 | 5.78 | 24.84 | 456.08 | 4.76 |
| 1M | A | 70.57 | 173.12 | 6.26 | 110.71 | 2598.42 | 5.10 |
| 1M | B | 48.76 | 140.33 | 6.23 | 115.41 | 2714.12 | 5.06 |
| 1M | C | 47.73 | 141.75 | 8.23 | 398.46 | 5877.81 | 5.08 |

### Explicit locks and full traces

The explicit request selects ten bills and their 43 evidence nodes.
Cold capture includes opening the file. The next four operations use
separate processes. Rebuild checks approved evaluators and the rendered
bytes. Full export saves the entire trace. Full rebuild includes verification.
The full peak is the process high-water mark during that rebuild.

| Size | Cold capture, ms | Verify, ms | Replay, ms | Rebuild, ms | 100 saves, ms | Full export, s | Full rebuild, s | Full peak, MiB |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10K | 33.33 | 0.97 | 0.88 | 49.19 | 220.66 | 0.12 | 0.31 | 59.31 |
| 100K | 63.99 | 1.00 | 0.95 | 54.09 | 223.69 | 1.15 | 3.22 | 520.28 |
| 1M | 142.90 | 0.96 | 0.91 | 52.62 | 270.08 | 13.46 | 41.78 | 3938.58 |

All 15 explicit trials used the indexed path for the fixed request.
All 15 archive tests inserted zero additional object bytes for each
of 100 identical saves. The initial isolated ten-output archive stored
28,214 bytes in 86 payloads. The next revision reused 78 objects and
added 5,011 payload bytes. Database pages, manifests and indexes cost
extra. All-current selection rendered 10K, 100K and 1M public nodes
respectively. All decision and full rebuilds matched the original
render. The process timeout for trace operations was 120 seconds.

The increasing selections share objects in one embedded archive.
The times below are median ms per save in ascending size order. Later
saves can reuse data from smaller selections.

| Size | 1 bill | 10 bills | 100 bills | 1000 bills |
| --- | ---: | ---: | ---: | ---: |
| 10K | 10.55 | 18.03 | 46.24 | 366.55 |
| 100K | 20.65 | 36.20 | 168.31 | 462.87 |
| 1M | 54.53 | 47.99 | 289.60 | 1706.84 |

### Before and after the file header

The first series exposed a legacy writer compatibility problem. The
second series includes the file prefix, stricter request validation
and sanitized Python errors. All 15 pairs preserved both explicit lock
IDs, the full selection ID and the exact render digest. The two series
ran at different times. The differences do not isolate the cost of
the header. The JSON includes both sets of worker digests and ranges.

| Size | Cold strict patch before, ms | After, ms | Cold strict peak before, MiB | After, MiB | Cold capture before, ms | After, ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10K | 15.39 | 15.57 | 10.86 | 10.84 | 31.24 | 33.33 |
| 100K | 20.06 | 19.17 | 25.61 | 25.53 | 62.37 | 63.99 |
| 1M | 48.32 | 47.73 | 141.77 | 141.75 | 109.31 | 142.90 |

### Budget decisions

Check B when the median for a small operation increases by more than
10% and 2 ms. The C targets for the first patch are at most 25% extra
time and 20% extra peak RSS against A. The JSON retains the individual
observations. Five trials cannot support p95 estimates.

- 10K strict cold patch time changed by +11.7% and peak RSS by +17.2%.
- 100K strict cold patch time changed by -11.0% and peak RSS by -8.1%.
  Review `B.cold_manifest` with medians of 47.14 and 55.55. The ranges were 28.68–50.57 and 43.25–59.31.
- 1M strict cold patch time changed by -32.4% and peak RSS by -18.1%.

Keep strict mode opt-in. The cost of provenance is most visible on
large shared edits. Use explicit keys for a small request. Reserve full
traces for work that needs the solver evidence. Repeat flagged small
operations on an idle host before claiming a performance improvement.

### Follow-up on the two timing changes

The first 100K manifest read in compatibility mode crossed the review
threshold in both five-trial series. The ranges overlapped. Two further
series alternated 20 pairs each on copies of the same 0.2 setup. Their
median paired differences were +0.07 and +0.26 ms. Neither reproduced
the original 8.41 ms gap. Keep the initial result in the report and
monitor it on other filesystems. No change to the compatibility reader
is justified by these trials.

The median cold capture on 1M also increased between builds. To isolate
the prefix, the candidate read the same redb pages with and without the
header. With the original prefixed file and a sequential copy of the
unprefixed data, 20 pairs gave a median difference of +42.87 ms. With
both files written in the same order, another 20 pairs gave −1.63 ms.
The first comparison mixes file layout and header effects. The controlled
comparison does not establish a header penalty. Keep the prefix because
it prevented all observed legacy writes. Do not predict cold capture
latency from the warm replay time.
