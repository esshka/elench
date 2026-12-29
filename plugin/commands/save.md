---
description: Save the facts of this session in the Elench memory
argument-hint: "[what to save]"
disable-model-invocation: true
---

Save this in the Elench memory: $ARGUMENTS

If the line above names nothing, save the facts and decisions of this session
that a later session needs. Do not save secrets, guesses, or data that the
repository already has.

1. Save a decision, a preference, a fix or a fact in words with
   `elench_save_note`, one call for each. If the result has `similar`, and one of
   these notes is an old version, call it again with the ID in `replaces`. If the
   text is about saved fields or outputs, name them in `uses`.
2. For numbers and other fields, call `elench_list_documents`, and
   `elench_keys` for each document that fits. For a record that exists, call
   `elench_patch` with the changed fields and `recompute` set to true.
3. For new records, call `elench_ingest_document` with a new document name. This
   call replaces a full document. Thus, to add a record to a document that
   exists, use its current records from `elench_build_context_lock` and
   `elench_field`, and send all of them again with the new one.
4. Save a number that comes from other saved numbers with `elench_define`, not
   as a fact.

Then tell the user what you saved, in one line for each note or record.
