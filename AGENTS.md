# AGENTS.md

Rules for agents and persons who change this repository.
The design is in [README.md](README.md). Read it first.

## Architecture rules

1. **Package names start with `elench-`.** The directory is `crates/core`, the
   package is `elench-core`. A package named `core` collides with Rust's
   built-in `core` crate.
2. **`elench-core` and `elench-solver` are pure.** No network, no file I/O, no
   async, no clock, no randomness. Their tests run offline.
3. **Dependencies point one way.** `solver` and `store` depend on `core`.
   `runtime` depends on all three. `py-bridge` and `mcp` depend on `runtime`,
   `store` and `core`. Nothing depends on `py-bridge` or on `mcp`.
4. **Hashed bytes are deterministic.** Data that goes into a hash, a cache key,
   a prompt, a solver clause or a stored snapshot uses `BTreeMap`, `BTreeSet`
   or a sorted `Vec<NodeId>`. Do not iterate a `HashMap` there: its order
   changes on each run.
5. **Each model call of the engine goes through `System1Oracle`,
   `System2Oracle` or `EmbeddingOracle`.** The runs of a task can also come
   from a `TaskRunner` that the caller gives: its model calls are the
   caller's. Tests use the mocks. No test calls the network, but a test with
   `#[ignore]` can.
6. **Model versions are pinned.** The version is in the client config and in
   the cache key. Do not use a "latest" alias. Increase the prompt-set version
   of a client when you change one of its prompts. For a prompt of a method
   with a new name, no increase is necessary: the method name is in the cache
   key.
7. **Stored generations are immutable.** A change writes a new generation.
8. **Do not use `salsa` for nodes that do I/O.** It is synchronous. The lazy
   recompute is our own graph walk with a dirty flag.
9. **`DependsOn` and `Supersedes` edges never make a cycle.** The graph
   examines each new edge.
10. **A derived memory declares its manifest.** The manifest is the set of
    `DependsOn` edges of the node. It is never empty.

## Quality gate

A change is completed only when all four commands pass:

```bash
cargo check --workspace
cargo test --workspace
cargo clippy --workspace -- -D warnings
cargo fmt --all -- --check
```

A change to `crates/py-bridge`, or to an engine call that it uses, is completed
only when the Python tests pass too:

```bash
cd crates/py-bridge
uv venv .venv
uv pip install --python .venv/bin/python "maturin>=1.9.4,<2" "pytest>=8"
VIRTUAL_ENV="$PWD/.venv" .venv/bin/maturin develop --uv
.venv/bin/pytest
```

For a benchmark, use `maturin develop --release --uv`.

Two Python tests compare the Python MCP server with the program `elench-mcp`.
They use the newest build in `target/debug` or `target/release`, so run the
Rust gate first. If the tests are skipped, the two servers are not compared.

A change to `benchmarks/` is completed only when its offline tests pass:

```bash
crates/py-bridge/.venv/bin/pytest benchmarks
```

The tests of `elench-py` are in Python only. Its crate has `test = false`, so
the Rust gate links nothing against Python.

## Git

- Make a commit after each step that passes the quality gate.
- Write the commit name in the Conventional Commits format, for example
  `feat(core): add evidence graph`.
- Do not name an AI tool or an AI author in a commit.
- Push only after the user confirms the push in the current turn.

## Language

Write docs, changelog entries, code comments and commit messages in ASD-STE100
Simplified Technical English.

## Changelog protocol

`CHANGELOG.md` uses the [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/)
format. Versions use [SemVer](https://semver.org/). All crates in the
workspace share one version.

### When to write an entry

Add the entry in the same change as the code, under `## [Unreleased]`.

Write an entry when a user of Elench can see the change:

- public Rust or Python API
- behavior of ingest, recompute, solve, rollback or rule evolution
- prompts, thresholds and pinned model versions (they change results)
- on-disk formats and hash inputs

Do not write an entry for a refactor with the same behavior, for tests, for
CI, or for documentation.

### How to write an entry

- One line for each entry.
- Start with the crate in bold: `core`, `solver`, `store`, `runtime`, `py`,
  `mcp`, `cli`.
- Tell the effect for the user, not the implementation.
- Use these sections, in this order, and only the ones that have entries:
  `Added`, `Changed`, `Deprecated`, `Removed`, `Fixed`, `Security`.

```markdown
### Changed
- **runtime**: Early cutoff threshold changed from 0.85 to 0.90.
```

### Flags

Put a flag before the crate name when it applies.

| Flag | Use it when | The entry must also tell |
| --- | --- | --- |
| `BREAKING` | A public Rust or Python API changes in an incompatible way | How to change the code that calls the API |
| `FORMAT` | The way a `NodeId`, an `api_cache` key, a stored snapshot or `context.lock` is encoded or derived changes | Which stored data becomes stale, and what to do with it |

`FORMAT` has its own flag because it makes the API cache and the stored
generations unusable. The cache holds paid API answers, and results from
before the change cannot be reproduced.

A change to the values that go in (prompt text, a threshold, a model pin) is
not `FORMAT`. It is a normal `Changed` entry.

```markdown
### Changed
- **FORMAT** **store**: The `api_cache` key includes the prompt template id. Erase the old cache. Old generations stay readable.
```

### Release

1. Rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD` and add a new empty
   `## [Unreleased]` above it.
2. Set the same version in the workspace `Cargo.toml`, in `plugin/plugin.json`
   and in `plugin/.claude-plugin/plugin.json`.
3. Tag the commit `vX.Y.Z`.
4. Publish the crates: `cargo publish --workspace`.
5. Push the tag before the branch `main`. The workflow
   `.github/workflows/wheels.yml` builds the wheels and uploads them to PyPI as
   `elench-py`. The workflow `.github/workflows/programs.yml` adds the programs
   to the GitHub release.
6. Push `main` when the release has the programs. The plugin on `main`
   downloads them on its first start.

Version number:

- Before `1.0.0`: a `BREAKING` or `FORMAT` entry increases the minor number.
  All other releases increase the patch number.
- From `1.0.0`: a `BREAKING` or `FORMAT` entry increases the major number.
  An `Added` entry increases the minor number. All other releases increase the
  patch number.

A released section is frozen. Correct a wrong statement with a new entry.
