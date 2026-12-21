# Reproducible calculations

**Development preview from main.** The published 0.2.0 packages support
local updates and rollback. Build the development version to record
calculation identities, transfer a context or replay a task.

An order costs 100 per unit. A function multiplies that price by two.
Later, a developer changes the multiplier to three. The order has not
changed, but the old total of 200 is no longer current. A strict store
records which definition produced the result. It blocks a current read
until the application synchronizes the new definition.

## Choose what to record

| Question | Evidence | Where to start |
| --- | --- | --- |
| Which calculation produced this value? | Definition, direct inputs and execution record | Strict local store below |
| Can another machine recover the same output? | Selected values and their inputs | [Portable context](context-lock.md) |
| Why did these nodes reach the application? | Candidates, constraints, solver decision and exact bytes | [Selection trace](context-lock.md#repeat-the-solver-decision) |
| What did the model or tool return? | The saved context and a separate execution receipt | [Offline replay](offline-replay.md) |

## Build a development checkout

Use Rust 1.90 or later, a C++ compiler and libclang. See
[Build from source](development.md) for the full setup.

```bash
git clone https://github.com/esshka/elench.git
cd elench
cargo build --locked --release -p elench-cli -p elench-mcp
```

For the Python example, use the local bridge from the same checkout.
Start at the repository root with Python 3.10 or later and uv.

```bash
cd crates/py-bridge
uv venv .venv
uv pip install --python .venv/bin/python "maturin>=1.9.4,<2"
VIRTUAL_ENV="$PWD/.venv" .venv/bin/maturin develop --release --uv
cd ../..
```

## Record a calculation

Save the following code as `strict_order.py` in the repository root.
Use a new store and a new export directory for the first run.

```python
from elench import Engine, LocalEngine

with Engine.local("strict-orders.redb", strict=True) as db:
    @db.derived(version="1")
    def total(ctx):
        return ctx.record("orders", "A").price * 2

    db.sync_definitions()
    db.ingest("orders", [{"id": "A", "price": 100}])
    assert total() == 200
    keys = [{"kind": "output", "name": "total"}]
    lock_id = db.capture_context("order-lock", keys=keys)

saved = LocalEngine.replay("order-lock", expect=lock_id)
print(saved["active_nodes"][0]["value"])
```

```bash
crates/py-bridge/.venv/bin/python strict_order.py
```

The example prints `200`. It closes the source store before replay.
Keep the ID in a trusted location. The package contains the selected
output and the evidence for its inputs. To execute the callback again,
register the approved original definition. See the
[callback example](../crates/cli/README.md#python-callbacks).

## Change a definition

Reopen the strict store and register the current callbacks before
reading their outputs. After a change, call `sync_definitions()`, then
`recompute_dirty()` or the required function. Keep historical versions
available if you need to rebuild an earlier result.

Python checks code, defaults, supported captured values and statically
named Python helpers. Declare other configuration and dependency
versions explicitly. Store external inputs as fields. An arbitrary
file read or network request inside a callback can escape tracking.

## Existing stores

Back up a closed 0.2 store. Use
`LocalEngine.convert("old.redb", "new.redb")` with the development
Python bridge and a new destination. Register and synchronize the
definitions in the converted store. Old records do not acquire
historical identities retroactively. Keep the original file.

For local MCP formulas, use the development binary with
`target/release/elench-mcp --local --strict --store formulas.redb`.
Use the [published quick start](getting-started.md) for version 0.2.0.
