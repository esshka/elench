# Model mode

Use HTTP mode to compare free text, generate a new plan or evaluate
prompt rules. For records and calculations without model calls, use
[local mode](local.md). A model store and a local store need separate
paths.

Rust can record model, embedding and tool calls for [offline replay](offline-replay.md).
The CLI and Python can replay a saved task receipt. Recording is opt-in.

## Select the providers

All model inference is external, through HTTP APIs, behind two traits:
`System1Oracle` and `System2Oracle`. A third trait, `EmbeddingOracle`, gives
text vectors to the optional hybrid retriever. Deterministic mocks serve the
tests. Tests that require live services have the `#[ignore]` attribute.

| Role | Client | Used for |
| --- | --- | --- |
| System 1 | `TypeSafeJevClient`: Jev from TypeSafe, pinned id `jev-1.16.0` | Fast, calibrated, typed judgments (`Choice`, `Score`, `Noul`): edge class, early cutoff, rule routing, score of a run step |
| System 1, with no Jev key | `OpenAiSystem1Client`: a server with the OpenAI chat completions API and structured outputs | The same judgments. Each value is the estimate of a general model. It is not calibrated as a Jev value is |
| System 2 | `OpenAiCompatClient`: a server with the OpenAI chat completions API and structured outputs | Task runs, rebuild of dirty derived memories, rule edits |
| Embeddings, optional | `OpenAiEmbeddingClient`: a server with the OpenAI embeddings API | One vector for each text, for the hybrid retriever |

The Jev client rejects an alias that can move, such as `jev-latest`. The
System 2 client cannot know if a model id can move, so the caller must give a
pinned id. It rejects an empty id. `Cached` wraps an oracle and reads each
answer from the API cache if the same call was made before. The cache key has
the client version, the method name and all arguments. The version of the Jev
client is the model id and a prompt-set version. The version of the System 2
client also has the server URL, `task_temperature` and `extra_body`.

`OpenAiSystem1Client` sends one request for each item of a call, with
temperature 0 and a strict JSON schema. Thus the answer for an item does not
change with the other items of the call. The client rejects a value that is
not in `[0, 1]`, and it divides the four edge probabilities by their sum. It
rejects four edge probabilities with a sum below 0.5, because a division by a
low sum makes a low probability high. Its version has the client kind
(`openai-s1`), a prompt-set version, the server URL, the model id and
`extra_body`. It rejects an empty model id. The sections below say Jev for
System 1.

`OpenAiEmbeddingClient` rejects an empty model id too. It rejects a response
with an empty vector, or with a value that is not a finite number. It also
rejects a vector with a length that is different from `dimensions` or from
the other vectors. Its version has the client kind (`openai-embed`), the
server URL, the model id and `dimensions`.

Each client tries a request again after a connection error, an error while
the body is read, or a timeout (one time). It also tries again after the
statuses 408, 429, 500, 502, 503, 504 and 529.

## Python clients

The examples in this section require credentials. Use a pinned model ID
from your provider. Each alternative assumes a closed engine and the
configuration dictionaries from the first example.

An engine with real oracles. Python gives each endpoint, so a benchmark script
can change the provider with no new build:

```python
import os
import elench

jev_config = {"api_key": os.environ["TYPESAFE_API_KEY"]}
llm_config = {
    "api_key": os.environ["LLM_API_KEY"],
    "model_id": os.environ["ELENCH_LLM_MODEL"],
    "base_url": "https://api.openai.com/v1",
}
engine = elench.Engine.with_http(
    "elench.redb", jev_config, llm_config,
    {"early_cutoff_threshold": 0.85},
)
fact = engine.ingest_fact("The office is in Paris.", "user", 1, 1)
plan = engine.add_derived("Book a train to Paris.", [fact["id"]], 2, 2)
lock = engine.build_context_lock("The user plans a trip.", "Where is the office?")
engine.close()
```

The System 2 dict can have `extra_body`. Its fields go into each request with
no change. Use it for an option that only one server has, for example
`{"provider": {"require_parameters": True}}` on OpenRouter.

For System 1 with no Jev key, give `"kind": "openai"` in the first dict. Then
the dict has the keys of the System 2 dict, but not `task_temperature`:

```python
system1 = {"kind": "openai", "api_key": os.environ["LLM_API_KEY"], "model_id": "a-pinned-model-id"}
engine = elench.Engine.with_http("elench.redb", system1, llm_config)
```

With `embed_config`, the engine uses the hybrid retriever (see
[Retrieval](architecture.md#retrieval)). The dict has `api_key`, `model_id` and, if
necessary, `base_url`, `dimensions`, `rrf_k` and `min_cosine`. Without it,
the retriever is BM25:

```python
embed = {"api_key": os.environ["LLM_API_KEY"], "model_id": "a-pinned-embedding-model-id"}
engine = elench.Engine.with_http("elench.redb", jev_config, llm_config, embed_config=embed)
```

By default, the answers of the model calls go into the engine store. To keep
them in a file of their own, give an `ApiCache`:

```python
cache = elench.ApiCache("api_cache.redb")
engine = elench.Engine.with_http("elench.redb", jev_config, llm_config, None, cache)
print(cache.stats())  # {"hits": ..., "misses": ...}
```

Many engines of one process can use one `ApiCache`. The answers stay when an
engine store is erased, and a second experiment with different thresholds
makes no new call for the same question. Only one process can have the file
open. `cache.close()` releases the file, after each engine that uses the cache
is closed too. `with elench.ApiCache(path) as cache:` closes the cache at the
end.

`Engine.with_mocks(store_path, tables=None, thresholds=None)` makes an engine
that answers from tables and makes no network call. The Python tests use it. With the key
`embeddings` in the tables (a list of `[text, vector]`), the engine uses the
hybrid retriever with these vectors.

## Python method reference

| Method | Result |
| --- | --- |
| `ingest_fact(text, source, event_time, gen_time, trust=1.0, relate=True)` | `id`, `generation`, `edges`, `dirtied` |
| `ingest_batch(facts, gen_time)` | `generation`, and `facts`: one `id`, `edges`, `dirtied` for each fact. Each fact is a dict with `text`, `source`, `event_time` and, if necessary, `trust` and `relate` |
| `add_derived(text, manifest_ids, event_time, gen_time)` | `id`, `generation` |
| `add_conclusion(text, read_ids, cited_ids, event_time, gen_time)` | `id`, `generation`, `dirty`, `manifest_ids`, `cited_ids` |
| `search(query, limit=15)` | `items`, `dirty_ids` |
| `add_rule(text, token_cost, gen_time)` | `id`, `generation` |
| `recompute_dirty(gen_time, ids=None)` | Builds all stale conclusions again, or only `ids` and the stale conclusions that they depend on: see [Rebuild only what a question uses](#rebuild-only-what-a-question-uses). `generation`, `unchanged`, `kept`, `replaced`, `failed`, `blocked`, and `unsourced_numbers`: `id` and `numbers` for each rebuilt memory with a number that none of its sources has |
| `build_context_lock(compact_state, query, max_tokens=None, now=None, history_depth=1)` | `generation`, `active_nodes` (id, kind, text, timestamp, `replaces`: the nodes that the node superseded), `dropped_conflicts`, and the stale conclusions that the query found: `dirty_ids`, `contradicted_ids` |
| `run_task(query, instructions="", max_tokens=None, now=None, history_depth=1, runner=None, runner_version=None)` | `answer`, `steps`, `lock`: one deterministic run of the task with the served context. It changes nothing. `instructions` is text that the run gets after the query: it routes no rule and retrieves no fact |
| `evolve_rules_step(query, goal, evaluator, gen_time, instructions="", runner=None, runner_version=None)` | `v_pre`, `probe`, `evidence`, `edits`, `outcome`, `tries`, `generation` |
| `rules()` | the active rules: `id`, `text`, `trials`, `mean`, `lcb`, `token_cost` for each |
| `prune_rules(max_rules, min_trials, gen_time)` | `retired` (rule ids), `generation` |
| `rollback(target_gen)` | `None` |
| `head_generation()` | a number or `None` |
| `graph_stats()` | `head_generation`, and the counts `nodes`, `facts`, `derived`, `rules`, `retired`, `edges` and `superseded`. `dirty` is the number of nodes that wait for a rebuild |
| `dirty_derived()` | the derived memories that wait for a rebuild, sorted by id: `id`, `text`, `timestamp`, `manifest_ids`, `superseded_dependencies` and `dirty_dependencies` for each |
| `get_node(node_id, history_depth=1)` | all data of one node: `id`, `kind`, `text`, the fields of its kind, `superseded`, `edges` and `replaces` |
| `list_nodes(kind=None, include_superseded=False, limit=50)` | the nodes, the newest first, then in id order: `id`, `kind`, `text`, `timestamp` and `superseded` for each. A rule has no time, so the rules come last. `kind` is `fact`, `derived` or `rule` |
| `cache_stats()` | `hits` and `misses` of the API cache that the engine uses |
| `llm_usage()` | `calls`, `prompt_tokens`, `completion_tokens`, `reasoning_tokens` and `cost` of the System 2 requests of the engine. An answer from the cache is not in the sums |
| `close()` | `None`. It releases the store file. `with Engine.with_http(...) as engine:` closes the engine at the end |

Rules of the binding:

- Each result is a plain dict, a list, a number or `None`. A node id is 64
  hexadecimal characters.
- Each method that can take time releases the GIL while it works. Calls on
  one engine run one after the other.
- `evaluator` is a callable `(answer, steps) -> float` in `[0, 1]`. It must
  not call its engine. An exception in it comes back to the caller.
- `compact_state` routes the rules. `query` retrieves the facts. `now` is
  necessary only if `recency_half_life` is set.
- An unknown key in a config dict is a `ValueError`. A threshold that is out
  of its range is a `ValueError` too.
- One store file can be open in one engine only.

### Rebuild only what a question uses

Most rebuilds of a conclusion call a paid model. If one question is
important at this time, rebuild only its stale conclusions:

```python
lock = engine.build_context_lock("state", "Which train do we take?")
if lock["dirty_ids"]:
    engine.recompute_dirty(now, ids=lock["dirty_ids"])
    lock = engine.build_context_lock("state", "Which train do we take?")
```

- The call also rebuilds the stale conclusions that the named ones use.
- The other conclusions stay stale, and a context leaves them out. But one
  becomes current with no model call if none of its dependencies changed.
- An empty list rebuilds nothing. An id of a fact or of a rule is an error.
- `dirty_ids` comes from a search in the old text. It can miss a conclusion:
  see [the limits](limitations.md#model-mode-and-solver). Call
  `recompute_dirty(gen_time)` with no `ids` to rebuild all.

The best match is first in `dirty_ids`. For fewer calls, give only the
first three: `ids=lock["dirty_ids"][:3]`. The table shows the rebuild calls
after one question, in a test where one fact of each subject changed:

| Subjects in the memory | All stale conclusions | All `dirty_ids` | The first three |
| --- | --- | --- | --- |
| 3 | 6 | 6 | 4 |
| 12 | 24 | 24 | 3 |
| 48 | 94 | 46 | 5 |

- In a small memory, the full list saves nothing, because one common word is
  sufficient for a match. A lower `context_top_k` makes the list shorter.
- The three methods found the correct conclusion for each question. With only
  the first item of the list, about 4 % of the questions had no conclusion.
- Each new question adds rebuilds. After a question about each subject, the
  number of calls is the same as for a full rebuild.
- The test used mock models, and its questions had the words of the
  conclusions. The questions of a real agent can give a worse list. See
  [the test and its limits](../benchmarks/NOTEBOOK.md#rebuild-of-only-the-dirty_ids-with-mock-models-2026-12-25).

## MCP server

`elench-mcp` gives the engine to an agent through the Model Context Protocol
(MCP), version `2025-03-26`. It reads JSON-RPC messages from stdin and writes
the answers to stdout.

```bash
cargo install --locked elench-mcp --version 0.4.3
elench-mcp --local --store .elench/local.redb  # structured data and saved formulas
elench-mcp --mock --store /tmp/elench.redb     # no network call, no API key
elench-mcp --help                              # all flags and variables
```

Use `--local` or `ELENCH_MODE=local` for [local operations](local-mcp.md).
The two servers use the same Rust formula evaluator. The test mode
`--mock` uses simulated model responses. With no mode selection,
the server keeps its HTTP default.

### HTTP and mock tools

| Tool | Does |
| --- | --- |
| `elench_ingest_fact`, `elench_ingest_batch` | Add facts. A batch writes one generation. |
| `elench_begin_task` | Opens a list of the items that one task reads |
| `elench_add_derived` | Adds a conclusion. Its sources are the items that the task read, or the ids that the call gives. |
| `elench_recompute_dirty` | Builds the stale conclusions again: all of them, or only `ids` |
| `elench_build_context_lock` | Selects the context for one task. It changes nothing. |
| `elench_search` | Finds the items for one question. It changes nothing. |
| `elench_add_rule`, `elench_rules`, `elench_prune_rules` | The playbook of rules |
| `elench_rollback` | Moves the head to a stored generation |
| `elench_graph_stats`, `elench_cache_stats` | Counts |
| `elench_list_dirty`, `elench_get_node`, `elench_list_nodes` | Show the stale conclusions, one item with all its data, and a list of items. They change nothing. |

- Each result is the JSON value of the Python method that the tool calls,
  as text and as `structuredContent`. A list is in an object (`rules`,
  `dirty`, `nodes`), and `elench_rollback` gives `head_generation`. A bad
  call is a result with `isError`.
- The resources `elench://graph/stats`, `elench://rules` and
  `elench://graph/dirty` give the same values as their tools.
- The two servers can write a small number in different forms. The Python
  server writes `1e-07` and `5e-05`, and `elench-mcp` writes `1e-7` and
  `0.00005`. The values are the same. All other bytes of the answers are
  the same.
- A call that gives no time uses the time of the call.
- In HTTP mode, `ELENCH_LLM_MODEL` and a key for System 2 are necessary.
  The key is `LLM_API_KEY`. If it has no value, the key is
  `OPEN_ROUTER_API_KEY`, then `OPENAI_API_KEY`. `TYPESAFE_API_KEY` is
  necessary only if System 1 is Jev.
- With `ELENCH_S1_MODEL`, System 1 is a model on a server with the OpenAI chat
  completions API, and `TYPESAFE_API_KEY` is not necessary. The defaults are
  the key and the server of System 2. `ELENCH_S1_MODE` (`jev` or `openai`)
  selects System 1 directly. `ELENCH_S1_EXTRA_BODY` is a JSON object
  that goes into each System 1 request. System 1 does not get the object of
  `ELENCH_LLM_EXTRA_BODY`, because the two servers can be different.
- With `ELENCH_EMBED_MODEL`, the retrieval uses BM25 and the embeddings of a
  server with the OpenAI embeddings API. The defaults are the key and the
  server of System 2. Without it, the retrieval is BM25 only.
  `ELENCH_EMBED_MIN_COSINE` (default 0.25) and `ELENCH_EMBED_RRF_K` (default
  60) set the two values of the hybrid retriever.
- One server can have a store file open at a time. A second server on the
  same file stops with an error that says so. The [dashboard](dashboard.md)
  can read the file at the same time.

### Sources of a conclusion

An agent can forget a source. Then a change of this source does not make the
conclusion stale. With a task, the server records the sources itself:

1. `elench_begin_task` opens a task with a name.
2. Each call with this name in `task` adds the facts and the conclusions of its
   result to the list of the task. These calls are `elench_search`,
   `elench_build_context_lock`, `elench_get_node`, `elench_list_nodes`,
   `elench_ingest_fact` and `elench_ingest_batch`.
3. `elench_add_derived` with this `task` uses the full list as the manifest.
   `manifest_ids` can only add an item to it. `cited_ids` tells which items the
   text uses, and a context takes only these with the conclusion.

- A rule and an item in a `replaces` list are not sources.
- If a source was replaced after the agent read it, the conclusion is dirty from
  the start. If the agent read the replacement too, the conclusion gets the
  replacement as its source.
- The list is in the memory of the server. After a restart or a rollback, a
  call with the old task gives an error. Open the task and read its items again.
- The server records only what its tools show. It does not know what the agent
  read in the conversation or in a file. Record such a fact with `task` first.
- A new fact that replaces no source does not make the conclusion stale, also
  when it is an answer to a query of the task.

`crates/py-bridge/tools/elench_mcp.py` is the same server on the Python
module, with the standard library only. A test runs one session against the
two servers and compares the bytes of their answers.

The instructions of the server give the agent the order of the steps, and
each tool has its own text. No skill is necessary.

The folder [`plugin/`](https://github.com/esshka/elench/blob/main/plugin/README.md) has a plugin for agents: the MCP
server configuration and one rule that tells the agent when to call the
tools. Its README has the setup for Antigravity, Claude Code and Cursor.
