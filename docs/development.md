# Build from source

Use Rust 1.90 or later, a C++ compiler and libclang for the SAT solver.
For a published package, see [Getting started](getting-started.md).

For strict local stores and recorded tasks, start with
[reproducible calculations](reproducible.md) and
[offline replay](offline-replay.md).

## Workspace

```text
elench/
├── Cargo.toml        # workspace root
└── crates/
    ├── core/         # elench-core     types, node ids, evidence graph, bandit
    ├── solver/       # elench-solver   context.lock from Weighted MaxSAT
    ├── store/        # elench-store    generations and API cache
    ├── runtime/      # elench-runtime  async orchestration, oracle clients
    ├── cli/          # elench-cli      portable local locks, dashboard
    ├── py-bridge/    # elench-py       PyO3 binding for eval scripts
    └── mcp/          # elench-mcp      MCP server for agents
```

| Crate | Primary dependencies |
| --- | --- |
| `elench-core` | `blake3`, `petgraph`, `serde`, `smallvec` |
| `elench-solver` | `rustsat`, `rustsat-cadical` |
| `elench-store` | `redb`, `postcard` |
| `elench-runtime` | `tokio`, `reqwest`, `governor`, `futures` |
| `elench-cli` | `elench-runtime`, `elench-store`, `serde_json` |
| `elench-py` | `pyo3`, built with `maturin` |
| `elench-mcp` | `serde_json`, `tokio` |

`elench-core` and `elench-solver` are pure: no network, no file I/O, no async.

```bash
cargo test --workspace
```

The build compiles the CaDiCaL SAT solver from source. A C++ compiler is
necessary.

The build script of `pyo3` looks for `python3` on `PATH`. On a computer with
no Python, set `PYO3_NO_PYTHON=1` and `PYO3_BUILD_EXTENSION_MODULE=1` for the
`cargo` commands. The Rust tests link nothing against Python.

The CI runs the quality gate with Rust 1.100.1. A different version of clippy
can have different lints.

The full quality gate is in [AGENTS.md](https://github.com/esshka/elench/blob/main/AGENTS.md#quality-gate).

## Python development

To build the module from the repository and do its tests:

```bash
cd crates/py-bridge
uv venv .venv
uv pip install --python .venv/bin/python "maturin>=1.9.4,<2" "pytest>=8"
VIRTUAL_ENV="$PWD/.venv" .venv/bin/maturin develop --uv
.venv/bin/pytest
```

That is a debug build. For a benchmark, make a release build:

```bash
VIRTUAL_ENV="$PWD/.venv" .venv/bin/maturin develop --release --uv
```

On macOS 27 with Xcode 27.2, a release build sometimes does not load, with the
error `mis-aligned LINKEDIT string pool`. The linker wrote a table at an
offset that the loader refuses. Correct the built file with:

```bash
.venv/bin/python tools/align_macho_strings.py \
    .venv/lib/python3.13/site-packages/elench/elench.abi3.so
```

One Python test calls the real Jev API with the key from the variable
`TYPESAFE_API_KEY` or from `.env`. It makes three small paid requests, and it
runs only on request:

```bash
ELENCH_LIVE_JEV=1 .venv/bin/pytest -k live_jev
```

One more Python test calls Jev and a System 2 model on OpenRouter
(`OPEN_ROUTER_API_KEY` in `.env`). It does a rebuild and one rule evolution
step with paid requests:

```bash
ELENCH_LIVE_LLM=1 .venv/bin/pytest -s -k live_system_2
```

## Documentation

The Markdown guides in `docs/` are the source for the static site.
See [the documentation build](../tools/docs/README.md) for commands
to preview the site and run the examples.

## Contributing

Rules for code changes and for the changelog are in [AGENTS.md](https://github.com/esshka/elench/blob/main/AGENTS.md).
Changes are recorded in [CHANGELOG.md](https://github.com/esshka/elench/blob/main/CHANGELOG.md).

## License

Elench has the [MIT license](https://github.com/esshka/elench/blob/main/LICENSE).
