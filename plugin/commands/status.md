---
description: Show what the Elench memory has, and what is out of date
disable-model-invocation: true
allowed-tools: mcp__plugin_elench_elench__elench_status, mcp__plugin_elench_elench__elench_list_documents, mcp__plugin_elench_elench__elench_list_outputs, mcp__plugin_elench_elench__elench_list_dirty
---

Call `elench_status`, `elench_list_documents`, `elench_list_outputs` and
`elench_list_dirty`. Do not change the memory.

Tell the user in a few lines: the generation, the documents, the number of
outputs, each output that is out of date, and each note in `stale_notes` with its
changed source. If an output is out of date, offer to call
`elench_recompute_dirty`. If a note has a changed source, offer to compare it with
the new value.

If there are no Elench tools, run
`sh "${CLAUDE_PLUGIN_ROOT}/scripts/run.sh" elench doctor --store .elench/local.redb`
and show its lines to the user. If it finds no fault, tell the user to start a
new session.
