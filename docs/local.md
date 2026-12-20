# Local structured memory

Use local mode when your application reads structured data and can run
the code that produces a result. It computes a structural diff on each
new snapshot. It records the fields, collections and prior outputs that
the code read. It uses no model, oracle, API cache or network connection.
Application functions run in the caller's process with its permissions.

## Use an MCP client

Start `elench-mcp --local --store memory.redb`. The [local MCP guide](local-mcp.md)
describes the tools and the expression syntax. The server can save
and refresh a formula without a callback. Rust and Python application
callbacks still need the application to run them. Give the MCP server
its own file if the application uses custom calculations.

## Open a store

Use `elench.Engine.local("memory.redb")` in Python or
`elench_runtime::LocalEngine::open("memory.redb")` in Rust. Use one
engine per file. The file has the normal Elench generation format.
The local engine stores its own typed JSON payloads in graph nodes.
The source tag `elench:local:v1` is reserved for local facts. Local
stores and oracle stores are separate. Existing generations and API
caches need no migration.

Each successful write creates one immutable generation. After a full
checkpoint the store can write up to 31 deltas along a branch. A delta
contains changed nodes and their outgoing edges. An identical
snapshot or a clean read does not create one. Local timestamps are
logical revision numbers. A rollback selects a saved generation. A
subsequent write gets a new number. Keep the file on local disk and use
the access controls of the operating system. Old generations retain old
values, including fields that a new document removes.

## Indexed reads and patches after open

Each local write saves a read index in a separate redb table in the
same transaction as the generation. The index maps a digest of the
original key to a value, a missing field marker or a dirty flag. A
directory points to sorted pages of up to 128 entries. Each directory
and page has a checksum. A full index starts a chain. Later layers
contain only the current nodes that changed. A read checks the newest
layer first and follows at most 31 parent links. Rollback selects the
index of the selected generation. A branch refers to its actual parent.

A second table stores direct input keys in node ID order and reverse
links from each input to possible readers. An edit adds links for
the new manifest. The engine checks each candidate against its current
manifest. This excludes old branches even when a result kept its value
and node ID. The next full index removes obsolete candidates.

Python uses the indexes by default. In Rust, use the lazy handle
for point reads, manifests and patches. The original `LocalEngine::open` still loads the
entire graph.

```rust
let mut reader = LocalEngine::open_lazy("shipping.redb")?;
let price = reader.get(&Key::field("orders", "A", "price"))?;
let changes = reader.patch("orders", "A", BTreeMap::from([("price".into(), json!(110))]))?;
let engine = reader.load()?;
```

```python
with elench.Engine.local("shipping.redb") as engine:
    print(engine.field("orders", "A", "price"))
    print(engine.is_loaded())
    engine.load()
```

Point reads and direct manifests do not require the whole graph. A
request for row IDs reads the whole ID list for that document. A dirty
output still requires recompute.

On a clean generation, `patch` and `patch_many` can load only edited
fields, their readers and the inputs of these readers. This also works
with `recompute=True` in Python and with `patch_and_recompute`,
`patch_many_and_recompute` or `prepare_patch` and `commit` in Rust.
New reads inside a calculation fetch additional inputs. A new field
can require the row ID list to check membership. The engine saves one
delta and both index layers in the same transaction. A successful
small patch can leave `is_loaded()` false. A batch prepared this way
must go back to the same handle before a call to `load()`.

The engine loads the full graph for pending dirty work, a checkpoint
after 31 deltas, an empty patch map or a large planned walk. The
planning limit is 4,096 fields, candidate readers per input or nodes
and pending steps in a dependency walk. It bounds the initial work.
A calculation that selects new inputs can read more. Full ingest,
standalone calculations on missing or dirty outputs, a list of all
dirty nodes, context selection and rollback also use the full graph.

Both indexes cost extra space and write time. The generation format
stays the same. Old stores can use full recovery until the next local
commit builds the missing index. A failed checksum or a missing page
during planning causes full recovery. If a new read fails after a
calculation starts, discard the batch. The engine does not repeat the
callback. Use `load()` to check the full generation before use. An
indexed read does not validate unrelated graph data.

## Ingest full snapshots

```python
import elench

with elench.Engine.local("shipping.redb") as engine:
    changes = engine.ingest_many({
        "orders": [{"id": "A", "tier": "standard", "price": 100}],
        "fees": [{"id": "standard", "cost": 5}, {"id": "express", "cost": 15}],
    })
    print(changes["generation"], changes["changed"], changes["dirty"])
    print(engine.keys("orders"))
    print(engine.field("fees", "standard", "cost"))
```

Use one nonempty string ID per record, unique within the document.
The identity of a field is the tuple of document name, record ID and
field name. Use string field names. The `id` column selects a record.
Use the record ID itself when you need that value. An object or array
inside a field is one value. A change inside it invalidates readers of
that entire field. The order of records and object fields has no effect.
An array inside a field keeps its order.

- `ingest(name, records)` replaces one named document. Pass an empty list
  to remove all records. A new name adds a document.
- `ingest_many(snapshots)` commits all supplied documents together.
  Documents outside the mapping stay unchanged.
- `ingest_document(path, name=None)` reads a UTF-8 file once. Pass
  `name=` to override the file stem. Call the method again after a file
  changes. A renamed file needs the same logical name to keep its history.
- `keys(document)` returns the current sorted IDs. `field(document, id,
  field, default=None)` returns the current value or the given default.
  An explicit JSON null reads as None even with a different default.

The Python file adapter accepts the following formats.

| Extension | Data |
| --- | --- |
| .json | Array of objects with a string id. Nested values are allowed. |
| .csv | Header with an id column and one row per record. |
| .md, .markdown | One pipe table with outer pipes, a header and a divider. No escaped pipes. |
| .yaml, .yml | A flat sequence of records. Start each record with `- id: "A"` and indent the other fields by two spaces. Use `[]` for an empty document. |

CSV and Markdown IDs are strings. Empty table cells are absent fields.
Other cells and flat YAML values can contain JSON numbers, booleans,
nulls, double-quoted strings or plain text. Quote ambiguous strings
with JSON double quotes. CSV quoting also applies. The YAML adapter
accepts a restricted syntax. It has no anchors, tags or nested mappings.
For other input formats, decode the records in the application and call
`ingest`. Reject duplicate IDs before committing a snapshot.

## Change selected fields

Use a patch to set one or more fields of an existing record. Use
`patch_many` to commit several records from the same document together.

```python
with elench.Engine.local("shipping.redb") as engine:
    engine.patch("orders", "A", {"price": 150})
    report = engine.patch_many("fees", {
        "standard": {"cost": 7},
        "express": {"cost": 17},
    })
    print(report["generation"], report["changed"], report["dirty"])
```

By default, both methods return the same report as ingest. The engine keeps omitted
records and fields. A new field invalidates readers of its default.
None sets a JSON null. A nested object replaces the entire field.
An edit alone creates no generation if all values are equal. Unknown documents
or IDs, empty field mappings and edits to the ID reject the whole patch.
To add or remove rows or remove fields, supply a full snapshot with
`ingest`. These calls update the local store and leave input files alone.

Rust callers pass a `BTreeMap<String, Value>` to `patch` and a `Records`
map to `patch_many`.

## Calculate and refresh

Register functions in each process that needs to compute new values.
A clean stored output can be read without registering code. The store
never saves or executes serialized Python functions.

```python
with elench.Engine.local("shipping.redb") as engine:
    @engine.derived
    def invoice(ctx, item):
        order = ctx.record("orders", item)
        rate = ctx.record("fees", order.tier)
        return order.price - order.get("discount", 0) + rate.cost

    @engine.derived
    def total(ctx):
        return sum(ctx.output("invoice", item) for item in ctx.keys("orders"))

    print(total())
    report = engine.patch("orders", "A", {"price": 160}, recompute=True)
    print(report["generation"], report["processed"], engine.get("total"))
    print(engine.manifest("invoice", "A"))
    print(engine.build_context_lock())
```

A calculation takes a read context and optionally one string argument.
Its identity is the function name and that argument. Return a JSON value.
Use pure synchronous functions. External reads, clock values and globals
are outside the trace. When a formula changes, use new names for the
formula and any consumers whose cached results must change. Code changes
alone do not invalidate a stored value.

- Use `ctx.record(document, id)` to get a lazy record. Use `row.price`,
  `row["price"]` or `row.get("price", 0)` to read a field. Use indexing
  if a field name is also a method name. A read of an absent field
  makes a dependency on that absence.
- `ctx.keys(document)` records a dependency on the sorted set of IDs.
  Additions and removals invalidate the reader. A change to a value
  alone does not change the set.
- `ctx.output(name, arg=None)` reads another output. A nested calculation
  records its own direct inputs. Cycles and empty manifests are errors.
  Each context and record view is valid only in its own callback.
- Call the decorated function or `compute(name, arg=None)` to obtain
  a current value. A clean result comes from the store. `get(name,
  arg=None)` never runs application code. It raises KeyError for an
  unknown output and RuntimeError for a dirty one.
- `dirty_derived()` lists outputs to check in dependency order.
  `recompute_dirty()` checks them in one transaction. If all direct
  inputs kept their IDs, it clears the dirty flag without calling the
  function. If a new calculation returns an equal value, it keeps the
  output ID and replaces the manifest. This permits a change of branch
  even if two branches have equal values.
- `manifest(name, arg=None)` lists the last direct inputs.
  `build_context_lock()` runs MaxSAT on current nodes with equal
  weights and no budget. It omits dirty outputs, replaced versions
  and absent field markers. It returns the generation and active nodes.
- `head_generation()` returns None before the first commit.
  `rollback(generation)` restores values, manifests and dirty flags.
  A failed calculation leaves the head unchanged. A previous successful
  ingest stays committed. Use `close()` or a context manager.

Deleting a record can leave a calculation without a required field.
Use defaults or test membership in the callback if that is valid for
your application. Otherwise the calculation fails and stays dirty.
Handle a failed callback outside the transaction. Do not call the
engine from a callback. Use the read context for tracked accesses.

## Commit edits and results together

Use `recompute=True` with `patch` or `patch_many` to apply the edits
and check all dirty outputs in dependency order. This includes pending
work from earlier writes. Each function sees the new fields and the
results of earlier calculations in the same batch. The engine saves
one generation when the batch changes the graph. If the fields match
and the graph is clean, it keeps the current generation.

The report gives the generation, the changed field keys, an empty
`dirty` list and a `processed` list. The last list includes outputs
that the engine could reuse without a function call. If a required
function is missing or raises an exception, the fields, results,
dependencies and head stay as they were before the call. The engine
cannot undo external actions of a function. Keep functions pure.

## Deferred invalidation

By default a patch returns the dirty output keys and leaves their
calculations for later. With many readers of a single field the graph
uses one bit per node to visit dependents once, including dependents
that several paths reach. A sparse edit keeps the set of visited nodes
small. Both paths return the same order. The engine reads keys directly
from scheduled nodes and skips the stored result values when it builds
the report.

The store borrows changed nodes while it encodes a tracked delta. The
transaction still saves the full node data and all outgoing edges of
each changed node. A later process can open the dirty generation and
call `recompute_dirty()` after it registers the functions.

## Batch recompute

Both `recompute_dirty()` and patches with `recompute=True` use the same
batch plan. No Python API change is necessary. The engine resolves graph
positions once, then checks each output after its inputs. Each function
still runs separately. A nested calculation can finish a later output
before its turn. The engine skips that call when it reaches the output.

A read can reuse the last numeric, Boolean, null or absent field of the
batch. The engine can also read a clean output from the old manifest
when its key matches the request. It tracks each read, including cache
hits. A change of branch records the new inputs. No read cache survives
the batch.

The engine groups up to 16,384 independent replacements. It checks
the entire group before adding nodes and edges. It then updates the
index of current output IDs and checks shared dependents once. A
read of a pending result applies the group inside the transaction.
Nested results are available immediately. Equal results keep their
IDs and receive new manifests. Each group stays private until the
transaction commits. A failure in a later group discards earlier
groups in that transaction.

## Rust

The runtime accepts records as ordered maps. Applications can use the
same read scopes without Python. A batch can contain nested scopes.
`finish` adds the inner output as a dependency of its parent.
Commit the batch only after all calculations succeed.

```rust
use elench_runtime::local::{Key, LocalEngine, LocalError, Records};
use serde_json::json;

fn run() -> Result<(), LocalError> {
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

Use `patch_and_recompute` for one record. Both atomic methods open the
read scope for each calculation. Read inputs from the batch and return
the value or an error. For previously committed edits, pass the same
callback to `engine.recompute_dirty(calculate)`.

To control the loop, call `prepare_patch` or `batch`. Call
`batch.next_recompute()?` until it returns `None`. For `Some((key, true))`,
read inputs and call `batch.finish(value)?` in the open scope. For
`Some((_, false))`, continue to the next item. Commit the batch once.
The engine rejects an incomplete refresh. On any error, drop the batch.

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
