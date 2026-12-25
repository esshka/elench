---
description: Show what the Elench memory has, and what is out of date
disable-model-invocation: true
allowed-tools: mcp__plugin_elench_elench__elench_status, mcp__plugin_elench_elench__elench_list_documents, mcp__plugin_elench_elench__elench_list_outputs, mcp__plugin_elench_elench__elench_list_dirty
---

Call `elench_status`, `elench_list_documents`, `elench_list_outputs` and
`elench_list_dirty`. Do not change the memory.

Tell the user in a few lines: the generation, the documents, the number of
outputs, and each output that is out of date. If an output is out of date,
offer to call `elench_recompute_dirty`.

If there are no Elench tools, run
`sh "${CLAUDE_PLUGIN_ROOT}/scripts/run.sh" elench-mcp --help`. If it gives an
error, show the error to the user. If it does not, tell the user to close other
sessions in this project, because one of them can have the memory open, and to
start a new session.
