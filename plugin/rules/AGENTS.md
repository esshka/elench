# Elench memory

Elench keeps facts, the conclusions made from them, and rules, with versions.
Use its tools when a task has state that continues after this turn.

In local mode, use `elench_ingest_document` for a full snapshot and
`elench_patch` for a field change. Save calculations with `elench_define`.
Use `elench_recompute_dirty` before reading pending outputs, or request
recompute in a patch. Use only current items from `elench_build_context_lock`.

In HTTP and mock modes, follow these steps.

- Before a plan with more than one step, call `elench_build_context_lock`. Use
  only the items in `active_nodes`. An item in a `replaces` list is history, not
  a current fact.
- Record a conclusion, a plan or a summary with `elench_add_derived`. Give the
  ids of the items that it uses in `manifest_ids`. The server refuses a
  conclusion with no manifest. A change to one of these items makes the
  conclusion stale.
- Record the facts of a session with one `elench_ingest_batch` call. One call
  writes one version, so the store stays small.
- After a fact changes, call `elench_recompute_dirty`. Do not use a derived
  memory from before the change until the call is done.
