# Upgrade to 0.4.7

## Upgrade from 0.4.6

A 0.4.6 store opens in 0.4.7 with no conversion, and 0.4.6 can open a store
that 0.4.7 wrote. Update all Elench programs together. If you have the plugin
for Claude Code or Codex, [update it](plugin.md#update-the-plugin). A search and
a new note are faster in a store with many notes, and the results are the same.

## Upgrade from 0.4.5

A 0.4.5 store opens in 0.4.6 with no conversion, and 0.4.5 can open a store
that 0.4.6 wrote. Update all Elench programs together.

| Existing use | Action |
| --- | --- |
| The plugin for Claude Code or Codex | [Update it](plugin.md#update-the-plugin). It now writes [the session of each note](plugin.md#automatic-notes), and it gives the agent [the last task again](plugin.md#after-a-compaction) after a compaction. |
| A note from an earlier version | It has no `session`. The next version of the note gets one. |

## Upgrade from 0.4.4

A 0.4.4 store opens in 0.4.5 with no conversion, and 0.4.4 can open a store
that 0.4.5 wrote. Update all Elench programs together.

| Existing use | Action |
| --- | --- |
| The plugin for Claude Code or Codex | [Update it](plugin.md#update-the-plugin). It now also saves [a summary of each task](plugin.md#automatic-notes). To stop all automatic notes, set `ELENCH_AUTO_SAVE` to `off`. |
| A note about saved data | Save it again with [its sources](local-mcp.md#sources-of-a-note) in `uses`. Then Elench marks it when they change. |
| A note with sources that version 0.4.4 saves again | It loses its sources. Use 0.4.5 in all sessions. |

## Upgrade from 0.4.3

A 0.4.3 store opens in 0.4.4 with no conversion, and 0.4.3 can open a store
that 0.4.4 wrote. Update all Elench programs together, and close the old
sessions first: a server of version 0.4.3 keeps the store for itself.

| Existing use | Action |
| --- | --- |
| The plugin for Claude Code or Codex | [Update it](plugin.md#update-the-plugin). It now saves [automatic notes](plugin.md#automatic-notes). To stop them, set `ELENCH_AUTO_SAVE` to `off`. In Codex, permit the new hooks with `/hooks`. |
| A document with the name `notes` in local mode | The notes go into this document. Its present records stay. |
| A field with the name `password`, `secret` or `api_key` in local MCP | The server saves `[REDACTED]` and not the value. See [secrets](local-mcp.md#secrets). |

## Upgrade from 0.4.2

A 0.4.2 store opens in 0.4.3 with no conversion, and 0.4.2 can open a store
that 0.4.3 wrote. If you have the plugin for Claude Code or Codex,
[update it](plugin.md#update-the-plugin). Update all Elench programs together:
the [dashboard](dashboard.md) cannot read a store while a server of version
0.4.2 has it open.

## Upgrade from 0.4.1

A 0.4.1 store opens in 0.4.2 with no conversion, and 0.4.1 can open a store
that 0.4.2 wrote. Examine these changes before the first write:

| Existing use | Action |
| --- | --- |
| Facts with different `trust` values | A fact does not replace a fact with more trust, also if it is newer. Give an update the same trust as the fact that it changes, or more. |
| A saved selection or evolution receipt with a conflict between facts of different trust | Verify it with 0.4.1. |
| A saved formula that reads a removed record or field | The refresh continues, and the output has no value. Read `without_value` in the result and `missing` in `elench_get`. See [removed records](local-mcp.md#removed-records-and-fields). |
| A lock with a missing field | Rebuild it with 0.4.2. Version 0.4.1 cannot do it. |
| A store with [rules](local-mcp.md#one-rule-for-all-records) that you open with 0.4.1 | The saved outputs work. Version 0.4.1 does not use the rules for new outputs. |

## Upgrade to 0.4.0

A 0.3.0 store opens in 0.4.0 with no conversion. Local mode, portable
locks and the model cache do not change. The changes are in model mode.

**Version 0.3.0 cannot read all data that 0.4.0 writes.** After a rebuild or
a new conclusion in 0.4.0, a conclusion can have `cites` edges. Version
0.3.0 refuses a generation, a selection trace or a recompute receipt with
such an edge. Its error says that the generation has damaged bytes. The data
is not damaged: open the store with 0.4.0. Keep a backup of the closed store before the first write.

## Upgrade from 0.3.0

| Existing use | Action |
| --- | --- |
| MCP in model mode | No change is necessary. To let the server record the sources, call `elench_begin_task` and give `task`. See [the sources of a conclusion](model-mode.md#sources-of-a-conclusion). |
| `recompute_dirty` or `Engine::recompute` | Read `failed` and `blocked` in the result. One answer that is not usable gives no error now: the conclusion stays out of the context, and the others are rebuilt. |
| A rebuild that cites a part of its sources | The conclusion now keeps all its sources, so more rebuilds can occur. |
| Rust `match` on `EdgeKind` or `GraphError` | Add an arm for `EdgeKind::Cites` and for `GraphError::NotInManifest`. |
| Rust code that makes a `RecomputeReport` | Add `failed` and `blocked`, or `..RecomputeReport::default()`. |
| Rust type that implements `System2Oracle` | No change is necessary. Implement `recompute_from_reads` to know which sources the old text uses. |
| A saved recompute receipt from 0.3.0 | If the model cited only a part of the sources, replay the receipt with 0.3.0. Version 0.4.0 gives a decision mismatch. |

## Upgrade from 0.2.0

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

Use `rollback` to select a prior generation. This preserves
all later data and does not convert the file format. To return to an
older binary, close 0.4.0 and use the backup from before the upgrade.
See [storage](storage.md) and the [changelog](../CHANGELOG.md).
