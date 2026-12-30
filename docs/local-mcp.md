# Local MCP server

Use this mode for structured records and deterministic calculations.
The server compares snapshots, records each read and excludes stale
outputs from the context. It makes no model calls. It accepts data
and expressions over standard input. It cannot run client code or
read a file named in a tool call.

Use `--local --strict` with a separate store for nine additional
[lock and inspection tools](release-candidate.md#use-a-strict-mcp-server).
Both servers use the same Rust implementation. The standard local
operations below work in both modes.

## Start a server

Install the server with Rust 1.90 or later and a C++ compiler.

```bash
cargo install --locked elench-mcp --version 0.4.7
elench-mcp --local --store .elench/local.redb
```

To see the memory while the server runs, open the [dashboard](dashboard.md).

Many servers can use one store at the same time, for example one for each
session of your agents. A server opens the file only during a call, and each
call reads the last commit. To use the alternative Python
server, install `elench-py==0.4.7` and run the following command from
the matching repository checkout.

```bash
python3 crates/py-bridge/tools/elench_mcp.py --local --store .elench/local.redb
```

Both programs use MCP over stdio. Each request is a JSON-RPC message
on one line. Diagnostics go to stderr. See the [Getting started](getting-started.md#mcp-client)
for a complete session and a client configuration. For Claude Code and
Codex, there is a [plugin](plugin.md). Use the
[local plugin configuration](../plugin/mcp_config.local.json) if the
client accepts a configuration file.

| Setting | Effect |
| --- | --- |
| `--local` or `ELENCH_MODE=local` | Use the local engine. A mode flag takes precedence over a valid environment setting. |
| `--store PATH` | Select the database. The fallback is `ELENCH_STORE`, then `elench-local.redb` in the working directory. |
| `--cache` or `--mock` with `--local` | The server rejects the combination. |
| API keys, model variables, `ELENCH_CACHE` and model thresholds | Local mode ignores them. |

HTTP remains the default if there is no mode selection. The HTTP
server can use Jev or an OpenAI-compatible judge. Mock mode simulates
model answers for tests. Use a different file for model data.

## Complete stdio session

Run this example in a POSIX shell with a fresh store. Each input line
is a complete request. The last response contains a bill of 225.

```bash
elench-mcp --local --store "$(mktemp -d)/example.redb" <<'JSON'
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"example","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"elench_ingest_document","arguments":{"document":"orders","records":[{"id":"A","price":100,"units":2,"fee":5}]}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"elench_define","arguments":{"name":"subtotal","formula":{"op":"multiply","left":{"op":"field","document":"orders","record":"A","field":"price"},"right":{"op":"field","document":"orders","record":"A","field":"units"}}}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"elench_define","arguments":{"name":"bill","formula":{"op":"add","left":{"op":"output","name":"subtotal"},"right":{"op":"field","document":"orders","record":"A","field":"fee"}}}}}
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"elench_patch","arguments":{"document":"orders","record":"A","fields":{"price":110},"recompute":true}}}
{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"elench_get","arguments":{"name":"bill"}}}
JSON
```

The first bill is 205. The patch updates both outputs in one generation.
Changing only the fee keeps the subtotal.

## Operations

Call `tools/list` for the schemas. Send each argument object to
`tools/call` under `params.arguments`. Read `result.structuredContent`
after checking `result.isError`. An invalid tool call returns an error
message in `result.content`. The process continues.

| Tool | Arguments and effect |
| --- | --- |
| `elench_status` | No arguments. Read the mode, head generation and full graph load state. |
| `elench_save_note` | Supply `title`, `text` and `kind`: `decision`, `preference`, `fix` or `fact`. Save a [note](#notes). `replaces` is the ID of the note that this one replaces. `uses` names [its sources](#sources-of-a-note). |
| `elench_forget_note` | Supply `note`, the ID of a note. Remove it from the current memory. |
| `elench_search` | Supply `query`. Find the notes, records and outputs with its words, the best first. The default `limit` is 5 and the maximum is 50. |
| `elench_ingest_document` | Supply `document` and `records`. Replace the entire named document. |
| `elench_ingest_documents` | Supply `documents`, a map from document names to complete snapshots. Commit all snapshots together. |
| `elench_list_documents` | No arguments. List document names in order. |
| `elench_keys` | Supply `document`. Read its sorted record IDs. |
| `elench_field` | Supply `document`, `record` and `field`. Read a single value. |
| `elench_patch` | Supply `document`, `record` and a `fields` object. Set `recompute` to true for an atomic refresh. |
| `elench_patch_many` | Supply `document` and `updates`, a map from record IDs to changed fields. The same `recompute` option applies. |
| `elench_define` | Supply `name`, optional `arg` and a `formula`. Calculate and save the result, or save a [rule](#one-rule-for-all-records). The graph must be clean. |
| `elench_get` | Supply `name` and optional `arg`. Read the stored output. The first read of an output of a rule calculates it. A dirty output gives an error. |
| `elench_manifest` | Supply `name` and optional `arg`. List direct application inputs of the latest calculation. |
| `elench_list_outputs` | List output keys, formulas, dirty flags and rules. Optional `offset` starts at zero. The default `limit` is 50 and the maximum is 500. |
| `elench_list_dirty` | No arguments. List pending results in dependency order. |
| `elench_recompute_dirty` | No arguments. Calculate pending results and save all changes in one transaction. `without_value` names the outputs that need an absent field. |
| `elench_build_context_lock` | No arguments. Return the generation and selected current nodes with their direct inputs. |
| `elench_graph_stats` | No arguments. Count graph nodes and edges, including history and internal formula records. |
| `elench_generations` | No arguments. List the head and all saved generation numbers. |
| `elench_rollback` | Supply `target_gen`. Restore the records, formulas, outputs and dirty flags of that generation. Later generations stay available. |

For `resources/read`, use `elench://local/status`, `elench://graph/stats`
or `elench://graph/dirty`. They give the same data as the corresponding
tools. The status resource does not load the full graph.

## Notes

A note is a decision, a preference, a fix or a fact in words. One call saves
it:

```json
{"title":"Sessions are in Redis","text":"Postgres was too slow for them.","kind":"decision"}
```

The result has the ID of the note, for example `n1`. The notes are the records
of the document `notes`, with the fields `title`, `text`, `kind`, `source` and
`saved`. Thus all other operations can use them.

- **A new version.** A note with the title of a current note replaces it, and
  the ID stays. Case and punctuation make no difference.
- **`similar`.** The result can name a maximum of three notes that can be an old
  version of the new one. If one is, save the same text again with its ID in
  `replaces`. The rule compares words only, so it can miss an old version.
- **Summaries.** The hooks of the [plugin](plugin.md#automatic-notes) also save
  notes of the kind `summary`: what one task did.
- **Session.** With the plugin, a note has the field `session`: the ID of
  [the chat that made it](plugin.md#automatic-notes). A new version has no
  `session` until the end of its turn. The search ignores this field.
- **History.** An earlier generation keeps the old text of a note, also after
  `elench_forget_note`.

`elench_search` compares words, not meanings. It ignores words such as "the" and
"how", and the usual English endings: "caching" finds "cache". If no other word
is the same, the result is empty. A value with more than 1,000
characters is cut in its result. Read the full value with `elench_field`.

### Sources of a note

A note can be about saved data. Name this data in `uses`:

```json
{
  "title": "The API timeout is too short for reports",
  "text": "A report needs 7 seconds, so it runs as a job.",
  "kind": "fact",
  "uses": [{"document":"limits","record":"api","field":"timeout"}]
}
```

| Source | Meaning |
| --- | --- |
| `{"document":…,"record":…,"field":…}` | One field. It can also be the field `text` of a different note, in the document `notes`. |
| `{"document":…,"record":…}` | Each field that the record has now. |
| `{"output":…,"arg":…}` | An output. Leave out `arg` if the output has none. |

When a source changes, the note stays, but Elench marks it:

- The result of the change has `stale_notes`, with the old and the new value.
  `elench_list_dirty` and `elench_build_context_lock` have it too.
- `elench_search` gives the note with `changes`.
- A new session and the [dashboard](dashboard.md) show the note and the two values.

A change has `now` for a new value, `removed` for a source with no value, and
`dirty` for a source that is itself out of date.

Compare the text with the new value, then save the note again with the same
title. If you leave out `uses`, the new version keeps the sources and compares them with
their present values from then on. An empty list removes the sources. If a
source gets its old value again, the mark goes away.

Elench does not find the sources itself. A note with no `uses` gets no mark, and
the automatic notes of the plugin have none. A change of a file does not mark a
note.

## Secrets

Before a save, the server removes the keys and passwords that it finds, and
writes `[REDACTED]` in their place. `redacted` in the result is their number.
This applies to the notes, the ingest tools and the patch tools. It finds:

- private key blocks, JSON web tokens, and keys with a known start such as
  `sk-`, `ghp_` or `AKIA`
- the values of names such as `password`, `secret` or `api_key`, and of
  `token` in a text such as `API_TOKEN=...`
- passwords in a URL, and the credentials after `Bearer` or `Basic`

A secret with no name and no known start stays in the text. Thus do not save
secrets. In a Python or Rust application, `ingest` and `patch` do not change a
value.

## Records and changes

A snapshot is a list of objects with unique, nonempty string IDs or a
map from record IDs to field objects. The following inputs are equivalent.

```json
[{"id":"A","price":100,"units":2},{"id":"B","price":60,"units":1}]
```

```json
{"A":{"price":100,"units":2},"B":{"price":60,"units":1}}
```

Ingest removes omitted records and fields in the supplied documents.
A patch only changes specified fields of existing records. Use ingest
to add or remove a record. A JSON null is a present value. Check
`found` in a field or output read to distinguish null from absence.

By default a change returns `changed`, `dirty` and `generation`.
Read the dirty list and call `elench_recompute_dirty` when ready.
With `recompute: true` on a patch, the result includes `processed`
instead of `dirty`. A failed refresh discards the entire atomic patch.
A failed separate refresh leaves the earlier change in the store.
Fix the input or roll back to a clean generation. An unchanged edit
on a clean graph does not write a generation.

## Formulas

Define inputs before their consumers. The pair of `name` and optional
string `arg` identifies one output. An argument is part of the key.
Write the record IDs, or use a [rule](#one-rule-for-all-records).
For example, use these arguments for
`elench_define` after ingesting the orders above under `orders`.

```json
{
  "name": "subtotal",
  "arg": "A",
  "formula": {
    "op": "multiply",
    "left": {"op":"field","document":"orders","record":"A","field":"price"},
    "right": {"op":"field","document":"orders","record":"A","field":"units"}
  }
}
```

| Operation | Fields | Result |
| --- | --- | --- |
| `field` | `document`, `record`, `field`, optional `default` | Current field or the default if absent. See [removed records](#removed-records-and-fields) for an absent field without a default. |
| `output` | `name`, optional `arg` | Current result of another calculation. |
| `count` | `document` | Number of records. |
| `sum_field` | `document`, `field` | Sum of that numeric field across records. Tracks membership and field reads. |
| `literal` | `value` | JSON constant. A complete calculation must read at least one input. |
| `add`, `subtract`, `multiply`, `divide` | `left`, `right` | Arithmetic on the two expressions. Division by zero is an error. |
| `concat` | `left`, `right` | Join two strings. The result can have at most 1 MiB of UTF-8 text. |
| `select` | `condition`, `yes`, `no` | Read a boolean expression and evaluate only the selected branch. |

Integer addition, subtraction and multiplication check the signed
64-bit range. Division and operations with a fractional operand use
floating point. Use integer minor units for exact amounts. Nonfinite
results are errors.

The engine stores the formula as a private input of the output in the
same generation. The public manifest and context omit this input. An
identical definition on a clean graph reuses the result. A replacement
updates dependent outputs in the same commit. A cycle or a failed
calculation leaves the head unchanged.

A formula uses only the listed operations. A Rust or Python callback
is application code and has no saved expression. In the output list
its formula is null. Use the original application to refresh such
outputs. Keep a dedicated MCP store if you need unattended refresh.

### One rule for all records

A rule is one formula for all the records of a document. Write
`{"var":"arg"}` in place of a record ID, and do not supply `arg`:

```json
{
  "name": "subtotal",
  "formula": {
    "op": "multiply",
    "left": {"op":"field","document":"orders","record":{"var":"arg"},"field":"price"},
    "right": {"op":"field","document":"orders","record":{"var":"arg"},"field":"units"}
  }
}
```

Then call `elench_get` with `{"name":"subtotal","arg":"A"}`. The first
read puts `A` in the formula, calculates the output and saves it. The
subsequent reads use the saved output. A patch makes it dirty, as for
each other output. A rule also applies to a record that you add later.

- The `arg` of an `output` operation can also be `{"var":"arg"}`. Thus a
  rule can use a different rule, and you can save the two in any order.
- An output is in the store and in a context only after its first read.
- A new rule with the same name replaces the formula of each output whose
  formula is equal to the old rule with its record ID. An output with a
  different formula keeps it.

### Removed records and fields

If you remove a record or a field, an output that reads it has no value.
The refresh continues, and an output that reads such an output has no value
too. The result of the refresh names these outputs in `without_value`.

For these outputs, `elench_get` gives `found: false`, and `missing` names
the absent field. A context and a lock show the same cause as a marker:

```json
{"elench:missing":{"kind":"field","document":"orders","record":"A","field":"price"}}
```

When you ingest the field again, the output becomes dirty, and the next
refresh calculates it. Supply a `default` in the formula if an absent field
has a correct value.

`elench_define` gives the error `missing field` if the output that you define
has no value, or if a saved output loses its value. The cause can be an
incorrect name in the formula. The other errors, such as a division by zero, stop the full refresh.

## Operating limits

Point reads, manifests and small patches can use disk indexes. Full
ingest, formula definition, the first read of an output of a rule,
catalog scans, context selection, graph statistics, standalone refresh
and rollback load the graph. A large patch or a checkpoint can also load
it. See [local storage](local.md)
for the fallback conditions and [measurements](../benchmarks/NOTEBOOK.md#persistent-adjacency-and-lazy-graph-mutations)
for memory and write costs. Do not grant an untrusted client access
to a store. The client can read and modify the records and roll back
to earlier data.
