# Elench memory

Elench keeps facts, the conclusions made from them, and rules, with versions.
Use its tools when a task has state that continues after this turn.

In local mode, before you work on a subject, call `elench_search` with its name.
When the user makes a decision or gives a lasting preference, or when you find a
fact or a fix that a later session needs, call `elench_save_note`. If its result
has `similar`, and one of these notes is an old version, call it again with the
ID in `replaces`. If the text is about saved fields or outputs, name them in
`uses`.

A note with `changes`, or in `stale_notes` of a result, has a source that
changed. It is not a current fact. Compare it with the new value, then save it
again with the same title, also if the text stays the same. If it is wrong and
has no new version, call `elench_forget_note`.

For data with fields, use `elench_ingest_document` for a full snapshot and
`elench_patch` for a field change. Save calculations with `elench_define`.
Use `elench_recompute_dirty` before reading pending outputs, or request
recompute in a patch. Use only current items from `elench_build_context_lock`.

In HTTP and mock modes, follow these steps.

- Before a plan with more than one step, call `elench_build_context_lock`. Use
  only the items in `active_nodes`. An item in a `replaces` list is history, not
  a current fact. If `dirty_ids` has an item, call `elench_recompute_dirty` and
  build the context again. For fewer model calls, give these ids in `ids`:
  then the other items that are still stale stay out of each context. If `contradicted_ids` has an item, a newer fact does
  not agree with it: record a new conclusion.
- At the start of a task, call `elench_begin_task` with a name. Give this name
  as `task` in each later call that has this field. The server then records
  which items you read. For one question, call `elench_search`.
- Record a conclusion, a plan or a summary with `elench_add_derived`. Give
  `task`, and in `cited_ids` the ids of the items that the text uses. A change
  to an item that the task read makes the conclusion stale.
- If you use a fact from the conversation or from a file, record it first with
  the same `task`.
- Record the facts of a session with one `elench_ingest_batch` call. One call
  writes one version, so the store stays small.
- After a fact changes, call `elench_recompute_dirty`. Do not use a derived
  memory from before the change until the call is done.
