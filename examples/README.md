# Local examples

Use the 0.4.2 checkout for Rust and the 0.4.2 packages for Python and MCP. Run the commands from
the repository root. Each example creates a temporary store, checks
the results and removes its files on exit.

```bash
python -m pip install elench-py==0.4.2
cargo install --locked elench-mcp --version 0.4.2
```

| Command | What to check |
| --- | --- |
| `python examples/orders.py` | [Two affected outputs, then one](../docs/examples/orders.md) |
| `python examples/configuration.py` | [A change of dependency and rollback](../docs/examples/configuration.md) |
| `python examples/document_updates.py` | [CSV changes and the context](../docs/examples/document-updates.md) |
| `python examples/agent_memory.py` | [Persistent MCP formulas](../docs/examples/agent-memory.md) |
| `cargo run --locked --manifest-path examples/rust/Cargo.toml` | [A lazy update in Rust](../docs/rust.md) |

The first three programs need only the Python package. The agent
example uses the Python standard library and the `elench-mcp` executable
on PATH. The Rust example has its own Cargo workspace and lock file.
Installation needs access to the registry or a populated local cache.
After installation no model, API key or external service is necessary.
