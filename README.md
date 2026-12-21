# Elench

**Local-first memory for agents and applications.** Elench records which
inputs each calculation reads. When a fact changes, it keeps stale results
out of context and recalculates them on request.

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

## Reproduce a result from source

**Development build 0.3.0-rc.1.** See [compatibility, inspection and rollback](docs/release-candidate.md).
The published packages below are
version 0.2.0. Build from source to try the new recording and replay APIs.

- [Strict calculations](docs/reproducible.md) track the definition and the inputs behind a value.
- [Portable context.lock](docs/context-lock.md) lets another machine verify a selection and rebuild it.
- [Offline replay](docs/offline-replay.md) restores a recorded response without calling the model or tool again.

Try the [two-process Rust example](crates/runtime/examples/offline_replay.rs)
or read the [reproducibility report](benchmarks/reproducibility/results-pr07.md).
Keep exported data private. A replay can reproduce an incorrect decision.

## Quick start

Choose one interface. Local mode runs on your machine without an API
key, model or background service. Installation requires access to the
package registry or a local package cache.

### Python

Use Python 3.10 or later.

```bash
python -m pip install elench-py==0.2.0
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

### MCP server

Use Rust 1.90 or later, a C++ compiler and libclang.

```bash
cargo install --locked elench-mcp --version 0.2.0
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

The local server has 18 tools and three resources. Use
`elench_ingest_document` to supply records and `elench_define` to save
a formula. A saved formula works after a restart. Try the
[complete session](https://github.com/esshka/elench/blob/main/docs/local-mcp.md#complete-stdio-session).

### Rust

In a Cargo project, add the runtime and JSON support.

```bash
cargo add elench-runtime@0.2.0 serde_json@1
```

The [Rust guide](https://github.com/esshka/elench/blob/main/docs/rust.md)
shows a read scope, an atomic patch and a lazy reopen.

## Choose a mode

| Capability | Local | HTTP |
| --- | --- | --- |
| Inputs | Records with stable IDs | Natural-language facts and rules |
| Dependencies | Reads of fields, lists and outputs | Explicit manifests and model judgments |
| Recompute | Application functions or saved MCP formulas | A writer model and a judge |
| Early cutoff | Equal JSON values | Semantic similarity |
| Generations, rollback and context selection | Yes | Yes |
| Model calls | None | Configured providers |

Pass `--local` or set `ELENCH_MODE=local`. Without a mode selection,
MCP starts in HTTP mode. Jev is an optional judge. An OpenAI-compatible
judge can take its place. Embeddings are a separate option. Use
`--mock` for tests with simulated model responses.

## Performance

Median of five release trials on an Apple M1 Max with 32 GiB of RAM.
The first two operations include opening a store in a fresh process.
The OS file cache stayed active.

| Local operation | 10K nodes | 100K nodes | 1M nodes |
| --- | ---: | ---: | ---: |
| Open and read one manifest | 10.43 ms | 27.05 ms | 126.17 ms |
| Open, patch and refresh two outputs | 14.58 ms | 20.84 ms | 69.92 ms |
| Same edit with the graph in memory | 5.03 ms | 4.92 ms | 7.62 ms |
| Peak RSS for the first patch | 9.22 MiB | 27.77 MiB | 173.14 MiB |

At one million nodes, the indexes increased disk allocation after mixed
edits by 66%. A change to a fee with 199,999 readers took 77% longer
with recompute. See [the setup and results](https://github.com/esshka/elench/blob/main/docs/performance.md)
before you size a deployment.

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
| Records, patches and manifests | [Local structured memory](https://github.com/esshka/elench/blob/main/docs/local.md) |
| Providers, retrieval and rules | [Model mode](https://github.com/esshka/elench/blob/main/docs/model-mode.md) |
| Evidence graph, solver and design origins | [Architecture](https://github.com/esshka/elench/blob/main/docs/architecture.md) |
| Checkpoints, deltas and recovery | [Storage](https://github.com/esshka/elench/blob/main/docs/storage.md) |
| Upgrade from 0.1.x | [Migration](https://github.com/esshka/elench/blob/main/docs/migration.md) |
| Open points and failure cases | [Limits and troubleshooting](https://github.com/esshka/elench/blob/main/docs/limitations.md) |

Use separate files for local and model data. One process can open a
store at a time. Back up a closed store before upgrading if you need
to return to 0.1.x. Older versions cannot read version 3 deltas.

## Contributing

See [Build from source](https://github.com/esshka/elench/blob/main/docs/development.md),
[contributor rules](https://github.com/esshka/elench/blob/main/AGENTS.md)
and the [changelog](https://github.com/esshka/elench/blob/main/CHANGELOG.md).

## License

[MIT](https://github.com/esshka/elench/blob/main/LICENSE)
