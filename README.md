# Elench

A local memory and context engine for applications and agents, written in Rust.
Elench tracks which data each calculation reads. When an input changes,
it keeps stale results out of the context until they are current.

The [announcement page](https://esshka.github.io/elench/) gives a short
description, two examples and a comparison with other memory systems.

## Quick start

Use **local mode** for records, calculations and automatic dependency
tracking. The server needs no API key, model or network connection.
Use **HTTP mode** for model judgments and text generation. Jev is an
optional judge in HTTP mode. The embedding service is a separate option.

### Start the local MCP server

Use Rust 1.90 or later and a C++ compiler. From a checkout of this
version, install the program and start it.

```bash
cargo install --locked --path crates/mcp
elench-mcp --local --store .elench/local.redb
```

After publication, use `cargo install --locked elench-mcp --version 0.2.0`
to install from crates.io. The server waits for JSON-RPC on stdin. Stop it before an MCP client
opens the same file. To let the client start the process, use this
configuration and supply an absolute path.

```json
{
  "mcpServers": {
    "elench": {
      "command": "elench-mcp",
      "args": ["--local", "--store", "/absolute/path/to/project/.elench/local.redb"]
    }
  }
}
```

### Try one change

Run this example in a POSIX shell with a fresh store. Each input line
is a complete request. The last response contains a bill of 225.

```bash
elench-mcp --local --store "$(mktemp -d)/example.redb" <<'JSON'
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"example","version":"1"}}}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"elench_ingest_document","arguments":{"document":"orders","records":[{"id":"A","price":100,"units":2,"fee":5}]}}}
{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"elench_define","arguments":{"name":"subtotal","formula":{"op":"multiply","left":{"op":"field","document":"orders","record":"A","field":"price"},"right":{"op":"field","document":"orders","record":"A","field":"units"}}}}}
{"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"elench_define","arguments":{"name":"bill","formula":{"op":"add","left":{"op":"output","name":"subtotal"},"right":{"op":"field","document":"orders","record":"A","field":"fee"}}}}}
{"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"elench_patch","arguments":{"document":"orders","record":"A","fields":{"price":110},"recompute":true}}}
{"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"elench_get","arguments":{"name":"bill"}}}
JSON
```

The first bill is 205. The patch updates both outputs in one generation.
Changing only the fee keeps the subtotal. Each formula stays in the
store across restarts. See the [local MCP guide](docs/local-mcp.md)
for all 18 tools, rollback and recovery. For your own functions, see
[local Python and Rust](#local-structured-memory).

**Upgrade from 0.1.x.** Copy the closed database before the first write
if you need to return to an older reader. Version 0.2.0 reads earlier
checkpoints. An older reader cannot read version 3 deltas. Use separate
paths for local and model stores. The API cache stays valid.

## Agent memory

Usual agent memory (append-only retrieval and a static system prompt) has two
problems:

1. **Stale derived state.** A base fact changes, but the plans and conclusions
   that were derived from it stay in memory and contradict the new fact.
2. **Context inflation and noisy rules.** A prompt playbook that edits itself
   grows with time, and the self-reflection of an LLM is a weak signal for
   which rules to remove.

Elench treats agent memory and prompt rules as a build system and a package
manager treat their data:

- **Content-addressed generations**, as in Nix. Each state is an immutable
  snapshot, each node id is a BLAKE3 hash, and a rollback selects an earlier
  generation.
- **Lazy incremental recompute**, as in Salsa. An update marks the dependent
  derived memories dirty. A dirty node stays out of each context, and it is
  rebuilt only when the caller asks. In model mode a **semantic early cutoff** stops the
  cascade when the new output means the same as the old one.
- **Weighted MaxSAT** for `context.lock`. Before each LLM call, the engine
  solves for the consistent set of facts, derived memories and rules that has
  the highest weight.

> **Status.** All six crates are implemented and tested.
> [benchmarks](https://github.com/esshka/elench/blob/main/benchmarks/README.md) has the results of the benchmark runs:
> LongMemEval, a small suite of our own for derived memories, BioASQ,
> PaperSearchQA and GDVBench. DRM-Bench is not public at this time. See
> [Open points](#open-points).

## Origins

Elench puts the ideas of two papers into one architecture.

- **DUNE**: Ma et al., *DUNE: Keeping Derived Memories Consistent with
  Changing Facts*, [arXiv:2612.03740](https://arxiv.org/abs/2612.03740).
  Evidence is a graph, and an update to a source propagates to the memories
  derived from it. Elench takes the graph and the propagation.
- **RACE**: Chen et al., *RACE: Rule-evolving Agentic Context Engineering*,
  [arXiv:2612.03366](https://arxiv.org/abs/2612.03366). A playbook evolves one
  rule at a time, with tree-structured rollouts, a UCB-guided leave-out
  valuation and gated acceptance. Elench takes the rule pool and its
  valuation.

## Local structured memory

`elench.Engine.local(path)` opens a local store for structured documents.
It needs no network, model, API key or background service. Use a separate
file for a local store. The engine records reads while your functions run.
After an edit, it keeps affected outputs out of the context until they are
current. The store retains the graph, values and dependencies across restarts.
Python uses saved indexes for point reads, manifests and small patches.
Rust callers can use `LocalEngine::open_lazy` for the same operations.
Use `load()` to check the whole graph at startup. See [local memory](docs/local.md)
for the conditions that require full recovery.

```python
import elench

with elench.Engine.local("orders.redb") as engine:
    engine.ingest("orders", [{"id": "A", "price": 100, "units": 3}])

    @engine.derived
    def subtotal(ctx, item):
        row = ctx.record("orders", item)
        return row.price * row.units - row.get("discount", 0)

    @engine.derived
    def total(ctx):
        return sum(ctx.output("subtotal", item) for item in ctx.keys("orders"))

    print(total())  # 300
    engine.ingest("orders", [{"id": "A", "price": 100, "units": 3, "discount": 50}])
    print(engine.dirty_derived())  # subtotal for A, then total
    engine.recompute_dirty()
    print(engine.get("total"))  # 250
    engine.patch("orders", "A", {"price": 120}, recompute=True)
    print(engine.get("total"))  # 310
```

Each ingest replaces a complete named snapshot. Omitted records and
fields are removed. Use `patch` or `patch_many` to set selected fields.
Set `recompute=True` to commit edits and results in one generation.
If a calculation fails, the edits are discarded. To load a file, use
`engine.ingest_document("orders.json")`.
See [Local mode](docs/local.md) for the input formats, the Rust API,
callback rules, recovery and limits.

## Two oracles in HTTP mode

All model inference is external, through HTTP APIs, behind two traits:
`System1Oracle` and `System2Oracle`. A third trait, `EmbeddingOracle`, gives
text vectors to the optional hybrid retriever. Deterministic mocks serve the
tests, so `cargo test --workspace` makes no network call. Two tests with
`#[ignore]` call the real APIs: one for Jev and one for System 2.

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

## Workspace

```text
elench/
├── Cargo.toml        # workspace root
└── crates/
    ├── core/         # elench-core     types, node ids, evidence graph, bandit
    ├── solver/       # elench-solver   context.lock from Weighted MaxSAT
    ├── store/        # elench-store    generations and API cache
    ├── runtime/      # elench-runtime  async orchestration, oracle clients
    ├── py-bridge/    # elench-py       PyO3 binding for eval scripts
    └── mcp/          # elench-mcp      MCP server for agents
```

| Crate | Primary dependencies |
| --- | --- |
| `elench-core` | `blake3`, `petgraph`, `serde`, `smallvec` |
| `elench-solver` | `rustsat`, `rustsat-cadical` |
| `elench-store` | `redb`, `postcard` |
| `elench-runtime` | `tokio`, `reqwest`, `governor`, `futures` |
| `elench-py` | `pyo3`, built with `maturin` |
| `elench-mcp` | `serde_json`, `tokio` |

`elench-core` and `elench-solver` are pure: no network, no file I/O, no async.

```bash
cargo test --workspace
```

The build compiles the CaDiCaL SAT solver from source. A C++ compiler is
necessary.

The build script of `pyo3` looks for `python3` on `PATH`. On a computer with
no Python, set `PYO3_NO_PYTHON=1` and `PYO3_BUILD_EXTENSION_MODULE=1` for the
`cargo` commands. The Rust tests link nothing against Python.

The full quality gate is in [AGENTS.md](https://github.com/esshka/elench/blob/main/AGENTS.md#quality-gate).

## Python

The package `elench-py` on PyPI contains the Python module `elench`:

```bash
pip install elench-py
```

If PyPI has no wheel for your platform, `pip` builds the package from source.
Rust and a C++ compiler are then necessary.

To build the module from the repository and do its tests:

```bash
cd crates/py-bridge
uv venv .venv
uv pip install --python .venv/bin/python "maturin>=1.9.4,<2" "pytest>=8"
VIRTUAL_ENV="$PWD/.venv" .venv/bin/maturin develop --uv
.venv/bin/pytest
```

That is a debug build. For a benchmark, make a release build:

```bash
VIRTUAL_ENV="$PWD/.venv" .venv/bin/maturin develop --release --uv
```

On macOS 27 with Xcode 27.2, a release build sometimes does not load, with the
error `mis-aligned LINKEDIT string pool`. The linker wrote a table at an
offset that the loader refuses. Correct the built file with:

```bash
.venv/bin/python tools/align_macho_strings.py \
    .venv/lib/python3.13/site-packages/elench/elench.abi3.so
```

One Python test calls the real Jev API with the key from the variable
`TYPESAFE_API_KEY` or from `.env`. It makes three small paid requests, and it
runs only on request:

```bash
ELENCH_LIVE_JEV=1 .venv/bin/pytest -k live_jev
```

One more Python test calls Jev and a System 2 model on OpenRouter
(`OPEN_ROUTER_API_KEY` in `.env`). It does a rebuild and one rule evolution
step with paid requests:

```bash
ELENCH_LIVE_LLM=1 .venv/bin/pytest -s -k live_system_2
```

An engine with real oracles. Python gives each endpoint, so a benchmark script
can change the provider with no new build:

```python
import os
import elench

engine = elench.Engine.with_http(
    "elench.redb",
    {"api_key": os.environ["TYPESAFE_API_KEY"]},  # model_id: jev-1.16.0
    {
        "api_key": os.environ["LLM_API_KEY"],
        "model_id": "a-pinned-model-id",
        "base_url": "https://api.openai.com/v1",
    },
    {"early_cutoff_threshold": 0.85},
)
fact = engine.ingest_fact("The office is in Paris.", "user", 1, 1)
plan = engine.add_derived("Book a train to Paris.", [fact["id"]], 2, 2)
lock = engine.build_context_lock("The user plans a trip.", "Where is the office?")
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
[Retrieval](#retrieval)). The dict has `api_key`, `model_id` and, if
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

| Method | Result |
| --- | --- |
| `ingest_fact(text, source, event_time, gen_time, trust=1.0, relate=True)` | `id`, `generation`, `edges`, `dirtied` |
| `ingest_batch(facts, gen_time)` | `generation`, and `facts`: one `id`, `edges`, `dirtied` for each fact. Each fact is a dict with `text`, `source`, `event_time` and, if necessary, `trust` and `relate` |
| `add_derived(text, manifest_ids, event_time, gen_time)` | `id`, `generation` |
| `add_rule(text, token_cost, gen_time)` | `id`, `generation` |
| `recompute_dirty(gen_time)` | `generation`, `unchanged`, `kept`, `replaced` |
| `build_context_lock(compact_state, query, max_tokens=None, now=None, history_depth=1)` | `generation`, `active_nodes` (id, kind, text, `replaces`: the nodes that the node superseded), `dropped_conflicts` |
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

## MCP server

`elench-mcp` gives the engine to an agent through the Model Context Protocol
(MCP), version `2025-03-26`. It reads JSON-RPC messages from stdin and writes
the answers to stdout.

```bash
cargo install --locked --path crates/mcp
elench-mcp --local --store .elench/local.redb  # structured data and saved formulas
elench-mcp --mock --store /tmp/elench.redb     # no network call, no API key
elench-mcp --help                              # all flags and variables
```

Use `--local` or `ELENCH_MODE=local` for [local operations](docs/local-mcp.md).
The two servers use the same Rust formula evaluator. The test mode
`--mock` uses simulated model responses. With no mode selection,
the server keeps its HTTP default.

### HTTP and mock tools

| Tool | Does |
| --- | --- |
| `elench_ingest_fact`, `elench_ingest_batch` | Add facts. A batch writes one generation. |
| `elench_add_derived` | Adds a conclusion with the ids of the items that it uses |
| `elench_recompute_dirty` | Builds the stale conclusions again |
| `elench_build_context_lock` | Selects the context for one task. It changes nothing. |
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
- One process can have a store file open at a time. A second server on the
  same file stops with an error that says so.

`crates/py-bridge/tools/elench_mcp.py` is the same server on the Python
module, with the standard library only. A test runs one session against the
two servers and compares the bytes of their answers.

The instructions of the server give the agent the order of the steps, and
each tool has its own text. No skill is necessary.

The folder [`plugin/`](https://github.com/esshka/elench/blob/main/plugin/README.md) has a plugin for agents: the MCP
server configuration and one rule that tells the agent when to call the
tools. Its README has the setup for Antigravity, Claude Code and Cursor.

## Design

### Identity and state

A node id is the BLAKE3 hash of the immutable content of the node:

| Node | In the id | State (not in the id) |
| --- | --- | --- |
| `SourceFact` | text, source, timestamp | trust |
| `DerivedMemory` | text, timestamp | dirty flag, manifest |
| `Rule` | text | trials, mean reward, token cost, retired flag |

The kind of the node is in the id too. Thus a fact and a rule with the same
text have different ids.

State is not in the id because early cutoff must keep the id of a derived
memory when its manifest changes. If the id changed, each dependent would
change too, and the cascade would not stop.

The timestamp is in the id so that a fact or a derived memory that comes again
with the same text is a new node.

The `DependsOn` edges define the manifest of a derived memory. The local
store also saves a copy in a disposable index for reads after restart.

### Evidence graph

Edges: `Supports`, `Contradicts`, `DependsOn`, `Supersedes`.

Ingest of a new fact (`ingest_fact`):

1. A `CandidateRetriever` selects the top-K nodes. See
   [Retrieval](#retrieval).
2. Jev classifies each pair as `Supports | Contradicts | Supersedes |
   Unrelated`. All pairs go in one Jev call.
3. The engine adds an edge:
   - `Supersedes`, if `Supersedes` plus `Contradicts` is `conflict_threshold`
     (0.9) or more, `Supersedes` is `supersedes_min` (0.5) or more, and the
     two facts have different event times. Jev gets no dates, so it divides a
     true update between the two classes. The engine knows which fact is
     newer. Two facts with the same event time get no `Supersedes` edge.
     A derived memory gets no `Supersedes` edge from a fact: it goes out of
     date through its dependencies, and a rebuild replaces it.
   - If not, `Supports`, if it is the best class and has `edge_threshold`
     (0.5) or more.
   - If not, `Contradicts`, if it is the best class and has
     `contradicts_threshold` (0.8) or more. This value is higher, because a
     `Contradicts` edge takes one of its two nodes out of a context.
4. If a candidate fact has a later event time than the new fact, the
   `Supersedes` edge goes from the candidate to the new fact.
5. The engine writes a new generation.

`ingest_batch` does steps 1 to 4 for each fact of a list, in the order of the
list. Then it writes one generation for the full list. The graph is the same
as after one `ingest_fact` for each fact. Use it for a session of facts
to share one durable commit across the batch.

A fact with `relate = false` skips steps 1 to 3: it gets no edge to an older
node, and Jev is not asked. Use it for text that is not a statement about the
world, such as the advice of an assistant. A later fact can still get an edge
to it.

Rules that the graph enforces:

- A derived memory must have a manifest that is not empty.
- `DependsOn` starts at a derived memory and never makes a cycle.
- `Supersedes` never makes a cycle. A fact that becomes true again is a new
  node with a new timestamp, and it supersedes the fact between.
- `Supports` and `Contradicts` can make cycles.
- `Supersedes(new, old)` marks each direct and indirect dependent of `old`
  dirty.
- A derived memory and all its dependents are marked dirty when it gets a
  `DependsOn` edge to a superseded or dirty node.
- `replace_manifest` replaces all `DependsOn` edges of a derived memory in
  one step.
- `clear_dirty` refuses a node that has a dirty or superseded dependency.

Lazy recompute (`recompute`):

1. The engine rebuilds the dirty derived memories in dependency order.
2. If no dependency of a node changed, the node becomes clean with no oracle
   call. This stops the cascade.
3. If a dependency changed, System 2 rebuilds the node from the latest versions
   of its dependencies. It cites the dependencies that the new text uses.
4. Jev compares the old and the new text. At the cutoff threshold or above
   (0.85, not calibrated), the node keeps its id and gets the new manifest.
5. Below the threshold, the new text is a new node that supersedes the old
   node. The dependents are then rebuilt from the new node.

### Retrieval

A `CandidateRetriever` selects the nodes for an ingest and for a context. It
gives each node a score, and the best node comes first. It selects no rule
and no superseded node.

`Bm25Retriever` is the default. It finds a node only if the node has a word
of the query.

`HybridRetriever` also finds a node that has the meaning of the query and
none of its words. Examples are a paraphrase and a text in a different
language. It is optional, and an `EmbeddingOracle` is necessary for it:

1. It gets a vector for the query and for each node that has no vector yet.
   The texts of these nodes go to the oracle in one call, in id order.
   `Cached` keeps one entry for each text in the API cache. Thus the caller
   pays for a vector one time, and a rollback does not remove it.
2. It makes two lists: the BM25 list, and the nodes in the order of their
   cosine similarity to the query. A node below `min_cosine` (0.25) is not in
   the second list, so a node on a different subject does not become a
   candidate.
3. It makes one list from the two lists with Reciprocal Rank Fusion. The
   score of a node is the sum of `1 / (rrf_k + rank)` over the lists that
   have the node. `rrf_k` is 60, and the best node of a list has rank 1.
   Equal scores are in id order.

The search compares the query with the vector of each node. It uses no index
and no vector database. The vectors are in memory: a generation does not hold
them.

The scores of the hybrid retriever are near to each other. A context divides
each score by the best score. If the best node is first in the two lists, a
node at rank 10 in the two lists has the weight 0.87. A node at rank 1 in one
list has the weight 0.5. BM25 scores have a larger range. Thus, with the
hybrid retriever, `conflict_recency_margin` (0.1) includes more conflicts.

### `context.lock`

The candidates are the nodes that the caller gives a weight. Each candidate is
one boolean variable: true means "in the context".

| Edge | Hard clause |
| --- | --- |
| `Contradicts(a, b)` | `!a \| !b` |
| `Supersedes(new, old)` | `!old` |
| `DependsOn(derived, fact)` | `!derived \| fact` |

Each candidate with a weight above 0 also gets a soft clause. The weight of a
fact or a derived memory comes from relevance, trust and recency. The weight
of a rule comes from its LCB and the Jev routing probability. The solver takes
integer weights, so the score in `[0, 1]` is scaled to an integer.

More hard rules:

- A superseded candidate is never selected. This is also true when the new
  node is not a candidate.
- A dirty derived memory is never selected.
- A retired rule is never selected.
- A node that is not a candidate is never selected. Thus a derived memory is
  selected only if all its dependencies are candidates.

The SAT solver is CaDiCaL, through `rustsat`. The search is core-guided MaxSAT
with the MaxRes rule. Without a token budget, the result has the maximum total
weight. A candidate with weight 0 is selected only if a selected node depends
on it.

A token budget is a hard limit. The caller gives one token cost for each
candidate. The budget step is greedy. It removes the nodes with the lowest
weight for each token until the selection fits. Then it adds back the removed
nodes that fit. The result obeys the limit, but its weight is not always the
maximum.

The result is a `ContextLock`: the generation number, the active node ids, and
the dropped conflicts. A dropped conflict is a pair `(kept, dropped)`.

The solver reads only the edges of the candidates, so the solve time does not
grow with the graph. For a graph of 900 facts and 7164 edges, a context lock
with 10 candidates takes 1.1 ms.

Solve time in a release build, on one development computer:

| Candidates | No budget | With budget |
| --- | --- | --- |
| 200 | 1.8 ms | 2.4 ms |
| 500 | 3.3 ms | 13 ms |
| 2000 | 24 ms | 251 ms |

### Rules

Valuation of a rule, as implemented in `elench-core`:

- Leave-out reward: `q = clip(0.5 + 0.5 * (v_pre - v_sub), 0, 1)`. `v_pre` is
  the score with the rule, `v_sub` is the score without it.
- Mean: a rule with no trials has the neutral mean 0.5. `RewardEstimator`
  selects the update. `SampleMean` is the default. `Ema { alpha }` is the
  moving average `mean = (1 - alpha) * mean + alpha * q`. The first reward of
  a rule sets its mean.
- Bounds: `mean ± beta * sqrt(ln(T + 1) / max(1, trials))`. `T` is the sum of
  trials over all active rules.
- The next rules to probe are the rules with no trial, then the rules with
  the highest UCB. A tie goes to the smallest id.

Routing at run time (`build_context_lock`):

- An active rule is a rule that is not superseded and not retired.
- Jev gives each active rule a probability that it applies to the current
  state. All rules go in one Jev call. The rule weight is that probability
  times the rule LCB. A rule below the routing threshold gets weight 0.
- A fact or a derived memory gets the weight `relevance * trust * recency`.
  The trust of a derived memory is the lowest trust of the facts that it
  depends on, through all levels.
  The relevance comes from the retriever.
- For two facts with different event times that contradict, the newer fact
  gets the higher weight if the two weights are close
  (`conflict_recency_margin`).
- The dependencies of each candidate are candidates too, with weight 0. Then
  the solver makes the `ContextLock`.

Evolution (`evolve_rules_step`), for one task and an `Evaluator` from the
caller:

Each score that measures a playbook (`v_pre`, `v_sub`, `v_post`) comes from
one run with deterministic decoding (temperature 0), as in RACE. Thus a
difference of two scores is an effect of the rules, not of the sampling.
Some models give different runs for an equal request at temperature 0. For
them, `eval_runs` makes each score the mean of some runs, which run at the
same time. `min_gain` is the lowest gain that the gate of step 5 accepts.

Without a runner, one System 2 call makes a run. For a task of many model
calls (an agent with tools), a runner of the caller is necessary: `TaskRunner`
in Rust, or the `runner` callable in Python. The engine gives it the context
text, the task, the decoding and a prefix, and gets the steps and the answer.
A step has a short `text` (for the evaluator, the curator and Jev) and a
`state` (the data that the runner uses to continue after the step). A runner
must not call the engine that calls it.

With a prefix, a run continues after these steps of an earlier run. The
sample runs of step 3 start from some of the first steps of the measured run.
Thus the runs of a step are a tree. In Python, each run goes into the API
cache with the version text of the runner. The text must name each thing that
can change a run. In Rust, `CachedRunner` does this for a runner.

1. The engine solves a `ContextLock` for the task. The task runs one time
   with that context: rules, facts and derived memories. Its score is `v_pre`.
2. The engine selects a group of `max(1, floor(sqrt(M)))` rules from the `M`
   rules of that context. The rules with no trial come first, then the rules
   with the highest UCB. The engine solves the context again without the
   group, and the task runs one time. Each rule of the group gets the same
   leave-out reward.
3. If the task is not solved (`v_pre` below 1), the task runs
   `rollout_branches` times more as sample runs. The branch number is part
   of each request, so the runs are different. These runs are evidence only.
   A solved task gets no sample run.
4. The evidence is a text with the task, the goal, and each run with its
   steps, its answer and its score. Equal first steps of all runs show one
   time. Jev scores each different step one time, all in one call.
   System 2 gets the evidence and the rules of the context of step 1, and
   gives edits: `Add`, `Replace` or `Retire`. It cannot edit a different
   rule. A retired rule stays in the graph, but it is not active, and its
   text cannot come back as a new rule.
5. The edits go to a copy of the graph. The engine solves the context on the
   copy and the task runs one time. The copy becomes a new generation if the
   task scores higher with it (`v_post > v_pre`). Edits that make the token
   cost of the active rules lower are kept also if the score is not lower
   and is above 0. Thus a rule that does not help can be retired. In each
   other case, the edits are dropped. They are never written, so no rollback
   is necessary. A new rule of an accepted edit starts with one trial and the
   mean `clip(0.5 + 0.5 * (v_post - v_pre), 0, 1)`.
6. After edits that are not kept, System 2 gets them with the reason and
   tries again. One step asks System 2 `curator_tries` times at most
   (default 3). A solved task gets one try, because only a shorter playbook
   can be kept for it. The loop stops when System 2 gives no edit, or the
   edits of an earlier try.

The reward update of step 2 is stored also when the edits of step 5 are
dropped. An edit that cannot be applied is a result, not an error, because the
cache gives the same edit again on a retry.

The contexts of these runs give a rule the weight `ucb * routing`, not
`lcb * routing`. The LCB of a rule with few trials is below 0, so with the LCB
no run could measure such a rule. The task query routes the rules and
retrieves the memory. These contexts have no token budget.

Removal after the training (`retire_lowest_lcb_rules`): the caller gives a
number, and the engine retires that many active rules with the lowest LCB. The
RACE paper does this on a finished playbook and calls the LCB a coarse guide
for it. Two limits are ours: a rule with fewer trials than `min_trials` stays,
and a rule with a mean of 0.5 or more stays. A mean of 0.5 is no evidence
against a rule: it is also the result when each run has the score 0.

### Engine

`Engine` holds the graph in memory, the store, the two oracles and the
retriever. Each workflow changes a copy of the graph, writes it as a new
generation, and only then replaces the graph. Thus an oracle error leaves the
graph equal to the head generation, and a retry is cheap because the cache has
the answers.

The engine has no clock. The caller gives the time to each workflow.

`Engine::rollback` moves the head of the store to an earlier generation and
loads its graph.

### Store

The store is one `redb` file with three tables:

| Table | Key | Value |
| --- | --- | --- |
| `generations` | generation number (`u64`) | one immutable generation |
| `meta` | `head_generation` | the number of the head generation |
| `api_cache` | `CacheKey` (32 bytes) | the answer bytes of one model call |

A generation holds the graph, an optional `ContextLock`, the number of its
parent and a timestamp. The caller gives the timestamp: the store has no
clock. The engine stores no `ContextLock`: `build_context_lock` gives the lock
to the caller.

The first generation is a full version 2 checkpoint. Up to 31 version 3
deltas can follow a checkpoint on a branch. The next write makes another
checkpoint. A delta stores the changed nodes and their complete outgoing
edge lists, including replacements of old manifests. The nodes and edges
are sorted by ID. Each delta has a depth byte, a `postcard` payload and
a BLAKE3 checksum. A read follows parent IDs to the checkpoint and merges
the latest changes before validating the graph.

Version 2 generations and API cache entries remain usable without migration.
Older releases cannot read version 3 deltas. Keep a copy before the first
write if an older release must still open the file.

Commit and rollback:

- `commit_generation` writes a new generation and makes it the head. Its
  number is one more than the highest stored number, so a number is never
  used again. Its parent is the head at that time.
- Both engines use `commit_tracked`. After a successful commit, the graph
  and its clones track edits from that generation. The store checks the
  parent ID and the graph's in-memory identity before using the edits.
  For an unrelated graph, the store compares snapshots. If the caller
  removed a node, it writes a checkpoint.
- `rollback` moves the head to an earlier generation, as a Nix rollback does.
  It erases nothing. The later generations stay readable, and a rollback to
  them is possible.

API cache:

- The key is `blake3(model_version, canonical_payload)`, with its own type
  `CacheKey`. A repeated experiment makes no new API calls.
- The first value for a key stays. A second put for the same key changes
  nothing, so a repeated run reads the same answer.

Each write is one durable commit. Times in a release build, on one development
computer:

| Operation | Time |
| --- | --- |
| `cache_put`, 2 kB value | 6 ms |
| `commit_generation`, 6 nodes | 6 ms |
| `commit_generation`, 2000 nodes | 33 ms |
| `generation` (read and restore), 2000 nodes | 4 ms |

## Open points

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
  limit is `conflict_recency_margin` (0.1): see [Rules](#rules). With a
  larger difference, the more relevant fact stays. The value is not
  calibrated.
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

## Contributing

Rules for code changes and for the changelog are in [AGENTS.md](https://github.com/esshka/elench/blob/main/AGENTS.md).
Changes are recorded in [CHANGELOG.md](https://github.com/esshka/elench/blob/main/CHANGELOG.md).

## License

Elench has the [MIT license](https://github.com/esshka/elench/blob/main/LICENSE).
