# Portable local contexts

`elench dashboard` shows a memory in a web page on your computer. See
[the dashboard](https://github.com/esshka/elench/blob/main/docs/dashboard.md).
Version 0.4.1 does not have it. The other commands use portable contexts.

Install the CLI with `cargo install --locked elench-cli --version 0.4.1`.
The binary is `elench`. To build it from source and test a saved order,
run the example from the repository root at tag `v0.4.1`.

```sh
cargo build --release --locked -p elench-cli
BIN=target/release/elench
ORDER=crates/cli/tests/order-v1
ID=aa6072397604a1f662baaf2a5376a652a7b23806b7de9e0edcfd41b3b3707ce6
"$BIN" lock verify "$ORDER" --expect "$ID"
"$BIN" lock replay "$ORDER" --expect "$ID" > saved.json
"$BIN" lock rebuild "$ORDER" --expect "$ID" > rebuilt.json
cmp saved.json rebuilt.json
```

The order has a price of 100. The saved formula multiplies it by 2.
The selected output is 200. Replay returns the exact JSON bytes.
Rebuild evaluates the formula in a fresh temporary store. It checks
each output ID and the direct reads before it compares the final bytes.
The two commands use the recorded selection and logical timestamps.
They do not repeat the solver decision.

## Export a selection

Use a closed strict local store with saved formulas. The parent directory
must exist. Each destination directory must be new. Copy the entire
directory to transfer a lock. Protect it like the original data.
It includes input values, absence records, private definition guards
and saved expressions. A digest does not remove sensitive information.

```sh
KEYS='[{"kind":"output","name":"total","arg":null}]'
"$BIN" lock create --store orders.redb --out before --select "$KEYS"
# Change the saved formula through the local engine. Close the file.
"$BIN" lock create --store orders.redb --out after --select "$KEYS"
"$BIN" lock diff before after
"$BIN" lock check-current before --store orders.redb
"$BIN" lock check-current after --store orders.redb
```

Omit `--select` for the local solver result. An explicit list preserves
the order of the keys. It exports the transitive inputs and excludes
unrelated nodes. For an explicit selection Elench reads the saved value, adjacency and
record indexes. A missing index, dirty input or large walk can require
full graph recovery. The solver path needs the full graph.

Use a lock ID from a trusted channel with `--expect`. Without it the
reader checks internal consistency only. It cannot authenticate the
producer or establish that a statement is true. Use a stable directory
that other processes cannot modify during the check.

The CLI accepts a directory or its `context.lock` file for input.
Success has status 0. A current check that detects changes returns
status 1 and a comparison on stdout. An operation that cannot finish
returns status 2 with a JSON report on stderr. Inspect the status
field for incomplete data, an invalid package, an unsupported operation
or a mismatch. No operation contacts a provider.

## Share objects between versions

Use a separate local archive file for repeated captures. Save the
returned ID. Keep the source and archive paths separate.

```sh
"$BIN" lock save --store orders.redb --archive history.redb --select "$KEYS"
# Set ID to the returned lock ID.
"$BIN" lock export --archive history.redb --expect "$ID" --out transfer
"$BIN" lock verify transfer --expect "$ID"
```

The archive stores each distinct object once. The `added` result
counts new object payloads only. It excludes manifests, database
pages and filesystem overhead. One transaction commits all new objects
and the lock. There is no automatic removal of old objects. Export
writes a complete standalone copy. No reader searches a nearby archive
when a portable bundle is incomplete.

For repeated saves in one process, keep a `LockArchive` open in
Python or use `elench_runtime::local::portable::SharedLocks` in Rust.
The last verified selection can supply unchanged executions for up
to 4,096 nodes and 8 MiB of object payload. Each save resolves the
current dependencies and record IDs and validates the complete package.
An equal value alone cannot establish unchanged evidence. A new
process still uses the shared objects on disk.

## Python callbacks

Use `elench-py==0.4.1` for callbacks. For capture and
current checks, register the current definitions on the source engine.
For an old rebuild, register the approved historical definitions on a
separate engine. Check the expected ID before you allow callbacks to run.
Only use trusted functions and data. The engine does not isolate
callback side effects or detect all dynamic inputs.

```python
from elench import Engine, LocalEngine, LockArchive

def register(db, multiplier):
    @db.derived(version="1")
    def total(ctx):
        return ctx.record("orders", "A").price * multiplier
    return total

with Engine.local("source.redb", strict=True) as db:
    total = register(db, 2)
    db.sync_definitions()
    db.ingest("orders", [{"id": "A", "price": 100}])
    assert total() == 200
    lock = db.capture_context("old", keys=[{"kind": "output", "name": "total"}])

    with LockArchive("locks.redb") as history:
        keys = [{"kind": "output", "name": "total"}]
        a = db.save_context(history, keys=keys)
        assert a["id"] == lock
        db.patch("orders", "A", {"price": 101}, recompute=True)
        b = db.save_context(history, keys=keys)
        assert b["id"] != lock
        assert db.save_context(history, keys=keys)["added"]["objects"] == 0
        history.export(lock, "transfer-old")

saved = LocalEngine.replay("transfer-old", expect=lock)
with Engine.local("registry.redb", strict=True) as registry:
    register(registry, 2)
    assert registry.rebuild("old", expect=lock) == saved
```

A missing or different callback blocks a rebuild. Replay still works
without Python code from the producer. The CLI supports verification
and replay of callback locks. Use the application registry for callback
rebuilds and for stores that need registered definitions.

## Format and limits

The outer manifest contains the ID and its body. Hash the body as
a typed map with the v1 derivation lock domain. JSON integers use
signed 64-bit encoding when possible. The remaining positive integers
use unsigned 64-bit encoding. The inventory maps each lowercase hex
digest to a kind and byte length. The blob digest uses BLAKE3 derive-key
mode with context `elench portable blob v1`. New exports use one
`objects.pack` file. Its first four bytes are ASCII `ELP1`. The
object bytes follow in ascending digest order with no padding. The
manifest gives each length. The reader rejects extra bytes, missing
objects and mixed layouts. Earlier loose bundles with paths of the
form `objects/<digest>` stay readable. Use the current reader for
packed exports. Packing leaves the v1 lock ID unchanged.
Nodes and the local render use compact JSON.
Specs, builds and execution records use EL1 canonical bytes.

The revision and registry digests identify the source view. The package
does not contain all other versions of the graph. Previous execution
IDs on reuse and equal-value records are historical references only.
Verification checks the included direct evidence and the recorded
selection. It makes no claim about omitted history, model calls or
solver traces. Updating an unrelated field can change the generation
in rendered JSON while an explicit selection remains current.

The reader limits the manifest to 16 MiB, each blob to 32 MiB, the
inventory to 65,536 objects and required bytes to 256 MiB, including
repeated references during validation. The EL1 nesting limit is 64.
A new bundle is independent. An unchanged blob keeps its address.
Separate export directories each store a copy of the bytes.

## Repeat the selection

Use the following commands with a closed strict store that contains
local formulas. The trace includes the **entire graph** at the source
revision. This includes private inputs, earlier nodes, and nodes that
the solver did not select. The same package supports both scopes. Keep
the directory and the output from `inspect` private. Use a new directory
for each capture. Save the returned ID in a trusted location.

```sh
"$BIN" lock create --trace --store orders.redb --out selection
# Set ID to the ID from the preceding command.
"$BIN" lock verify --trace selection --expect "$ID"
"$BIN" lock inspect --trace selection --expect "$ID" > trace.json
"$BIN" lock replay --trace selection --expect "$ID" > recorded.json
"$BIN" lock rebuild --scope decision selection --expect "$ID" > decision.json
"$BIN" lock rebuild --scope full selection --expect "$ID" > full.json
cmp recorded.json decision.json
cmp recorded.json full.json
```

Use `--trace` for the local all-current solver. It cannot be combined
with `--select`. Use the PR 05 commands for explicit keys, archives,
diffs or current checks. Existing locks have no solver trace.

| Operation | Evidence checked or reproduced |
| --- | --- |
| Verify | Check the ID, pack, graph, recorded candidates, feasibility, pruning, budget steps and byte ranges. For local input also verify the selected build records. |
| Inspect | Show the verified request, ranking if present, constraints, solver events, renderer and ordered spans. |
| Replay | Return the verified bytes. Verification does not establish optimality. |
| Decision | Run MaxSAT again on the frozen candidates and costs. Require the same solver trace, selected IDs, spans and bytes. |
| Full | For local packages, rebuild selected calculations from their recorded inputs. Recreate the candidate set from the graph and repeat selection and rendering. |

A tie means another set of positive-weight nodes had the same score
before the greedy token budget pass. A different set fails the rebuild
even at equal score. The budget pass has no global optimality guarantee.
Each span uses UTF-8 byte offsets with an exclusive end. A local span
covers one public JSON node. A model span covers the node text. The
solver can also select private guards that have no public span.

In Rust, use `LocalEngine::capture_selection` with a strict store or
`Engine::trace_context(request).await` and `Selection::save_model`.
Open either package with `elench_runtime::selection::open`. Use
`Bundle::rebuild_with` for callbacks. The caller must supply trusted
evaluators for the exact saved definitions. The CLI cannot supply them.
Use `Selection::reselect` for the solver and renderer alone in memory.

A full model selection runs BM25, applies the recorded routing scores
and repeats ranking. Custom or hybrid retrieval supports decision
rebuild only. No offline command calls a model or a tool. The package
shows the context prepared for an application. It cannot prove that
the application received it or reproduce an answer from a model.

## Large selections and decision packages

New strict local exports use `elench.selection.pages.v1`. The two files
are `context.lock` and `objects.pack`. The ELS1 pack contains compressed
pages in stream order. Each page has a digest and a stored length.
The reader checks those values before decompression. It checks the
total decoded length, canonical encoding, graph and recorded choice.
It reconstructs each selected build from the recorded inputs, checks
its record ID and retains the definition needed for a full rebuild.

The page limit is 1 MiB before compression. The reader accepts up to
32,768 pages, 2 GiB of decoded payload, 32 MiB per node text and
16 MiB of manifest data. The graph, decision and verified evidence
still use memory. These limits do not bound total process memory.
Earlier `elench.selection.v1` and `elench.selection.compact.v1` packages
stay readable. Full model exports still use the original ELP1 format
and its 256 MiB limit.

When only the solver decision matters, create a smaller package.

```sh
"$BIN" lock create --trace --scope decision --store orders.redb --out choice
# Set ID to the ID of the new decision package.
"$BIN" lock verify --trace choice --expect "$ID"
"$BIN" lock rebuild --scope decision choice --expect "$ID" > selected.json
```

Use `LocalEngine::capture_decision` or `Selection::save_decision` in Rust.
This format keeps the candidate nodes, constraint endpoints, required
inputs and rule evidence. It omits executable build records. The
reader derives the selected IDs from their recorded dispositions and
restores incident edges from the graph. `verify` reports
`decision_only: true`. Full rebuild is unavailable. Candidate text,
private guards, queries and other sensitive fields can still occur in
the package. Keep it private. A local solver considers all current keys.

## Share pages across selections

Save complete strict local traces to one archive. Use the same file
for multiple versions. Keep it separate from the source store.

```sh
"$BIN" lock save --trace --store orders.redb --archive traces.redb
# Set ID to the returned ID.
"$BIN" lock export --trace --archive traces.redb --expect "$ID" --out standalone
"$BIN" lock rebuild --scope full standalone --expect "$ID" > restored.json
```

The archive divides compressed pages into smaller parts. One transaction
stores new parts and the manifest. The archive limit is 131,072 parts
per selection. The returned byte count excludes the manifest, indexes
and database overhead. The same parts can occur more than once in a
standalone export. An edit reruns selection and checks current records.
The archive writes only missing parts. Keep a
`elench_runtime::selection::SelectionArchive` open in Rust to reuse an
unchanged revision. The handle checks the registry, revision and stored
parts before reuse. A new CLI process can reuse the stored parts but
must repeat selection. Export needs no source store. A receiver needs
only the exported directory and a trusted ID.

## Inspect a lock and repeat a task

Use the same closed strict formula store as in the export example.
A dirty path follows pending calculations. A comparison with an earlier
lock identifies the first changed dependency in the recorded graph.

```sh
"$BIN" why total --lock after --before before
"$BIN" why-dirty total --store orders.redb
"$BIN" redact before > summary.json
"$BIN" diff --trace first-selection next-selection
```

The summary contains counts and a separate ID. It cannot authenticate
or reproduce a source. Keep the full package private. To retrieve a
private lock saved by a strict MCP server, close the server and use
`elench lock export --store orders.redb --expect ID --out NEW_DIR`.

A task needs its execution receipt and the lock that it references.
Supply the trusted execution ID for each package. The following commands
use local files only.

```sh
"$BIN" receipt replay run-a "$FIRST_ID"
"$BIN" receipt diff run-a "$FIRST_ID" run-b "$SECOND_ID"
```

A recorded task failure returns status `recorded_failure` and exit code 1.
An invalid package gives exit code 2. The comparison reports whether
the observations and tool outcomes changed. It sends no request to a model
or external tool.
