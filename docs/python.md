# Python guide

Use Python callbacks for calculations that belong to your application.
Elench keeps the results and records each direct input. The
[installation guide](getting-started.md#python) has a first example.

In 0.3.0 a [strict store](reproducible.md) can detect changes to a
registered calculation and save its inputs. See [inspection and replay](release-candidate.md#use-python)
for the Python APIs. The first example uses compatibility mode.

## Calculate an order

A callback receives a read context and an optional string argument.
The function name and the argument identify the output. Read other
outputs through the context so each function has its own manifest.

```python
import elench

with elench.Engine.local("orders.redb") as db:
    db.ingest("orders", [{"id": "A", "price": 100, "units": 2, "fee": 5}])

    @db.derived
    def subtotal(ctx, item):
        row = ctx.record("orders", item)
        return row.price * row.units

    @db.derived
    def bill(ctx, item):
        return ctx.output("subtotal", item) + ctx.record("orders", item).fee

    assert bill("A") == 205
    change = db.patch("orders", "A", {"fee": 10}, recompute=True)
    assert [k["name"] for k in change["processed"]] == ["bill"]
    assert db.get("bill", "A") == 210
```

## Reopen the store

Run this block after the first one in the same directory.

```python
import elench

with elench.Engine.local("orders.redb") as db:
    assert db.get("bill", "A") == 210
    assert len(db.manifest("bill", "A")) == 2
    assert not db.is_loaded()
```

Register the same functions again before a refresh. A function change
alone does not invalidate stored results. If the calculation changes,
use new output names for it and for consumers that need a new value.
The MCP server can retain its own [saved formulas](local-mcp.md#formulas).

## Choose an operation

| Method | Use |
| --- | --- |
| `ingest`, `ingest_many`, `ingest_document` | Replace full snapshots. An omitted record or field is removed. |
| `patch`, `patch_many` | Edit fields of existing records. Use `recompute=True` to refresh in the same commit. |
| `field`, `keys` | Inspect a stored field or the sorted record IDs. |
| `get`, `compute` | Read a clean result or run the registered function when needed. |
| `manifest`, `dirty_derived` | Inspect direct reads or pending outputs. |
| `recompute_dirty` | Refresh pending outputs together. |
| `build_context_lock` | Inspect selected current data. |
| `head_generation`, `rollback` | Save a revision number or restore that revision. |
| `is_loaded`, `load`, `close` | Check full graph recovery, force recovery or release the file. |

## Read context

Use `ctx.record(doc, id)` inside the function. Read a field by name
or use `row.get("discount", 0)`. Even an absent field becomes a
dependency. Use `ctx.keys(doc)` to track membership. Use
`ctx.output(name, arg)` for calculated inputs. Keep the context inside
the callback. See [calculation rules](local.md#calculate-and-refresh)
and [model clients](model-mode.md#python-clients).
