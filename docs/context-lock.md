# Portable context.lock

**Development preview from main.** A portable lock pins one context.
It contains the selected data and evidence needed to check it. Transfer
the whole directory, including `context.lock` and `objects.pack`.

## Verify a saved order

Use the [development checkout](reproducible.md#build-a-development-checkout)
and run these commands from the repository root. The fixture contains
a unit price of 100 and a saved formula that multiplies it by two.

```bash
BIN=target/release/elench
ORDER=crates/cli/tests/order-v1
ID=aa6072397604a1f662baaf2a5376a652a7b23806b7de9e0edcfd41b3b3707ce6
"$BIN" lock verify "$ORDER" --expect "$ID"
"$BIN" lock replay "$ORDER" --expect "$ID" > saved.json
"$BIN" lock rebuild "$ORDER" --expect "$ID" > rebuilt.json
cmp saved.json rebuilt.json
```

The selected total is 200. The last command exits successfully with
no output when both files contain the same bytes.

| Operation | What it checks |
| --- | --- |
| Verify | The package has the expected identity and its contents agree. |
| Replay | Return the recorded bytes after verification. |
| Rebuild | Execute supported calculations from frozen inputs and compare the resulting evidence and bytes. |
| Check current | Compare a local lock with a specified current store. A valid historical result can be stale today. |

## Export specific outputs

Use the development MCP server to create a strict store with a saved
formula. Start with a new file and a new export directory. The server
closes the store at the end of the input. For a Python callback use
the [Python example](reproducible.md#record-a-calculation).

```bash
target/release/elench-mcp --local --strict --store orders.redb <<'JSON'
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"example","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"elench_ingest_document","arguments":{"document":"orders","records":[{"id":"A","price":100,"units":2,"fee":5}]}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"elench_define","arguments":{"name":"total","formula":{"op":"multiply","left":{"op":"field","document":"orders","record":"A","field":"price"},"right":{"op":"field","document":"orders","record":"A","field":"units"}}}}}
JSON
```

Export only the output named `total` and check it against the store.

```bash
BIN=target/release/elench
KEYS='[{"kind":"output","name":"total","arg":null}]'
"$BIN" lock create --store orders.redb --out snapshot --select "$KEYS"
"$BIN" lock check-current snapshot --store orders.redb
```

Explicit keys preserve the requested order and include their transitive
inputs. They avoid an all-current solver trace. Use this path to share
a small selection from a large database.

## Repeat the solver decision

A trace keeps the candidate weights, constraints, excluded nodes, token
budget steps and ordered byte spans. The all-current local solver uses
uniform weights. Use the same closed formula store as above.

```bash
"$BIN" lock create --trace --store orders.redb --out selection > capture.json
ID=$(python3 -c 'import json; print(json.load(open("capture.json"))["id"])')
"$BIN" lock inspect --trace selection --expect "$ID"
"$BIN" lock rebuild --scope decision selection --expect "$ID" > decision.json
"$BIN" lock rebuild --scope full selection --expect "$ID" > full.json
cmp decision.json full.json
```

Decision rebuild starts from the frozen solver inputs. Full rebuild
also checks the selected local calculations and recreates the candidate
set. A different tied choice fails the comparison. The token budget
pass is greedy. It does not guarantee the best possible set under the
limit.

Use `lock create --trace --scope decision` for a smaller package when
you need only the decision. It cannot run a full rebuild. For many
versions, `lock save --trace` shares unchanged data in an archive.
Use `lock export --trace` to transfer a standalone copy. See
[archive commands and limits](../crates/cli/README.md#share-pages-across-selections).

To follow a dependency from the changed price to the total, use
[the inspection example](release-candidate.md#inspect-a-changed-order).

## Protect recorded data

A full trace includes the entire graph with private fields and historical
nodes. A decision package can also contain sensitive inputs. Keep both
private. Obtain the expected ID separately from a trusted source.
A matching digest alone cannot authenticate the producer or establish
that an answer is correct. Only run trusted callbacks and formulas.

To recover the response of a model or a tool, also keep an
[execution receipt](offline-replay.md).
