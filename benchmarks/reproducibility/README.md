# Reproducibility checks

See [the PR 01 and PR 02 results](results-030.md) for the first measurements.

Run from the repository root. Use the released packages in a separate
environment. Keep this environment when you change the workspace version.

```bash
uv venv target/baseline
uv pip install --python target/baseline/bin/python elench-py==0.2.0
cargo install --locked --root target/baseline elench-mcp --version 0.2.0
python -m benchmarks.reproducibility run --mode baseline \
  --python target/baseline/bin/python --mcp target/baseline/bin/elench-mcp \
  --repeat 10 --out benchmarks/runs/baseline-020
```

Use a new output directory for each run. Select one case with `--case B1`.
The default B1 variant replaces the callback body. Repeat with
`--case B1 --b1-change closure` to change only the captured multiplier.
The driver checks the package version in each Python process and the MCP
version during initialization. It writes the fixture digest and command
to `config.json`. Each line of `results.jsonl` describes one trial.

The source log in [cases.json](cases.json) has hand-labeled values and
public reads. The reference rebuilds each prefix without Elench. Only the
source and instructions go to the engine. Each trial uses a new file.
B1 and B3 restart the producer before the second definition. B2 tests
deferred patches and reads the result after each edit.

- B1 changes the multiplier under the same Python name. The fresh result
  is 300. Version 0.2.0 serves 200 without executing the new callback.
  A separate name must give 300.
- B2 switches a selector between equal fields. Check the node ID, reads,
  dirty flags and callback counts after changes to both fields.
- B3 replaces an MCP formula and rolls back. Check the values, current
  context, public reads and generation sequence.

A successful baseline run means the behavior matches the release,
including the known B1 error. `value_mismatches` gives zero-based indices
relative to the clean reference. A changed baseline returns a nonzero
exit status. A wrong hand label or a broken producer aborts the run.
Keep the frozen expectations separate from future strict-mode tests.

## E04 identity checks

The shared [v1 vectors](../../crates/core/src/derivation/v1.tsv) contain
a label, domain, hexadecimal canonical bytes and expected digest. A dash
marks a malformed fixture. The Rust tests include this file at compile
time. The [Python reader](vectors.py) can decode all fixtures with the
standard library. Install the BLAKE3 binding for the independent encoder
and digest checks. The encoder builds the fixtures again in memory and
compares them with the checked-in file. Tests never update the file.

```bash
uv venv target/reader
uv pip install --python target/reader/bin/python blake3==1.0.8
target/reader/bin/python -m benchmarks.reproducibility.e04 \
  --repeat 30 --out benchmarks/runs/e04.jsonl
```

Use a fresh output file. Each trial runs the compiled core tests and
the independent Python implementation in a new directory. The driver
changes the time zone, Python hash seed and Rust test thread count.
The [identity workflow](../../.github/workflows/identity.yml) repeats this
test on four platforms. Transfer of exported locks requires the future
export implementation.

### Canonical value format v1

Each root starts with hexadecimal `45 4c 01`. One tag byte precedes each
value. Lengths and counts use unsigned little-endian 32-bit integers.
The root has depth zero. A value at depth 65 is invalid.

| Tag | Payload |
| --- | --- |
| 0, 1, 2 | Null, false, true. No payload |
| 3, 4 | Signed or unsigned little-endian 64-bit integer |
| 5 | Finite IEEE 754 binary64 in little-endian order. Retain signed zero |
| 6, 7 | Byte length and raw bytes or unchanged UTF-8 text |
| 8 | Count and items in array order |
| 9 | Count and pairs. Each key has a byte length and UTF-8 bytes. Sort by raw key bytes. Reject duplicate keys |
| 10 | Count and distinct items sorted by complete encoded item bytes |

Nested values omit the header. The reader rejects trailing bytes, invalid
UTF-8, unsorted maps and noncanonical sets. In Rust, use `Value::map`
before any conversion that could discard duplicate keys. A JSON adapter
must check numbers before it can round them. No raw JSON import is part
of this codec.

Use BLAKE3 derive-key mode with context `elench derivation <domain> v1`.
The domains are `value`, `spec`, `build`, `record`, `revision` and `lock`.
Hash the complete typed body, including the header. The [Rust types](../../crates/core/src/derivation.rs)
specify field order. The Python fixture constructs the same chain from
a price of 100 to a rendered total of 200. The lock fixture tests the
identity of a body only. It has no portable export schema yet.

A build uses a set of material reads. Assign positions to reads that
observe order or multiplicity. A record also includes the origin and
observed revision, node or producer record. For a transaction that changes
both producer and consumer, identify the producer first. Reference its
node or record in the consumer. Compute the new revision last. A read
of provenance requires the producer record in the build key.

## Strict local runs for PR 03 and PR 04

See [the stage comparison](results-pr03-pr04.md) and the
[compact samples](../results/strict-local.json). Use a separate checkout
and release build for each stage. Use the baseline packages for B1 to B3
at 0.2.0, the storage-only build at `a2de573` for `strict-store` and
the PR 04 build for `strict`. The storage-only mode accepts unversioned
callbacks only at the intermediate revision. The package versions stay
at 0.2.0 until release. Record the Git revision with the run.

For each checkout build the native programs and install the Python
package in a dedicated environment with `maturin develop --release --uv`.
Run from the repository root. Replace the mode and destination for each
stage. Use a fresh output directory.

```bash
cargo build --release --locked -p elench-mcp
cargo build --release --locked -p elench-runtime --example local_scale
PY=crates/py-bridge/.venv/bin/python
MODE=strict
DST=benchmarks/runs/s34-strict
"$PY" -m benchmarks.reproducibility run --repeat 30 --mode "$MODE" \
  --mcp target/release/elench-mcp --out "$DST/code"
"$PY" -m benchmarks.reproducibility run --repeat 30 --mode "$MODE" \
  --mcp target/release/elench-mcp --case B1 --b1-change closure --out "$DST/closure"
export ELENCH_SCALE_STRICT=1
"$PY" -IB benchmarks/local_scale.py --nodes 10000 100000 1000000 --atomic --trials 5 --run s34-strict
"$PY" -IB benchmarks/local_scale.py --nodes 10000 100000 1000000 --atomic --trials 5 --run s34-strict --history
unset ELENCH_SCALE_STRICT
"$PY" -m benchmarks.reproducibility.history --seeds 20 --steps 100
```

Omit the scale environment variable for the baseline. The history module
needs PR 04. It compares every public manifest and output with a fresh
reference after refresh. It checks dirty flags and denied reads before
deferred refresh. Use the failing shape, seed and first failing prefix
to isolate an error.

Collect samples with `python -m benchmarks.reproducibility.stages` and
three run folders in baseline, store and derivation order. Each folder
must contain the code and closure case logs and both scale sample files.
The optional `--strict-cases` argument selects a separate run folder for
the final Python and MCP trials.

## PR 04.1 performance comparison

See the [results and profile](results-pr04-1.md) and
[raw series](../results/derivation-performance.json).

Build the [scale worker](../../crates/runtime/examples/local_scale.rs)
at each revision in the report. Use a separate clean checkout for
each revision. Keep the worker source unchanged. Its bytes identify
the example Rust callbacks. Copy each executable to a different path
under `target/p41/` in the final checkout. Use the stage names
`base`, `encode`, `reader`, `packed`, `paged` and `chunked`.

```bash
cargo build --locked --release -p elench-runtime --example local_scale
```

Run the following commands in the final checkout on macOS or Linux.
Use new output folders. The driver rejects existing folders.

```bash
for stage in base encode reader packed paged chunked; do
  python3 -m benchmarks.reproducibility.performance \
    "target/p41/$stage" "benchmarks/runs/p41-$stage" || exit 1
done
cargo run --locked --release -p elench-runtime --example strict_compare -- \
  target/p41/base target/p41/encode target/p41/reader target/p41/packed \
  target/p41/paged target/p41/chunked
python3 -m benchmarks.reproducibility.performance_report \
  benchmarks/runs/p41-base benchmarks/runs/p41-encode benchmarks/runs/p41-reader \
  benchmarks/runs/p41-packed benchmarks/runs/p41-paged benchmarks/runs/p41-chunked \
  --out target/p41/series.json
```

The harness enables strict mode for every worker. It runs the original
mixed and history operations on separate copies of the same setup.
Each operation group starts a fresh process. The history benchmark
shares only the initial measurement with the mixed benchmark. Sample
arrays retain trial order. A comparison needs five completed trials at
each size. The separate identity check creates disposable 10K stores,
checks them with the current reader and compares their full histories.
Use only trusted binaries.

## PR 05 portable local locks

Use the revisions and binary names in the [PR 05 report](results-pr05.md).
Build each revision in a separate checkout with a separate Cargo target
directory. Use the same toolchain and the same machine. In each checkout,
build the old worker. Starting at PR 05.1 also build the portable worker.

```bash
cargo build --release --locked -p elench-runtime --example local_scale
cargo build --release --locked -p elench-runtime --example portable_scale
cargo build --release --locked -p elench-mcp
(cd crates/py-bridge && VIRTUAL_ENV="$PWD/.venv" .venv/bin/maturin develop --release --uv)
```

For each revision, use the two strict case commands above. Put the code
and closure results in `benchmarks/runs/p5-cases-STAGE/` in the final
checkout. Replace STAGE with the binary name. Copy the release
`local_scale` to `target/p5/STAGE` and `portable_scale` to
`target/p5/STAGE-new`. Build the CLI at PR 05.4. Keep the fixture
and worker inputs unchanged. Use the reader environment from E04.

```bash
cargo build --release --locked -p elench-cli
cp target/release/elench target/p5/elench
target/reader/bin/python -m benchmarks.reproducibility.portable_identity
python3 -m benchmarks.reproducibility.portable target/p5 benchmarks/runs/p5-portable
python3 -m benchmarks.reproducibility.portable_control target/p5 benchmarks/runs/p5-control
python3 -m benchmarks.reproducibility.portable_report benchmarks/runs target/p5/results.json
```

Run the measurements in sequence. Use macOS or Linux and Python 3.10 or
later. Do not use Python optimization flags. The workers require a fresh
directory. The control rotates the five stages within each graph size
and uses the original mixed and history trial. The portable comparison
copies the same base store for all producers at each size. It removes
the working copy before the offline checks. The final CLI tests each
producer's bundle with a missing, truncated and changed render object.
The optional report flag `--pilot` also imports the initial, unbalanced
runs from `benchmarks/runs/p5-STAGE`. The tables exclude those runs.

## PR 05.5 portable lock performance

The [performance report](results-pr05-5.md) lists the six revisions.
Use the PR 05 commands and build both scale workers at **every**
revision, including the baseline. Keep `local_scale.rs` unchanged.
Use the stage names `base`, `indexed`, `packed`, `shared`,
`incremental` and `edits`. Put the old and new binaries under
`target/p55/STAGE` and `target/p55/STAGE-new`. Run the strict code
and closure cases in `benchmarks/runs/p55-cases-STAGE` with 30
repetitions each. Use the Python and MCP binaries from that revision.
Do not reuse a build directory for checkouts with older file times.

Use the final checkout for these commands. Complete compilation,
profiling and functional checks before timing. Keep the two timing
commands in sequence.

```bash
cargo build --release --locked -p elench-cli
cp target/release/elench target/p55/elench
cargo run --release --locked -p elench-runtime --example strict_compare -- \
  target/p55/base target/p55/indexed target/p55/packed target/p55/shared \
  target/p55/incremental target/p55/edits
python3 -m benchmarks.reproducibility.portable target/p55 benchmarks/runs/p55-portable --performance
python3 -m benchmarks.reproducibility.portable_control target/p55 benchmarks/runs/p55-control --performance
python3 -m benchmarks.reproducibility.portable_report benchmarks/runs target/p55/results.json --performance
```

Use the same five repetitions and three sizes as in PR 05. Rotate the
starting stage each round. Each stage occurs in five of six positions
at each size. For the last three stages, an additional process starts
with a new copy of the same graph. It saves A in a new archive, edits
one price, saves B, repeats B and reopens the archive. The exported
pack and manifest must match B byte for byte. The archive timings
exclude opening the graph, opening the archive and applying the edit.
Archive RSS includes the entire process.

For a separate macOS profile, set `ELENCH_SCALE_STRICT=1`. Create
a new folder. Run the old worker with `FOLDER/graph.redb N setup --atomic`
and copy the file to `FOLDER/edits.redb`. Sample the portable worker
with `FOLDER N capture` and the old worker with
`FOLDER/edits.redb N edits --atomic`. Use
`/usr/bin/sample PID 35 1 -file PROFILE` after starting each process.
Keep the original worker output. The profiler can miss the start or
all of a short operation. Use unsampled runs for the timing tables.

## PR 06 selection and rendering

Use the four revisions in the [report](results-pr06.md). Follow the
PR 05.5 build and strict case procedure with directory `target/p6`,
prefix `p6-` and worker names `base`, `solver`, `render`, `rebuild`.
Use the MCP and Python release builds from each revision for the 30
repeats per case. Keep these outputs in `p6-cases-STAGE/code` and
`p6-cases-STAGE/closure`. The second command uses only
`--case B1 --b1-change closure`. Keep the source for `local_scale.rs`
identical at every stage. It supplies the implementation ID.

In each checkout, also build the `selection_scale` release example.
Copy it to `target/p6/STAGE-select` in the measurement checkout. For
the baseline only, put the following worker in the baseline checkout
before compiling. Run this command from its root. The worker uses
the original API and supports only `off`.

```bash
git show eea1903:crates/runtime/examples/selection_scale.rs |
  awk '/let \(context, trace\) = match/ {skip=1; print "    let context = engine.build_context_lock().unwrap();"}
       /let count = context/ {skip=0}
       /if let Some\(t\) = trace/ {skip=1}
       /assert_eq!\(count,/ {skip=0}
       !skip' > crates/runtime/examples/selection_scale.rs
```

Run the following commands from the measurement checkout. Use a clean
worker directory with no old databases. Build the final CLI and copy
it to `target/p6/elench`. The additional example modes in the report
commit run only after the four-stage comparison.

```bash
cargo test -p elench-solver e05_enumerate -- --nocapture
cargo test -p elench-runtime engine::tests::selection -- --nocapture >target/p6/ctest.log
cargo test --release -p elench-runtime engine::tests::selection -- --nocapture >target/p6/release-e05.log
python3 -m benchmarks.reproducibility.portable target/p6 benchmarks/runs/p6-portable --selection
python3 -m benchmarks.reproducibility.portable_control target/p6 benchmarks/runs/p6-control --selection
python3 -m benchmarks.reproducibility.selection target/p6 benchmarks/runs/p6-selection
cargo build --locked --release -p elench-runtime --example selection_scale
cp target/release/examples/selection_scale target/p6/repeat-select
python3 -m benchmarks.reproducibility.selection target/p6 benchmarks/runs/p6-selection --snapshots
python3 -m benchmarks.reproducibility.selection_report benchmarks/runs target/p6 target/p6/results.json
```

Run one command at a time. The selection worker keeps three strict
fixtures in `target/p6`. Each process opens one file and registers
the two callback definitions. Timings use the Rust clock inside the
process. The driver reads peak RSS from `wait4`. A 120 s limit applies
to the entire process. A timeout stays in the raw data and blocks
the comparison report. The report checks solver-independent byte
digests, the two offline scopes, the portable inventories and the
debug and release results. The full snapshot repeat excludes execution
of local callbacks. The separate 10K transfer includes those callbacks.

## PR 06.5 scalable selection locks

See the [six revisions and results](results-pr06-5.md). Use a separate
checkout and target directory for each revision. Use the PR 06 build
commands with the names `base`, `compact`, `pages`, `stream`, `decision`
and `archive`. The examples are present at every revision. Save the
release examples in the measurement checkout as `target/p65/STAGE`
for `local_scale`, `target/p65/STAGE-new` for `portable_scale` and
`target/p65/STAGE-select` for `selection_scale`. Copy the final CLI
to `target/p65/elench`. Collect strict cases under
`benchmarks/runs/p65-cases-STAGE/{code,closure}`. Follow the PR 06
instructions for 30 repeats of each case with the release Python and
MCP builds for that stage.

Before timing, run a separate baseline profile on macOS. For each
size N, set `ELENCH_SCALE_STRICT=1` and create a separate fixture with
`target/p65/base FILE N setup --atomic`. Start the baseline selection
worker with `target/p65/base-select FILE N MODE`. Use `export` at 10K
and `limit` at 100K and 1M. Sample that process with
`/usr/bin/sample PID 60 1 -file target/p65/N.sample`. Use the actual
node count for N. The report counts matching symbol frames in the
sample tree. The release compiler can inline functions. The counts
are specific to the sampled build. Exclude these runs from timings.

Use the last revision for the test logs. Run these commands in
sequence, with no other builds or benchmark processes.

```bash
cargo test -p elench-solver e05_enumerate -- --nocapture
cargo test -p elench-runtime engine::tests::selection -- --nocapture >target/p65/debug.log
cargo test --release -p elench-runtime engine::tests::selection -- --nocapture >target/p65/release.log
python3 -m benchmarks.reproducibility.portable target/p65 benchmarks/runs/p65-portable --scalable
python3 -m benchmarks.reproducibility.portable_control target/p65 benchmarks/runs/p65-control --scalable
python3 -m benchmarks.reproducibility.scalable target/p65 benchmarks/runs/p65-selection
python3 -m benchmarks.reproducibility.scalable target/p65 benchmarks/runs/p65-selection --paired
python3 -m benchmarks.reproducibility.scalable_report benchmarks/runs target/p65 target/p65/results.json
```

Start with new output directories. The selection driver creates
`target/p65/N.redb` if it is absent. Use only the original strict PR 06
fixtures. The driver opens the original file for read operations and
uses disposable copies for transfer and archive tests. On macOS put
the files and the temporary directory on the same APFS volume for
`cp -c`. On Linux the driver uses a file copy. Both operations are
outside the timed region. Use `--resume` with the same binaries and
unchanged fixtures after an interrupted selection series. Completed
trials are checked before the next trial. A timeout or a failed check
blocks the report.

## PR 07 offline model and tool replay

See the [report](results-pr07.md) and the [Rust guide](../../crates/runtime/OFFLINE.md).
Use the same release builds and strict cases as for PR 06.5.
Use the four revisions in the report with the worker names
`base`, `observe`, `task` and `rules`. Put the binaries under
`target/p7`. The output for each strict suite goes in
`benchmarks/runs/p7-cases-STAGE/{code,closure}`. For the three builds
after the baseline, also copy the current `replay_scale.rs` into
the checkout's runtime examples. Build that example in release mode
and save the binary as `target/p7/STAGE-calls`. Build each revision
with a separate target or force a full rebuild of changed sources.

Use the two release builds of `replay_dune` from the task and rules
stages. Pass `benchmarks/reproducibility/agent-edges.json` as the
first argument. Supply `benchmarks/drm_gen.jsonl` on standard input.
Save the two outputs in `target/p7/dune.jsonl` and
`target/p7/dune-final.jsonl`, respectively. The edge fixture contains
only the scenario IDs and ordered input labels from the
`elench-agent-manifest` rows of the prior generated run.
No provider key or paid cache is needed.

Run the following commands in order. Use the same strict scale files
as in PR 06.5 or leave the three files absent for a new setup.
Do not run compilations in parallel with timing measurements.

```bash
cargo test -p elench-runtime e08_ -- --nocapture >target/p7/e08.log
cargo test --release -p elench-runtime -- e06_ e07_ e08_ engine::tests::selection --nocapture >target/p7/release.log
python3 -m benchmarks.reproducibility.portable target/p7 benchmarks/runs/p7-portable --receipts
python3 -m benchmarks.reproducibility.portable_control target/p7 benchmarks/runs/p7-control --receipts
python3 -m benchmarks.reproducibility.scalable target/p7 benchmarks/runs/p7-selection --receipts
python3 -m benchmarks.reproducibility.receipts target/p7 benchmarks/runs/p7-calls
python3 -m benchmarks.reproducibility.receipts target/p7 benchmarks/runs/p7-calls --paired
python3 -m benchmarks.reproducibility.receipts target/p7 benchmarks/runs/p7-calls --memory
python3 -m benchmarks.reproducibility.receipt_report benchmarks/runs target/p7 target/p7/results.json
```

To test offline isolation on macOS, run the compiled runtime test
executable under `sandbox-exec -p '(version 1)(allow default)(deny network*)'`
with the filters `e06_ e07_ e08_`. Use the same restriction for the
DUNE worker and for the two processes in the Rust guide. The workspace
tests that operate a local HTTP server run separately.

## Candidate checks

See the [candidate report](results-pr09.md) and
[interface guide](../../docs/release-candidate.md). Use Python 3.13 and
a clean checkout. Set `OLD_PYTHON` to an interpreter with the published
0.2.0 wheel and `OLD_MCP` to the published 0.2.0 executable. Set
`READER` to a Python interpreter with `blake3==1.0.8` for the independent
reader. Install maturin in the build environment. Keep the release
interpreter separate from an editable installation.

```bash
D=target/rc/verified
mkdir -p "$D/dist" target/rc/v020
git archive v0.2.0 Cargo.toml Cargo.lock crates README.md | tar -x -C target/rc/v020
CARGO_TARGET_DIR="$PWD/target/rc/released" cargo build --locked --release --manifest-path target/rc/v020/Cargo.toml -p elench-runtime --example local_scale
cargo build --release --locked -p elench-cli -p elench-mcp
cargo build --release --locked -p elench-runtime --example offline_replay --example local_scale --example portable_scale --example selection_scale
cp target/release/elench target/release/elench-mcp crates/py-bridge/tools/elench_mcp.py "$D/dist/"
maturin build --release --locked --manifest-path crates/py-bridge/Cargo.toml --out "$D/dist"
uv venv "$D/venv"
P="$D/venv/bin/python"
uv pip install --python "$P" "$D"/dist/*.whl
(cd "$D/dist" && shasum -a 256 * > ../SHA256SUMS)
"$P" -m benchmarks.reproducibility.interfaces "$D/dist" check "$D/order"
"$P" -m benchmarks.reproducibility.interfaces "$D/dist" repeat "$D/exchanges.jsonl"
"$P" -m benchmarks.reproducibility.candidate "$D/dist" "$OLD_PYTHON" "$OLD_MCP" target/release/examples/offline_replay
"$P" -m benchmarks.reproducibility.history
"$READER" -m benchmarks.reproducibility.e04 --out "$D/e04.jsonl"
"$READER" -m benchmarks.reproducibility.portable_identity
cargo test --locked -p elench-store interrupted_publication
```

Use new result paths for each run. `interfaces` creates only synthetic
orders. Its producer scripts use MCP over stdio. Its consumer checks both
portable directories without an original store or cache. The manual
`Derivation identities` workflow builds packages once per platform and
uses separate jobs for all 16 ordered exchanges. It publishes no packages.

```bash
"$OLD_PYTHON" -m benchmarks.reproducibility run --mode baseline --mcp "$OLD_MCP" --repeat 30 --out target/rc/base-code
"$OLD_PYTHON" -m benchmarks.reproducibility run --mode baseline --mcp "$OLD_MCP" --repeat 30 --case B1 --b1-change closure --out target/rc/base-closure
"$P" -m benchmarks.reproducibility run --mode strict --version 0.3.0-rc.1 --mcp "$D/dist/elench-mcp" --repeat 30 --out "$D/code"
"$P" -m benchmarks.reproducibility run --mode strict --version 0.3.0-rc.1 --mcp "$D/dist/elench-mcp" --repeat 30 --case B1 --b1-change closure --out "$D/closure"
```

Run E11 on macOS or Linux with no concurrent builds. Use an idle machine.
The driver keeps the original samples and can resume a run with the
same worker digests. Use a new directory for each binary change. The
summary requires all 60 files. Each metric is a triple in the order
median, minimum and maximum. Times use milliseconds and process peaks
use MiB. The JSON samples retain exact counts and individual operations.

```bash
python3 -m benchmarks.reproducibility.rc_cost target/rc/released/release/examples/local_scale target/release "$D/cost"
python3 -m benchmarks.reproducibility.rc_report "$D/cost" "$D/after.json"
python3 -m benchmarks.reproducibility.rc_pairs target/rc/released/release/examples/local_scale target/release "$D/pairs.json" --original
python3 -m benchmarks.reproducibility.rc_pairs target/rc/released/release/examples/local_scale target/release "$D/rewritten.json"
```

### Local macOS participant

When no macOS ARM64 runner is available, run the same candidate checks
on a macOS ARM64 host. The following input accepts only the two packed
synthetic orders that match the checked-in fixture byte for byte. It
cannot transfer a source store or an arbitrary package.

```bash
"$P" -m benchmarks.reproducibility.exchange send "$D/order" > "$D/input.json"
gh workflow run identity.yml --ref reproducible-derivations --json < "$D/input.json"
```

The manual run then covers twelve ordered pairs on the three hosted
consumers. Download only the three `order-*` artifacts to a new directory.
Use the same macOS build to test all four sources with networking disabled.
Record the local results separately. A green workflow in this mode covers
only the twelve hosted pairs.

```bash
gh run download "$RUN" --pattern 'order-*' --dir "$D/incoming"
for source in "$D/order" "$D"/incoming/order-*; do
    sandbox-exec -p '(version 1)(allow default)(deny network*)' "$PWD/$P" -m benchmarks.reproducibility.interfaces "$D/dist" consume "$source" || exit 1
done
```
