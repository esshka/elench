# Elench documentation

Elench tracks the inputs of each calculation. Change one field and see
which results need an update, which can stay in the context and which
version you can restore.

## Choose an interface

- [Python](python.md) Register a function and track its reads.
- [MCP](local-mcp.md) Give an agent a local store and saved formulas. One [rule](local-mcp.md#one-rule-for-all-records) covers all records.
- [Rust](rust.md) Control read scopes, batches and lazy loading.

## Follow a change

Try the [interactive graph](https://esshka.github.io/elench/#local-graph)
or run [the orders example](examples/orders.md). A price change updates
two results. A fee change updates only the bill.

## Guides

| Goal | Start here |
| --- | --- |
| Install a package and verify it | [Getting started](getting-started.md) |
| Import a snapshot and update selected fields | [Local structured memory](local.md) |
| Give Claude Code or Codex a memory | [Agent plugin](plugin.md) |
| See what an agent remembers and what is out of date | [Dashboard](dashboard.md) |
| Restore an earlier version | [Storage and recovery](storage.md) |
| Upgrade an existing installation | [Migration](migration.md) |
| Compare free text and generate plans | [Model mode](model-mode.md) |
| Pay for fewer rebuilds | [Rebuild only what a question uses](model-mode.md#rebuild-only-what-a-question-uses) |
| Understand dependency tracking and context selection | [Architecture](architecture.md) |
| Estimate memory, latency and disk use | [Performance](performance.md) |
| Diagnose an error | [Limits and troubleshooting](limitations.md) |
| Compile and test Elench | [Build from source](development.md) |

## More examples

- [Configuration](examples/configuration.md) follows a change of region and a rollback.
- [Document updates](examples/document-updates.md) replaces a CSV snapshot.
- [Agent memory](examples/agent-memory.md) restarts the MCP server and refreshes a travel plan.

## Reproducible derivations

Use the [compatibility and migration guide](release-candidate.md) to
choose a scope and upgrade a 0.2 store.

- [Reproducible calculations](reproducible.md) bind a value to its definition and direct inputs.
- [Portable context.lock](context-lock.md) transfers a saved selection and its evidence.
- [Offline replay](offline-replay.md) restores a recorded model or tool response.

The [v0.3.0 plan](plans/v0.3.0.md) describes the design. The [release checks](../benchmarks/reproducibility/results-pr09.md) cover all 16 platform pairs for a saved order.
