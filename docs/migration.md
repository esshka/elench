# Upgrade to 0.3.0

A 0.2.0 local store works in compatibility mode. To track calculation
definitions, [convert a closed copy](release-candidate.md#migrate-and-roll-back).
Do not point `--strict` at the original database. An old callback has
no verified identity until registration and recalculation.

## Upgrade from 0.1.x

Compatibility mode reads version 2 checkpoints and the existing API cache.
New writes can create version 3 deltas. Old readers cannot read these
deltas. Use a separate file for a new local project.

## Before the first write

1. Close all applications and MCP servers that use the database.
2. Keep a copy of the closed file and any separate model cache.
3. Install the [published packages](getting-started.md). Rust source
   builds require Rust 1.90 or later.
4. Start the existing application against a copy in the same mode.
   Check the head generation and a known result before using the original.

## Select the engine

| Existing use | Action |
| --- | --- |
| HTTP or mock store | Keep the same mode and path. Omit `--local`. |
| New local records | Select `Engine.local`, `LocalEngine::open` or `elench-mcp --local`. Use a new path. |
| Exhaustive Rust matches | Handle `EngineError::LocalStore`, `Oracles::Local` and `Oracles::StrictLocal`. Use `LocalServer` for local modes. |
| Earlier local store without indexes | Allow full recovery for the first write. The next open can use saved indexes. |

Local mode requires structured inputs. It does not convert prose or
model judgments into records. Reimport the original structured data
and supply callbacks or [formulas](local-mcp.md#formulas).

## Return to an earlier state

Use `rollback` to select a prior generation in 0.3.0. This preserves
all later data and does not convert the file format. To return to an
older binary, close 0.3.0 and use the backup from before the upgrade.
See [storage](storage.md) and the [changelog](../CHANGELOG.md).
