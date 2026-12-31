# Elench

Elench gives agents and applications local memory. It tracks which inputs
each calculation reads. When an input changes, Elench keeps stale results
out of the agent's context until you update them.

[![crates.io](https://img.shields.io/crates/v/elench-runtime.svg)](https://crates.io/crates/elench-runtime)
[![PyPI](https://img.shields.io/pypi/v/elench-py.svg)](https://pypi.org/project/elench-py/)
[![Documentation tests](https://github.com/esshka/elench/actions/workflows/docs.yml/badge.svg)](https://github.com/esshka/elench/actions/workflows/docs.yml)
[![Latest release](https://img.shields.io/github/v/release/esshka/elench)](https://github.com/esshka/elench/releases/latest)
[![MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/esshka/elench/blob/main/LICENSE)

[Quick start](#quick-start) ·
[Claude Code and Codex](#claude-code-and-codex) ·
[Documentation](https://esshka.github.io/elench/docs/) ·
[Interactive graph](https://esshka.github.io/elench/#local-graph) ·
[Examples](https://github.com/esshka/elench/tree/main/examples) ·
[Benchmarks](https://github.com/esshka/elench/blob/main/benchmarks/NOTEBOOK.md#persistent-adjacency-and-lazy-graph-mutations)

## How it works

An agent quotes $205 for two units at $100 each plus a $5 fee. Then the
unit price goes up to $110. The next quote should be $225. You still need
the original price to explain the first quote.

```mermaid
flowchart LR
    price["Unit price<br/>$100 → $110"] --> subtotal["Subtotal<br/>$200 → $220"]
    units["Units<br/>2"] --> subtotal
    subtotal --> bill["Bill<br/>$205 → $225"]
    fee["Fee<br/>$5"] --> bill
    bill --> context["context.lock<br/>Bill at capture"]
    classDef edit fill:#155ad6,color:#fff,stroke:#155ad6
    classDef affected fill:#fff1d9,color:#7a3b00,stroke:#c37716
    classDef current fill:#dff3ee,color:#095e50,stroke:#13806a
    class price edit
    class subtotal,bill affected
    class context current
```

For the next quote, Elench updates the subtotal first, then the bill.
If only the fee changes, it can reuse the subtotal.

Save a portable `context.lock` with the first quote to keep its inputs.
With the lock and a task receipt, you can [replay the response offline](#reproduce-a-decision)
even after the price changes.

## Quick start

Choose [Python](#python), [Claude Code or Codex](#claude-code-and-codex),
[a standalone MCP server](#mcp-server), [the CLI](#cli) or [Rust](#rust).
Local mode runs without an API key, a model or a background service.
Package installation needs access to a registry or a local cache.

### Python

Use Python 3.10 or later. Run the example in a directory where
`orders.redb` does not exist. `ingest` replaces the entire named document.
`patch` changes only the fields you specify on existing records.

```bash
python -m pip install elench-py==0.4.7
```

```python
import elench

with elench.Engine.local("orders.redb") as engine:
    engine.ingest("orders", [{"id": "A", "price": 100, "units": 2, "fee": 5}])

    @engine.derived
    def subtotal(ctx, item):
        order = ctx.record("orders", item)
        return order.price * order.units

    @engine.derived
    def bill(ctx, item):
        return ctx.output("subtotal", item) + ctx.record("orders", item).fee

    print(subtotal("A"))  # 200
    assert bill("A") == 205

    engine.patch("orders", "A", {"price": 110}, recompute=True)
    print(engine.get("subtotal", "A"))  # 220
    assert engine.get("bill", "A") == 225
```

With `recompute=True`, Elench saves the new price and both results together.
If either calculation fails, the store keeps the old values. You can also
defer the calculations and inspect the outputs that Elench marks as dirty.
See the [Python guide](https://github.com/esshka/elench/blob/main/docs/python.md).

### Claude Code and Codex

Install the plugin for your client. It downloads the Elench programs on
first use and keeps a separate store for each project.

**Claude Code**

```bash
claude plugin marketplace add esshka/elench
claude plugin install elench@elench
```

**Codex**

```bash
codex plugin marketplace add esshka/elench
codex plugin add elench@elench
```

Start a new session in your project directory. The agent gets the titles
of earlier notes. The plugin uses fixed rules to save preferences and
decisions you type, errors and their fixes, and a summary of each task.
This runs locally without a model. When saved data changes, Elench flags
notes that depend on it. The [plugin guide](https://github.com/esshka/elench/blob/main/docs/plugin.md) also explains
how to import notes from claude-mem.

### MCP server

`elench-mcp` is a local program that lets a client read and update memory
through the Model Context Protocol (MCP). The client starts the program
and exchanges JSON-RPC messages through standard input and output.

The plugin handles installation. For a standalone setup, you need
Rust 1.90 or later, a C++ compiler and libclang.

```bash
cargo install --locked elench-mcp --version 0.4.7
elench-mcp --local --store .elench/local.redb
```

The second command starts the server and waits for input. Stop it before
you start the client. In the client configuration, replace the example
path with the absolute path to your store.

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

The local server has 21 tools and three resources. Strict mode adds nine
tools for locks and inspection.

Use `elench_ingest_document` to add records and `elench_define` to save a
formula. The formula still works after a restart. You can apply
[one rule](https://github.com/esshka/elench/blob/main/docs/local-mcp.md#one-rule-for-all-records) to every record in
a document. See the [complete session](https://github.com/esshka/elench/blob/main/docs/local-mcp.md#complete-stdio-session).

### CLI

Run the Python [recording example](https://github.com/esshka/elench/blob/main/docs/reproducible.md#record-a-calculation)
to create `order-lock`. Set `LOCK_ID` to the ID that the example returns.
Then verify the capture, inspect the inputs for `total` and replay the result.

```bash
cargo install --locked elench-cli --version 0.4.7
elench verify order-lock --expect "$LOCK_ID"
elench why total --lock order-lock --expect "$LOCK_ID"
elench replay order-lock --expect "$LOCK_ID"
```

To run a saved formula again, use `elench rebuild`. To rebuild a Python
calculation, the receiving machine needs the approved callback implementation.

### Rust

In a Cargo project, add the runtime and JSON support.

```bash
cargo add elench-runtime@0.4.7 serde_json@1
```

The [Rust guide](https://github.com/esshka/elench/blob/main/docs/rust.md)
shows a read scope, an atomic patch and a lazy reopen.

## Reproduce a decision

The original $205 quote can pass verification even when the current bill
is $225. Verification checks the saved evidence. Replay cannot tell you
whether the agent made the right decision.

1. Open a separate store in [strict mode](https://github.com/esshka/elench/blob/main/docs/reproducible.md) with
   `strict=True` or `--local --strict`. Elench tracks callback definitions
   and direct inputs.
2. Capture the items the agent saw and their evidence in a portable
   [`context.lock`](https://github.com/esshka/elench/blob/main/docs/context-lock.md).
3. Pair the lock with a task receipt for [offline replay](https://github.com/esshka/elench/blob/main/docs/offline-replay.md).
   Elench reads the saved response without calling the model or running
   the tools again.

Keep captures private. Existing 0.2 stores work in compatibility mode.
See [inspection, conversion and rollback](https://github.com/esshka/elench/blob/main/docs/release-candidate.md).

## See the memory

Run `elench dashboard` to open the [dashboard](https://github.com/esshka/elench/blob/main/docs/dashboard.md) in a local
browser while the agent works. Select a stale conclusion to trace it back
to the change that made it stale. You can also inspect each generation.
The plugin includes the dashboard.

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

Use separate files for local and model data. Only one process can open a
store at a time. MCP servers in local mode can share a store.

### Conclusions in free text

If an agent omits a source when it saves a conclusion, Elench can miss
the link when that source changes. In model mode, the MCP server can
[track the sources of a conclusion](https://github.com/esshka/elench/blob/main/docs/model-mode.md#sources-of-a-conclusion)
for the agent.

The agent opens a task and reads memory through it. The server records
every item it shows the agent during that task. A change to any of those
items can make the task's conclusions stale. To keep the context small,
the agent names only the items it used in the text. The server cannot
track what the agent reads outside Elench.

In our [test with mock models](https://github.com/esshka/elench/blob/main/benchmarks/NOTEBOOK.md#read-log-of-a-task-with-mock-models-2026-12-21),
the agent omitted the fact that changed. Without a task, it answered
28 of 108 scenarios correctly. With a task, it answered 106 of 108
correctly and made about 30% more rebuild calls.

### Fewer paid rebuilds

In model mode, most rebuilds call a paid model. Pass `ids` to
`recompute_dirty` to [rebuild only the stale conclusions a question needs](https://github.com/esshka/elench/blob/main/docs/model-mode.md#rebuild-only-what-a-question-uses).

In a test with mock models and easy questions, 48 subjects changed.
For the first question, a full rebuild took 94 calls. Rebuilding the
three best matches took 5 calls. Each additional question adds calls.

## Performance

The table shows medians from five release candidate trials on macOS ARM64.
The strict store holds the full graph. The portable lock holds ten bills
and their inputs. Replay reads only the lock package.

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
| Upgrade to 0.4.7 | [Migration](https://github.com/esshka/elench/blob/main/docs/migration.md) |
| Open points and failure cases | [Limits and troubleshooting](https://github.com/esshka/elench/blob/main/docs/limitations.md) |

If you need to return to an earlier version, close the store and back it
up before you upgrade. Older readers cannot open new strict files.

## Contributing

See [Build from source](https://github.com/esshka/elench/blob/main/docs/development.md),
[contributor rules](https://github.com/esshka/elench/blob/main/AGENTS.md)
and the [changelog](https://github.com/esshka/elench/blob/main/CHANGELOG.md).

## License

[MIT](https://github.com/esshka/elench/blob/main/LICENSE)
