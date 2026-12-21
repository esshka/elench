# Reproducible derivations in 0.3.0-rc.1

This is a development build. The [published quick start](getting-started.md)
uses 0.2.0. Rust uses the version `0.3.0-rc.1`. The Python wheel uses
`0.3.0rc1`. Use the CLI, MCP server and wheel from the same build.

## Compatibility

| Data | Inspection and replay | Rebuild and current state |
| --- | --- | --- |
| 0.2 local store | Open in compatibility mode or convert a closed copy. | A historical callback has no verified identity. Register it and refresh first. |
| Strict local lock | Rust, CLI and Python read the portable directory. Both strict MCP servers read IDs in their own store. | Built-in formulas run offline. Python and Rust can supply approved callbacks. Current checks need the corresponding store. |
| Decision trace | CLI and Python verify the package and replay exact bytes. | Decision scope uses frozen candidates. Full scope is unavailable. |
| Full local trace | CLI and Python inspect or replay the selection. | Full scope rebuilds formulas. Rust can supply callback evaluators. |
| Model trace | Inspect or replay the recorded context. | Decision scope is offline. Full retrieval requires a supported retriever and uses recorded routing. |
| Task receipt | Rust, CLI and Python reproduce the recorded result or failure. | This does not predict a new response. A custom runner can have unobserved operations. |
| Redacted summary | Only aggregate counts and a summary ID are available. | No replay, rebuild or current check is possible. |

The two local MCP servers support the `local` lock scope. Use a trusted
application for external packages, traces and task receipts. An unsupported
scope is an error. Full rebuild never downloads a producer implementation.

## Inspect a changed order

Follow [Export specific outputs](context-lock.md#export-specific-outputs)
to create `orders.redb` and `snapshot`. Use the same shell. The following
commands change the price, inspect the dirty state and calculate the new total.

```bash
target/release/elench-mcp --local --strict --store orders.redb <<'JSON'
{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"elench_patch","arguments":{"document":"orders","record":"A","fields":{"price":105}}}}
JSON
"$BIN" why-dirty total --store orders.redb
target/release/elench-mcp --local --strict --store orders.redb <<'JSON'
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"elench_recompute_dirty","arguments":{}}}
JSON
"$BIN" lock create --store orders.redb --out revised --select "$KEYS"
"$BIN" why total --lock revised --before snapshot
"$BIN" diff snapshot revised
"$BIN" replay snapshot
"$BIN" check-current snapshot --store orders.redb || test "$?" -eq 1
"$BIN" redact snapshot > summary.json
```

The old lock still returns 200. The current total is 210. The first changed
input is `orders/A/price`. The path ends at `total`. The old check returns
status `mismatch` and exit code 1. The path describes recorded dependencies.
It cannot establish the cause of an edit. Without a baseline, `why-dirty`
shows a dirty dependency and its reads. It cannot recover the original edit.

CLI reports go to stdout. An invalid, incomplete or unsupported operation
gives a JSON error on stderr and exit code 2. A recorded task failure has
status `recorded_failure` and exit code 1. Replay of a context writes the
original bytes to stdout.

## Use Python

```python
from elench import LocalEngine

print(LocalEngine.why("revised", "total", before="snapshot"))
print(LocalEngine.inspect_lock("snapshot", redact=True))
with LocalEngine("orders.redb", strict=True) as db:
    assert not db.check_current("snapshot")["current"]
    assert db.check_current("revised")["current"]
    trace_id = db.capture_selection("decision-lock", scope="decision")
saved = LocalEngine.replay_selection("decision-lock", expect=trace_id)
assert saved == LocalEngine.rebuild_selection(
    "decision-lock", scope="decision", expect=trace_id
)
```

After the [offline task example](offline-replay.md#run-the-example), use
`target/release/elench receipt replay my-task "$ID"` or
`LocalEngine.replay_receipt("my-task", expect=execution_id)`. Supply the
execution ID from capture. To compare two receipts, use
`elench receipt diff FIRST FIRST_ID SECOND SECOND_ID`. This report shows
changes to observations, tool calls and outcomes without their contents.

## Use a strict MCP server

Run one server at a time. Use the same store when switching servers.
The Python server requires the wheel and the matching script.

```bash
target/release/elench-mcp --local --strict --store orders.redb
# Or use the Python server with the same arguments.
crates/py-bridge/.venv/bin/python crates/py-bridge/tools/elench_mcp.py --local --strict --store orders.redb
```

| Tool | Arguments |
| --- | --- |
| `elench_capture_context` | Optional `keys` (up to 256) and `scope` set to `local`. Omit keys for the whole local solver result. |
| `elench_verify_lock`, `elench_check_current`, `elench_redact_lock` | `id` |
| `elench_diff_locks` | `before`, `after` |
| `elench_why` | `id`, `name`, optional `arg` and `before` |
| `elench_why_dirty` | `name` and optional `arg` |
| `elench_replay_lock`, `elench_rebuild_lock` | `id`. Rebuild also requires `scope` set to `local`. |

Captures persist in the strict database across restarts and rollback.
Each ID resolves only within that database. MCP cannot import a path or
execute an imported callback. Read `isError` first. A current check can
succeed as an operation with `current` set to false.

Replay and rebuild return UTF-8 pages. Other large reports use the same
format. Use `limit` from 4 through 16384 bytes. Append `text` and pass
`next` as the next `offset` until it is null. Keep the store unchanged
while paging a current report. To export a saved lock, close the server
and run `elench lock export --store orders.redb --expect ID --out NEW_DIR`.

A capture is private. It can include hidden formula inputs, old text and
user data. Share only the counts from `redact` when the recipient must
not see the inputs. Equal counts can have the same summary ID. It does
not identify a unique source.

## Migrate and roll back

1. Stop writers and close all store handles. Back up the original database
   and any separate model cache. Keep the 0.2.0 packages for rollback.
2. Use a new destination. Run
   `LocalEngine.convert("old.redb", "strict.redb")`. The conversion reads
   the original file without write access and refuses an existing destination.
3. Open `strict.redb` in strict mode. Register every Python callback with
   an explicit version. Call `sync_definitions()` and `recompute_dirty()`.
   For a formula-only store, call `sync_definitions()` in Python, close
   the file and use `elench_recompute_dirty` on the strict MCP server.
4. Compare a known result, direct reads and generation history with the
   application log. Save and verify a new lock. A rollback to an imported
   generation requires registration and refresh again.
5. To return to 0.2.0, stop the new writer and restore a copy of the old
   file and cache. Reapply later changes from the application log. A
   strict generation cannot be written back as a 0.2 generation.

New strict files start with an Elench header. Earlier development files
retain their original layout. Never open such a file with an old reader.
Keep model stores and separate caches in their original mode. Conversion
of their data alone does not enable strict local execution.

See the [candidate measurements and limits](../benchmarks/reproducibility/results-pr09.md).
