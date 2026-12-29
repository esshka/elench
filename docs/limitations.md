# Limits and troubleshooting

## Private captures

Full traces and [execution receipts](offline-replay.md) can expose
private inputs. A matching replay confirms the recorded decision.
It cannot prove that the original evidence was complete. If a receipt
is missing, check the external outcome before repeating an action.

## Local mode

| Symptom | Action |
| --- | --- |
| The server requests a model key | Start it with `--local`. Without a mode flag or environment setting the default is HTTP. |
| The server starts and waits | This is a stdio server. Connect an MCP client or send one JSON-RPC request per line. |
| Claude Code or Codex has no Elench tools | See [the causes](plugin.md#if-the-agent-has-no-elench-tools). |
| Each Elench call says that the store is open in a program that does not share it | Close the Python program or the server of version 0.4.3 or earlier. |
| A search does not find a note | The search compares words. Use a word of the note, or read the titles in the [dashboard](dashboard.md). |
| A note is old, but it has no mark | Elench compares only the sources in `uses`. See [the sources of a note](local-mcp.md#sources-of-a-note). |
| An automatic note is wrong or absent | See [automatic notes](plugin.md#automatic-notes). |
| You do not know what the agent remembers | Open the [dashboard](dashboard.md). |
| The dashboard says that a program does not share the memory | Close the Python program or a server of version 0.4.2 or earlier. On some network file systems, for example NFS, the dashboard cannot read the store while a server uses it. |
| The database is already open | Stop the other process or choose a different path. Only the MCP servers in local mode can share a store. |
| A result needs recompute | Inspect its manifest. Refresh saved formulas in MCP or register the original callbacks in the application. |
| A bill or a total has no value after a removal | A saved formula needs the field that `missing` names. Ingest the field again, or give the formula a `default`. See [removed records](local-mcp.md#removed-records-and-fields). |
| A patch cannot find a record | Ingest the complete document to add the record. A patch only updates existing IDs. |
| The process loads the whole graph | Check for pending work, a large dependency walk or a checkpoint. See [indexed reads](local.md#indexed-reads-and-patches-after-open). |
| A file change has no effect | Import the document again. The Python adapter reads the file on request. |

The local engine tracks reads through the calculation context. It cannot
observe arbitrary reads from global variables, files or external services.
Record those inputs as fields. Local calculations compare JSON values
and do not infer semantic relationships from prose.

## Model mode and solver

- **Sources outside Elench.** With a task, the server records the items that
  its tools show. It does not know what the agent read in the conversation or
  in a file. The search can also miss a source: then it is not in the list.
- **A new fact that replaces nothing.** It does not make a conclusion stale,
  also when it is an answer to an earlier query of the task.
- **A rebuild that fails each time.** Each `recompute` tries it again and pays
  for the call. There is no limit on the number of tries. If the service has a
  timeout for one conclusion each time, the full pass stops.
- **`dirty_ids` can miss a conclusion.** The search uses the old text of a stale
  conclusion. If only the new text answers the query, the list does not have it. A
  rebuild of all stale conclusions does not have this limit, and it costs more.
- **`dirty_ids` can have too many conclusions.** In a small memory, one common word
  is sufficient for a match. The best match is first in the list. See
  [the measured numbers](model-mode.md#rebuild-only-what-a-question-uses).
- **Exact token budget.** The budget step is greedy. A budget as a SAT
  constraint was too slow: 200 candidates did not finish in 120 s. An ILP
  solver can give an exact result.
- **Equal solutions.** If two selections have the same weight, the SAT solver
  selects one. The result is stable for the same input and solver version.
- **Thresholds.** The edge, early cutoff and rule routing thresholds are not
  calibrated.
- **System 1 on a general model.** `OpenAiSystem1Client` ran against a local
  test server only. The thresholds of the engine come from Jev answers.
- **Hybrid retrieval.** `min_cosine` (0.25) and `rrf_k` (60) are not
  calibrated. The range of the cosine similarity is different for each
  embedding model. `OpenAiEmbeddingClient` ran against a local test server
  only, and no benchmark used the hybrid retriever.
- **System 2 client.** `OpenAiCompatClient` ran against one real server only:
  OpenRouter with `qwen/qwen4-35b-a3b`, from Rust and from Python. It always
  sends a strict JSON schema and a seed, and some providers do not accept
  them.
- **One model id, many providers.** OpenRouter sends one model id to different
  providers. They use different quantizations, so their answers can be
  different. The cache key has the options of `extra_body`, not the provider
  that answered. For a benchmark, select one provider in `extra_body`.
- **Rules with few trials.** The served context gives a rule the weight
  `lcb * routing`. With `ucb_beta = 1.0`, the LCB of a rule with few trials is
  below 0. In a test with two rules, the rule that was not probed stayed out
  of the served context for 12 evolution steps. With `ucb_beta = 0.3`, the
  good rule and the neutral rule stayed in, and the harmful rule dropped out
  after one probe. The benchmarks use 0.2 or 0.3. The default is 1.0.
- **A rule that is never routed stays.** The curator can edit only the rules
  of the task context, and `retire_lowest_lcb_rules` retires only a rule
  with trials. A rule that is never in a context gets no trial, so it is
  never retired.
- **Evolution task.** An `EvalTask` has no state text and no token budget.
  The query routes the rules, and the context of a run has no limit.
- **No stop for a call in progress.** Ctrl-C in Python does not stop a method
  that waits for an HTTP answer.
- **Jev request size.** The questions of one call go into requests of about
  48k tokens or less. The size is an estimate (four bytes for each token),
  and Jev has a limit of 64k tokens for each request.
- **Jev answers change.** Two equal calls gave 0.96 and 0.95. Use the cache
  for each run that must be repeatable.
- **A conflict keeps the newer fact only if the weights are close.** The
  limit is `conflict_recency_margin` (0.1): see [Rules](architecture.md#rules). With a
  larger difference, the more relevant fact stays. The value is not
  calibrated.
- **A conclusion that a newer fact contradicts.** It stays out of each context,
  and a rebuild does not repair it. Record a new conclusion. If the
  `Contradicts` edge is wrong, a correct conclusion is out of the context too.
- **Edges of a rebuilt memory.** Only an ingest (`ingest_fact` or
  `ingest_batch`) asks Jev for `Supports` and `Contradicts` edges. A derived
  memory that `recompute` makes gets none, so a contradiction with it is not
  found.
- **Retained history.** Checkpoints and deltas stay in the file after
  rollback. Graph versions share memory pages until a write changes them.
- **Cache writes in async code.** Each cache write blocks its thread for about
  6 ms.
- **Token estimate.** The context budget counts four characters as one token
  for facts and derived memories.
