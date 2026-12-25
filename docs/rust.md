# Rust guide

Use the published runtime in an application. The Rust crate name has
an underscore in source code and a hyphen in Cargo commands.

```bash
cargo add elench-runtime@0.4.2 serde_json@1
```

## Track a calculation


The runtime accepts records as ordered maps. Applications can use the
same read scopes without Python. A batch can contain nested scopes.
`finish` adds the inner output as a dependency of its parent.
Commit the batch only after all calculations succeed.

```rust
use elench_runtime::local::{Key, LocalEngine, LocalError, Records};
use serde_json::json;

fn main() -> Result<(), LocalError> {
    let mut engine = LocalEngine::open("local.redb")?;
    let records: Records = serde_json::from_value(json!({"A": {"price": 100}}))?;
    engine.ingest_document("orders", records)?;
    let key = Key::output("price", Some("A"));
    let mut batch = engine.batch();
    if batch.output(&key)?.is_none() {
        batch.begin(key.clone())?;
        let price = batch.field("orders", "A", "price")?.unwrap_or(json!(0));
        batch.finish(price)?;
    }
    engine.commit(batch)?;
    assert_eq!(engine.get(&key)?, Some(json!(100)));
    let edits: Records = serde_json::from_value(json!({"A": {"price": 120}}))?;
    let report = engine.patch_many_and_recompute("orders", edits, |batch, output| {
        assert_eq!(output, &key);
        Ok(batch.field("orders", "A", "price")?.unwrap_or(json!(0)))
    })?;
    assert_eq!(report.processed, [key.clone()]);
    assert_eq!(engine.get(&key)?, Some(json!(120)));
    Ok(())
}
```

## Refresh a batch

Use `patch_and_recompute` for one record. Both atomic methods open the
read scope for each calculation. Read inputs from the batch and return
the value or an error. For previously committed edits, pass the same
callback to `engine.recompute_dirty(calculate)`.

To control the loop, call `prepare_patch` or `batch`. Call
`batch.next_recompute()?` until it returns `None`. For `Some((key, true))`,
read inputs and call `batch.finish(value)?` in the open scope. For
`Some((_, false))`, continue to the next item. Commit the batch once.
The engine rejects an incomplete refresh. On any error, drop the batch.

## Memory and transactions

A batch belongs to the state from which it started. A write or rollback
makes outstanding batches stale. Drop a batch to discard it. The engine
reconstructs the current index when it loads the full graph.
It keeps the graph in memory. A batch shares pages with the original
graph and the current record index. The first write copies the page
directory and affected pages. A graph page holds up to 64 nodes, their
links and separate bit masks for dirty and superseded nodes. Incoming
and outgoing edges share four slots per node. Larger lists can grow
independently. A page copy shares those lists and the node payloads
until they change. Opening a generation moves the decoded nodes into
the graph. The ordered indexes split full pages before insertion. Each
page holds up to 128 entries. Changes to
a shared input with many readers can still touch most graph pages.
The current index uses three string pools. One holds document and
function names, one holds record IDs and function arguments, and one
holds field names. Each distinct string in a pool gets a 32-bit symbol.
The index stores those symbols in its keys. Looking up an unknown key
does not add strings. A batch shares the original pools until it adds
a string. A discarded batch cannot extend its parent.

Symbols are private to one state. Opening or rolling back a generation
rebuilds them from the current nodes. Their numbers can change. The
public API, payloads, hashes, reports and stored snapshots use the
original strings. The pools do not change text in facts, calculations
or source tags. A workload with few repeated keys can get less benefit
because the pools need their own indexes.
This mode does not infer relations from arbitrary prose or monitor files
for changes.


## Run the complete example

[The standalone Rust project](../examples/rust/src/main.rs) calculates
a subtotal, closes the store, opens it lazily and updates a price.
Run it from the repository root.

```bash
cargo run --locked --manifest-path examples/rust/Cargo.toml
```

The output is `Subtotal 200 -> 220`. The program checks that the small
edit did not load the full graph. See [the runtime API](https://docs.rs/elench-runtime/0.4.2/elench_runtime/local/).
