# Elench

**Local-first memory for agents and applications.** Elench tracks the
inputs behind each calculation. When a fact changes, it keeps stale
results out of context. Save a portable `context.lock` to check what
an agent saw and replay the recorded result offline.

[![crates.io](https://img.shields.io/crates/v/elench-runtime.svg)](https://crates.io/crates/elench-runtime)
[![PyPI](https://img.shields.io/pypi/v/elench-py.svg)](https://pypi.org/project/elench-py/)
[![Documentation tests](https://github.com/esshka/elench/actions/workflows/docs.yml/badge.svg)](https://github.com/esshka/elench/actions/workflows/docs.yml)
[![Latest release](https://img.shields.io/github/v/release/esshka/elench)](https://github.com/esshka/elench/releases/latest)
[![MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/esshka/elench/blob/main/LICENSE)

[Documentation](https://esshka.github.io/elench/docs/) ·
[Interactive graph](https://esshka.github.io/elench/#local-graph) ·
[Examples](https://github.com/esshka/elench/tree/main/examples) ·
[Benchmarks](https://github.com/esshka/elench/blob/main/benchmarks/NOTEBOOK.md#persistent-adjacency-and-lazy-graph-mutations)

## How it works

An order has two units at $100 each and a $5 fee. The price rises to $110.
The subtotal changes first. The bill depends on that subtotal.

```mermaid
flowchart LR
    price["Unit price<br/>$100 → $110"] --> subtotal["Subtotal<br/>$200 → $220"]
    units["Units<br/>2"] --> subtotal
    subtotal --> bill["Bill<br/>$205 → $225"]
    fee["Fee<br/>$5"] --> bill
    bill --> context["context.lock<br/>Current bill"]
    classDef edit fill:#155ad6,color:#fff,stroke:#155ad6
    classDef affected fill:#fff1d9,color:#7a3b00,stroke:#c37716
    classDef current fill:#dff3ee,color:#095e50,stroke:#13806a
    class price edit
    class subtotal,bill affected
    class context current
```

Change only the fee and the subtotal stays current. Elench can save the
edit and the new bill together. If a calculation fails, neither change
reaches the store. You can also defer the calculation and inspect the
dirty outputs first.

## Reproduce a decision

An order cost $205 when the agent sent the quote. The current price
is $225. You can inspect both versions and follow the change back to
the price field.

- [Strict mode](https://github.com/esshka/elench/blob/main/docs/reproducible.md) tracks callback definitions and direct inputs. Open a separate store with `strict=True` or `--local --strict`.
- [Portable context.lock](https://github.com/esshka/elench/blob/main/docs/context-lock.md) keeps a selection and its evidence together. A verified historical total can be stale today.
- [Offline replay](https://github.com/esshka/elench/blob/main/docs/offline-replay.md) pairs the context with a task receipt. Read the saved response without a new model call or another tool action.

Existing 0.2 stores work in compatibility mode. See
[inspection, conversion and rollback](https://github.com/esshka/elench/blob/main/docs/release-candidate.md).
Keep captures private. A successful replay does not establish that the
original decision was correct.

## See the memory

Run `elench dashboard` to open a web page on your computer. It shows which
conclusions are out of date, which change caused it, and what each
generation changed. You can open it while the agent works. See
[the dashboard](https://github.com/esshka/elench/blob/main/docs/dashboard.md).
With [the plugin](https://github.com/esshka/elench/blob/main/docs/plugin.md) for
Claude Code and Codex, no installation of the program is necessary.

## Conclusions in free text

An agent that writes a conclusion can forget to name one of its sources.
Then a change of this source does not make the conclusion stale. In model
mode, the MCP server can record the sources itself:

1. The agent opens a task and reads the memory with it.
2. The server keeps a list of each item that it showed in this task.
3. Each item in the list is a source of the conclusions of the task. The
   agent names only the items that the text uses, so the context stays small.

In our own test, the agent did not name the fact that changed. The answer
was correct in 28 of 108 scenarios with no task, and in 106 of 108 with a
task. The cost is about 30% more rebuild calls. The list has only what the
agent read through Elench. See [the sources of a conclusion](https://github.com/esshka/elench/blob/main/docs/model-mode.md#sources-of-a-conclusion)
and [the test with its limits](https://github.com/esshka/elench/blob/main/benchmarks/NOTEBOOK.md#read-log-of-a-task-with-mock-models-2026-12-21).

## Fewer paid rebuilds

In model mode, most rebuilds of a conclusion call a paid model. Give `ids` to
`recompute_dirty` to rebuild only the stale conclusions that a question needs.
In our own test, 48 subjects changed. After one question, a full rebuild made 94
calls, and a rebuild of the three best matches made 5. Each new question adds
calls. The test used mock models and easy questions. See
[the method and its limits](https://github.com/esshka/elench/blob/main/docs/model-mode.md#rebuild-only-what-a-question-uses).

## Quick start

Choose one interface. Local mode runs on your machine without an API
key, model or background service. Installation requires access to the
package registry or a local package cache.

### Python

Use Python 3.10 or later.

```bash
python -m pip install elench-py==0.4.5
```

```python
import elench

with elench.Engine.local("orders.redb") as engine:
    engine.ingest("orders", [{"id": "A", "price": 100, "units": 2}])

    @engine.derived
    def subtotal(ctx, item):
        order = ctx.record("orders", item)
        return order.price * order.units

    print(subtotal("A"))  # 200
    engine.patch("orders", "A", {"price": 110}, recompute=True)
    print(engine.get("subtotal", "A"))  # 220
```

Use a fresh file for the example. Ingest replaces the complete named
document. A patch changes only the specified fields on existing records.
See the [Python guide](https://github.com/esshka/elench/blob/main/docs/python.md).

### Claude Code and Codex

Install the MCP server below, then add the plugin. Each project gets its own
local memory.

```bash
claude plugin marketplace add esshka/elench
claude plugin install elench@elench
```

```bash
codex plugin marketplace add esshka/elench
codex plugin add elench@elench
```

A new session gets the titles of the earlier notes. The plugin also saves some
notes itself: a preference or a decision that you type, an error with its
repair, and a summary of each task. If a note is about saved data, Elench marks it
when this data changes. It uses fixed rules and no model, and nothing leaves your computer. If
you have notes in claude-mem, you can import them.
See [the plugin guide](https://github.com/esshka/elench/blob/main/docs/plugin.md).

### MCP server

Use Rust 1.90 or later, a C++ compiler and libclang.

```bash
cargo install --locked elench-mcp --version 0.4.5
elench-mcp --local --store .elench/local.redb
```

The server waits for JSON-RPC on stdin. To let a client start the
process, stop the manual server and use an absolute store path.

```json
{
  "mcpServers": {
    "elench": {
      "command": "elench-mcp",
      "args": ["--local", "--store", "/absolute/path/to/project/.elench/local.redb"]
    }
  }
}
```

The local server has 21 tools and three resources. Strict mode adds nine lock and inspection tools. Use
`elench_ingest_document` to supply records and `elench_define` to save
a formula. A saved formula works after a restart, and
[one rule](https://github.com/esshka/elench/blob/main/docs/local-mcp.md#one-rule-for-all-records)
can cover all records of a document. Try the
[complete session](https://github.com/esshka/elench/blob/main/docs/local-mcp.md#complete-stdio-session).

### CLI

Install the command line tools to check a portable order. The Python
[recording example](https://github.com/esshka/elench/blob/main/docs/reproducible.md#record-a-calculation)
creates `order-lock`. Set `LOCK_ID` to the ID returned at capture.

```bash
cargo install --locked elench-cli --version 0.4.5
elench verify order-lock --expect "$LOCK_ID"
elench why total --lock order-lock --expect "$LOCK_ID"
elench replay order-lock --expect "$LOCK_ID"
```

Use `elench rebuild` for saved formulas. A Python callback needs its
approved implementation on the receiving machine for a rebuild.

### Rust

In a Cargo project, add the runtime and JSON support.

```bash
cargo add elench-runtime@0.4.5 serde_json@1
```

The [Rust guide](https://github.com/esshka/elench/blob/main/docs/rust.md)
shows a read scope, an atomic patch and a lazy reopen.

## Choose a mode

| Capability | Local | HTTP |
| --- | --- | --- |
| Inputs | Records with stable IDs | Natural-language facts and rules |
| Dependencies | Reads of fields, lists and outputs | The items that a task read, explicit manifests and model judgments |
| Recompute | Application functions or saved MCP formulas | A writer model and a judge |
| Early cutoff | Equal JSON values | Semantic similarity |
| Generations, rollback and context selection | Yes | Yes |
| Model calls | None | Configured providers |

Pass `--local` or set `ELENCH_MODE=local`. Without a mode selection,
MCP starts in HTTP mode. Jev is an optional judge. An OpenAI-compatible
judge can take its place. Embeddings are a separate option. Use
`--mock` for tests with simulated model responses.

## Performance

Medians from five release candidate trials on macOS ARM64. The strict
store contains the full graph. The small lock contains ten selected
bills and their inputs. Replay uses the portable package alone.

| Operation | 10K nodes | 100K nodes | 1M nodes |
| --- | ---: | ---: | ---: |
| Open, patch and refresh two outputs | 15.57 ms | 19.17 ms | 47.73 ms |
| Peak RSS for the first patch | 10.84 MiB | 25.53 MiB | 141.75 MiB |
| Open and capture ten bills | 33.33 ms | 63.99 ms | 142.90 ms |
| Verify and replay ten bills | 0.88 ms | 0.95 ms | 0.91 ms |
| Rebuild ten bills | 49.19 ms | 54.09 ms | 52.62 ms |
| Verify and rebuild the full trace | 0.31 s | 3.22 s | 41.78 s |

A shared fee change at 1M nodes took 5.88 s in strict mode and 2.71 s
in compatibility mode. Use explicit keys for a small selection.
[Measurements and limits](https://github.com/esshka/elench/blob/main/docs/performance.md)
include peak memory, bulk edits and all-current traces.

## Examples

Run these from a checkout after installing the packages above.
Each example uses a temporary store and checks its result.

```bash
python examples/orders.py
python examples/configuration.py
python examples/document_updates.py
python examples/agent_memory.py
cargo run --locked --manifest-path examples/rust/Cargo.toml
```

## Documentation

<a id="local-structured-memory"></a>
<a id="design"></a>
<a id="agent-memory"></a>
<a id="identity-and-state"></a>
<a id="evidence-graph"></a>
<a id="retrieval"></a>
<a id="contextlock"></a>
<a id="rules"></a>
<a id="engine"></a>
<a id="origins"></a>
<a id="store"></a>
<a id="workspace"></a>
<a id="open-points"></a>
<a id="two-oracles-in-http-mode"></a>
<a id="http-and-mock-tools"></a>

| Topic | Guide |
| --- | --- |
| Memory for Claude Code and Codex | [Agent plugin](https://github.com/esshka/elench/blob/main/docs/plugin.md) |
| What the agent remembers | [Dashboard](https://github.com/esshka/elench/blob/main/docs/dashboard.md) |
| Records, patches and manifests | [Local structured memory](https://github.com/esshka/elench/blob/main/docs/local.md) |
| Providers, retrieval and rules | [Model mode](https://github.com/esshka/elench/blob/main/docs/model-mode.md) |
| Evidence graph, solver and design origins | [Architecture](https://github.com/esshka/elench/blob/main/docs/architecture.md) |
| Checkpoints, deltas and recovery | [Storage](https://github.com/esshka/elench/blob/main/docs/storage.md) |
| Upgrade to 0.4.5 | [Migration](https://github.com/esshka/elench/blob/main/docs/migration.md) |
| Open points and failure cases | [Limits and troubleshooting](https://github.com/esshka/elench/blob/main/docs/limitations.md) |

Use separate files for local and model data. One process can open a
store at a time, but MCP servers in local mode share it. Back up a closed store before upgrading if you need
to return to an earlier version. Older readers cannot open new strict files.

## Contributing

See [Build from source](https://github.com/esshka/elench/blob/main/docs/development.md),
[contributor rules](https://github.com/esshka/elench/blob/main/AGENTS.md)
and the [changelog](https://github.com/esshka/elench/blob/main/CHANGELOG.md).

## License

[MIT](https://github.com/esshka/elench/blob/main/LICENSE)
