# Portable local contexts

These commands need the development build. Version 0.2.0 does not
include the CLI. Run the example from the repository root.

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
unrelated nodes. Capture opens the full graph. Do not assume that a
small selection bounds the cost of opening a large store.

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

## Python callbacks

Use the Python development package for callbacks. For capture and
current checks, register the current definitions on the source engine.
For an old rebuild, register the approved historical definitions on a
separate engine. Check the expected ID before you allow callbacks to run.
Only use trusted functions and data. The engine does not isolate
callback side effects or detect all dynamic inputs.

```python
from elench import Engine, LocalEngine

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

saved = LocalEngine.replay("old", expect=lock)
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
mode with context `elench portable blob v1`. The object path is
`objects/<digest>`. Nodes and the local render use compact JSON.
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
