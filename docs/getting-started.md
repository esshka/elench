# Getting started

Choose one interface. Python and Rust run in your application. An MCP
client starts the server as a separate process. Local calculations
need no model or network connection after installation.

## Python

Use Python 3.10 or later in a virtual environment. Install the published
wheel for your platform. A source build also needs Rust 1.90 or later,
a C++ compiler and libclang.

```bash
python -m pip install elench-py==0.4.3
```

Run the following program. It creates a temporary store. The same order
costs 200 before the update and 220 after it.

```python
from pathlib import Path
from tempfile import TemporaryDirectory

import elench

with TemporaryDirectory() as folder, elench.Engine.local(Path(folder) / "shop.redb") as db:
    db.ingest("orders", [{"id": "A", "price": 100, "units": 2}])

    @db.derived
    def subtotal(ctx):
        row = ctx.record("orders", "A")
        return row.price * row.units

    print(subtotal())
    db.patch("orders", "A", {"price": 110}, recompute=True)
    print(db.get("subtotal"))
```

Continue with [Python callbacks](python.md) or [file imports](local.md#ingest-full-snapshots).

## Save and inspect a calculation

Use the [strict Python example](reproducible.md#record-a-calculation)
to save an order with its calculation and inputs. To inspect the result
from a terminal, install the CLI and supply the ID returned at capture.

```bash
cargo install --locked elench-cli --version 0.4.3
elench verify order-lock --expect "$LOCK_ID"
elench why total --lock order-lock --expect "$LOCK_ID"
```

## MCP client

For Claude Code and Codex, use the [plugin](plugin.md). For other clients,
follow the steps below.

Install the Rust program with Rust 1.90 or later, a C++ compiler and
libclang. The executable must be on the client's PATH.

```bash
cargo install --locked elench-mcp --version 0.4.3
```

Add the following entry to the client configuration. Replace the path
with an absolute path on the client machine.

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

Ask the client to call `elench_status`. On a new file the mode is
`local` and the head generation is null. To test without a client,
run the [complete stdio session](local-mcp.md#complete-stdio-session).
See [plugin setup](../plugin/README.md) for other client configurations.
To see what the agent saved, open the [dashboard](dashboard.md).

## Rust

In a Cargo project, add the runtime and the JSON library.

```bash
cargo add elench-runtime@0.4.3 serde_json@1
```

Copy the [Rust example](rust.md#track-a-calculation) to `src/main.rs`
and run `cargo run`. It checks both the original and the updated price.

## Keep the data

Use a persistent file path in place of the temporary directory. Only one
engine can open that path at a time. Close the application before you
open the file with another process. Use separate files for model and
local data. See [Migration](migration.md) before upgrading a store.
