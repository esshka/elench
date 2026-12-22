# Benchmarks

Scripts that measure Elench against baselines. The model runs use the Python module
`elench`, Jev and one System 2 model on OpenRouter. They use the standard
library only. Only the `index` command of `search_qa.py` uses `pyarrow`.
The records of the benchmark runs, with all results, are in
[NOTEBOOK.md](NOTEBOOK.md).

| File | Content |
| --- | --- |
| [`reproducibility/`](reproducibility/README.md) | Frozen 0.2.0 local cases and a clean reference. No model or API key |
| [`reactive.py`](#reactive-embeddings-offline) | Source walks and reactive vectors. No model or API key |
| [`representations.py`](#four-retrieval-methods-offline) | Four retrieval methods and indexed walks. No model or API key |
| [`ingest.py`](#autonomous-ingest-offline) | Infer links from document changes and check the stored graph and context. No model or API key |
| [`structural.py`](#structural-diff-and-automatic-provenance-offline) | Compare row and cell edits with inferred or recorded dependencies. No model or API key |
| [`local_runtime.py`](#local-engine-replay) | Check the local engine through the installed Python API. No model or API key |
| [`local_scale.py`](#local-engine-scale) | Measure native writes, recompute, RSS and database growth up to 1,000,000 nodes |
| `longmemeval.py` | LongMemEval (`xiaowu0162/longmemeval-cleaned` on Hugging Face) |
| `drm_mini.py` | A small suite for derived memories. It is our own data, not DRM-Bench |
| `drm_mini.jsonl` | The 20 scenarios of the small suite |
| `drm_distractors.jsonl` | Facts and conclusions about other persons and things, for the distractor mode |
| `drm_gen.py`, `drm_templates.py` | The generator of a larger suite for derived memories, and its 12 templates. It is our own data |
| `drm_gen.jsonl`, `drm_gen_distractors.jsonl` | The 168 scenarios of the generated suite, and its 72 distractor groups |
| `drm_gen_run.py` | The run of the generated suite |
| `drm_mock.py` | The ideal mock models of the generated suite |
| `rebuild_probe.py` | The old and the new rebuild prompt on the same requests |
| `stale.py`, `stale_judge.txt` | STALE (`STALEproj/STALE` on Hugging Face): old facts that a new fact makes false without saying so. The judge text is from the authors (MIT) |
| `common.py` | The OpenRouter client with a file cache, the reader, the judge, the table |
| `supersedes_rules.py`, `contradicts_rules.py` | Score candidate rules for a `Supersedes` edge and for a `Contradicts` edge on stored Jev answers |
| `wording_probe.py`, `noul_probe.py` | Compare wordings of the Jev edge classes, and of two Noul questions, on labelled pairs. They call Jev |
| `owner_probe.py` | Compares ways to stop an edge to the same attribute of a different person, on the pairs of the generated suite. It calls Jev |
| `analysis/` | Pairs of facts with the Jev answer and a label from a person |
| `race_qa.py` | BioASQ factoid questions as a task for the rule evolution |
| `search_qa.py` | PaperSearchQA questions for an agent with a search tool |
| `race_split.json`, `search_split.json`, `gdv_split.json` | The question ids of each split of the three suites |
| `gdv.py`, `gdv_docs.py` | GDVBench with text only: the papers from the PMC XML, a search agent and the score |
| `gdv_arms.py` | The rule evolution on GDVBench: the agent of `gdv.py` as the task runner of the engine |
| `results.py`, `results/` | The result files that are in git, and the script that writes them |
| `test_benchmarks.py`, `test_drm_gen.py`, `test_search_qa.py`, `test_gdv.py` | Offline tests. No test calls the network |

## Setup

Build the Python module as a release build, from `crates/py-bridge`:

```bash
uv venv .venv
uv pip install --python .venv/bin/python "maturin>=1.9.4,<2" "pytest>=8"
VIRTUAL_ENV="$PWD/.venv" .venv/bin/maturin develop --release --uv
```

If `import elench` gives `mis-aligned LINKEDIT string pool`, see the Python
section of the README in the repository root.

The keys `TYPESAFE_API_KEY` and `OPEN_ROUTER_API_KEY` come from the environment
or from `.env` in the repository root.

Run each script from the repository root. Use `-I`, because the scripts read
downloaded data:

```bash
PY=crates/py-bridge/.venv/bin/python
crates/py-bridge/.venv/bin/pytest benchmarks
```

## Modes

Each mode gives a memory text to the same reader prompt and the same judge.

| Mode | Memory text |
| --- | --- |
| `full` | All sessions as text. No memory system |
| `rag` | The engine with `ingest_top_k = 0`: no Jev request and no edge. The retriever and the solver select the nodes |
| `elench` | The engine with Jev edges. A superseded fact and a stale conclusion are not in the context |
| `elench-history` | Only in `longmemeval.py`: the store and the lock of `elench`. Each fact also shows the facts that it replaced: `- [date] new fact (replaces [date]: old fact)` |
| `rag-facts-only` | Only in `drm_mini.py`: as `rag`, but no conclusion is stored. The memory has the facts only |
| `elench-missing-edge` | Only in `drm_mini.py` and `drm_gen_run.py`: as `elench`, but no conclusion declares the fact that changes |
| `elench-agent-manifest` | Only in `drm_gen_run.py`: as `elench`, but the System 2 model selects the sources of each conclusion |
| `elench-read-all` | Only in `drm_gen_run.py`: the agent reads the full memory in a task of the MCP server, and the server records it |
| `elench-read-log` | Only in `drm_gen_run.py`: the agent makes search queries in a task, and the server records the results |
| `elench-read-log-missing-edge` | Only in `drm_gen_run.py`: as `elench-read-log`, but the agent does not name the fact that changes |

`rag` and `elench` use the same facts, the same retriever and the same
`context_top_k`. Only the edges are different.

## LongMemEval

```bash
$PY -I benchmarks/longmemeval.py --question-types knowledge-update,multi-session \
    --limit 10 --provider alibaba --run pilot
```

- `--top-k 5,10` gives one result for each number of facts in a context.
  The store of a question is built one time and used for each number.
- `--jev-rate` is the Jev request limit for all workers together (default 12
  requests in one second). Each engine has its own limit, so the script
  gives each worker `jev-rate / workers`.
- The column `answer fact in context` counts the questions with a fact of an
  answer session in the context. With no such fact, the retriever missed.
- The script downloads the file to `benchmarks/data/` if it is not there.
  `--file longmemeval_s_cleaned.json` selects the file with 500 full
  histories.
- For each session, the System 2 model writes short facts. The facts go into
  the engine in time order.
- `--limit` is the number of questions for each question type.
- `--top-k` is the number of facts in one context (default 10).
- `--context-tokens` is the token budget of one context. The default is no
  budget.
- `--thresholds '{"conflict_threshold": 0.85}'` changes engine thresholds.
- `--provider` sends each request to one OpenRouter provider. Find the slug in
  the `tag` field of
  `https://openrouter.ai/api/v1/models/<model id>/endpoints`. Without it,
  different providers with different quantizations can answer.
- `--judge-model` selects the judge. The default is the reader model. The
  official judge is `gpt-4o-2024-08-06`. The judge prompts are the official
  prompts.

The file `longmemeval_oracle.json` has only the sessions with the answer. Thus
`full` is the best possible accuracy there, and the result to read is accuracy
against context tokens.

## The small suite for derived memories

```bash
$PY -I benchmarks/drm_mini.py --provider alibaba --run pilot
```

Each scenario has two sessions. Session 1 gives facts and a conclusion from
them. Session 2 gives a new value of the first fact.

- `SourceUpdate`: a question about the fact. The answer is the new value.
- `DerivedUpdate`: a question about the conclusion. The answer agrees with the
  new value.
- In the six `cosmetic` scenarios, the new value does not change the
  conclusion, and a second conclusion depends on the first one. Early cutoff
  must stop the rebuild there. `rebuild calls` are System 2 calls, and
  `calls saved` are conclusions that became clean with no call.
- `supersedes found` is the part of the scenarios where Jev gave a
  `Supersedes` edge from the new value to the old fact. Without that edge,
  nothing becomes dirty.

To measure early cutoff, run the cosmetic scenarios again with the highest
threshold, and compare `rebuild calls`. With 1.0, only a score of 1 stops a
rebuild:

```bash
$PY -I benchmarks/drm_mini.py --kinds cosmetic --modes elench --run no-cutoff \
    --thresholds '{"early_cutoff_threshold": 1.0}'
```

### Distractor mode

```bash
$PY -I benchmarks/drm_mini.py --provider alibaba --distractors 42 --top-k 5 --run drm-distract
```

Without distractors, a scenario has about 66 tokens of memory, so each mode
gives the reader the new fact and the old conclusion together. With
`--distractors 42`, each scenario also gets 14 groups of two facts and one
conclusion about other persons and things. One group was written for the
scenario, and 13 groups come from other scenarios (the same selection in each
run).
`--top-k 5` gives the context five places.

Then the question about the conclusion can get the old conclusion without the
new fact. The table has two columns for that, for the update scenarios:
`new fact in context` and `old conclusion in context`.

### Missing edge

The agent gives the manifest of a conclusion. The engine does not make sure
that the manifest is full. In the mode `elench-missing-edge`, no conclusion
declares the first fact. The new value supersedes the first fact, but the
conclusion does not become dirty.

```bash
$PY -I benchmarks/drm_mini.py --provider alibaba --distractors 42 --top-k 5 \
    --modes elench,elench-missing-edge --run drm-missing-edge
```

The engine refuses an empty manifest. Thus the mode uses only the scenarios
where the first conclusion has a second fact: 6 of the 14 update scenarios.
`contradicts to conclusion` counts the scenarios where the engine wrote a
`Contradicts` edge from the new value to the first conclusion. This edge keeps
one of the two out of a context. It does not make the conclusion dirty.

## The generated suite for derived memories

```bash
$PY -I benchmarks/drm_gen_run.py --provider alibaba --limit 20 --run gen-pilot
```

`drm_gen.py` makes the scenarios from the 12 templates of `drm_templates.py`.
The templates have five topics: travel, budget, schedule, work and home. Code
calculates each answer. The two data files are in git. This command makes
them again, with the same bytes:

```bash
$PY -I benchmarks/drm_gen.py
```

A scenario has a chain of one, two or three conclusions. The first conclusion
uses two facts. Each later conclusion uses the conclusion before it and one
more fact. The question `derived` is about the last conclusion of the chain.
The question `source` is about the fact that changed. With distractors, the
question `other` is about the conclusion of a different person with the
template of the scenario. No update changes that conclusion.

| Kind | Scenarios | Sessions after session 1 |
| --- | --- | --- |
| `update` | 72 | One new value of the first fact. Each conclusion of the chain changes |
| `multi-update` | 36 | Two new values of the first fact, in two sessions. The engine rebuilds after each session |
| `cosmetic` | 24 | The new first fact changes a detail that no conclusion uses. Early cutoff must stop the rebuild after the first conclusion |
| `control` | 36 | A new value of a fact that no conclusion uses. No conclusion must become dirty |

- `--distractors 42` (the default) gives each scenario 14 groups of two
  facts and one conclusion about other persons. Three groups have the
  template of the scenario: the same attribute of a different person.
- `--top-k 5` (the default) gives the context five places.
- All facts of one session have one event time. Thus a distractor cannot
  supersede a fact of the scenario in session 1.
- `--seed 1` makes new scenarios and distractors with this seed. Use it to test
  a change that came from the failures of the files in git.
- `--limit 20` uses the first 20 scenarios of the file. The file has a mixed
  order, so they are a sample of all kinds.
- `--estimate` prints an estimate of the calls of a run with empty caches,
  and makes no call. Use it before each paid run.
- `--agent-max-tokens 8192` gives the manifest model a higher limit for one
  answer. `--max-tokens` also changes the requests of the engine, so the
  stored rebuild answers are then not read.

In the mode `elench-agent-manifest`, the System 2 model gets one new
conclusion and a numbered list: all facts of session 1, the distractor
conclusions and the earlier conclusions of the chain. It selects the items
that the conclusion uses. That selection is the manifest. An empty selection
is an error row. The distractor conclusions keep the manifest of the
generator.

The three `elench-read-` modes use the real MCP server
(`crates/py-bridge/tools/elench_mcp.py`). The agent opens one task for the
chain. Before each conclusion it reads, and then it records the conclusion with
the items that it selects as `cited_ids`. The manifest is the list of the
server, not the selection. These modes are not in the default list. Give them
with `--modes`. `--search-limit 15` (the default) is the number of items that
one query gives.

`--mock` runs the engine modes with no network call and no key. The mock
models are ideal, but the graph, the BM25 search and the MCP server are the
real ones. Thus it measures which conclusions become stale and how many
rebuild calls occur. It does not measure the answers of a model. The mock
agent makes one query, the text of the conclusion:

```bash
$PY -I benchmarks/drm_gen_run.py --mock --modes elench,elench-missing-edge,elench-read-log
```

The first table has one line for each mode:

- `derived, update`: the correct answers about the last conclusion, for
  `update` and `multi-update`. A gap between two modes comes from this column.
- `stale conclusion in context`: an old conclusion of the chain is in the
  context of that question.
- `chain rebuilt`: each conclusion of the chain got a new text after each
  update.
- `false invalidations`: the `control` scenarios where a conclusion of the
  chain became dirty.
- `rebuild calls, cosmetic` and `calls saved, cosmetic`: as in the small
  suite, for the conclusions of the chain only.
- `rebuild calls, control`: the same for the `control` scenarios. No conclusion
  of a `cosmetic` or `control` scenario changes its meaning, so these calls
  have no use.
- `sources of a conclusion`: the mean size of the manifest in session 1.
- `wrong supersedes`: `Supersedes` edges from a new value to a distractor, or
  to a different fact of the scenario.
- `other person`: the correct answers to the question `other`.
  `wrong edge to the person` counts the scenarios where a new value of the
  user superseded a fact of that person. The two columns after it give the
  correct answers with and without such an edge.
- `manifest recall` and `manifest precision`: the selection of the model
  against the manifest of the generator. A source of a source is not a hit.
- `reaches the change`: the first fact is a source of the last conclusion,
  directly or through the conclusions before it.

- `context tokens, derived update`: the context of that question. The solver
  adds each source of a selected conclusion, so the context of `elench` can
  have more than five lines.

Three more tables give the question about the last conclusion for each kind
and each depth: the correct answers, a stale conclusion in the context and
the new value in the context. The run also prints the paired difference of
three pairs of modes, with its 95 % interval.

A conclusion of this suite needs only its sources. The suite has no
conclusion that needs a different fact after an update (a lookup), because a
rebuild gets only the sources of the manifest.

## Results

Each run writes to `benchmarks/runs/<run>/` (not in git):

| File | Content |
| --- | --- |
| `longmemeval_items.jsonl`, `drm_mini_items.jsonl`, `drm_gen_items.jsonl` | One line for each question and mode: the context, the answer, the verdict, the edges, the provider |
| `longmemeval_summary.json`, `drm_mini_summary.json`, `drm_gen_summary.json` | The tables |
| `longmemeval_hypotheses_<mode>.jsonl` | The input of the official `evaluate_qa.py` |
| `stores/`, `drm_stores/` | One engine store for each question. The folder name has a hash of the configuration |
| `train_<arm>.jsonl`, `eval_<arm>_<split>.jsonl`, `<arm>.redb` | The rule evolution and the search agent: one line for each step or question, and the engine store of an arm |

The caches are in one folder for all runs, `benchmarks/runs/shared/`:

| File | Content |
| --- | --- |
| `llm_cache.sqlite` | The answers of the reader, the judge, the fact extraction and the search agent |
| `api_cache.redb` | The Jev and System 2 answers of all engines. Only one process can open it, so only one benchmark with an engine runs at a time |

A second run with the same configuration reads all answers from the caches. It
makes no paid request and gives the same numbers. A different run pays only
for a request that no run made before. The key of an answer has the model,
the provider, the prompt and the options, not the run name.

`--cache-dir` gives a different folder. The runs from before the shared
folder (2026-12-06) have their caches in `benchmarks/runs/<run>/`. Their
`llm_cache.sqlite` answers are in the shared file, but an `api_cache.redb`
has no merge. To run one of them again with no paid call, give
`--cache-dir benchmarks/runs/<run> --max-tokens 0`. Without the folder,
`s20` makes 51,215 engine calls again.

Each model answer has a limit of 4096 tokens (`--max-tokens`), with its
reasoning. An answer that does not stop before the limit is an error, and
it is not stored. For the engine, the limit is a part of each System 2
request, and thus of the key of each System 2 answer. `--max-tokens 0` gives
the request of a run from before the limit. For the other LLM calls, the
limit is not in the key.

Each script prints the cost of the run at its end:

- the LLM calls that it made and that it read from the cache
- their prompt, completion and reasoning tokens
- the cost that OpenRouter gave
- the sum of the answer times
- the engine calls, and the time of the run

The engine does not give
the token counts of its Jev calls. `race_qa.py` and `gdv_arms.py` print the
tokens of the System 2 calls of their engines.

### Small runs first

A full run is for a result to publish. A run to find a direction is small:

- `search_qa.py` uses 5 turns (`--max-turns`, the RACE code has 10), 8
  workers (`--workers`) and `--limit` for the first questions of a set.
- A training uses `rollout_branches` 2 and `curator_tries` 2. These are the
  defaults of `gdv_arms.py`. For a different script, give them in
  `--thresholds`.
- On dev, run `no-rules` and `elench` first. Run the other arms and the
  test set one time, after `elench` is clearly better than `no-rules` on dev.
- Before a paid run of more than 100 LLM calls, give the estimated number
  of calls and get a confirmation.

### Result files in git

`benchmarks/runs/` is not in git. `benchmarks/results/` is: one small JSON
file for each run and split, `<suite>-<run>-<split>.json`, for plots and for
statistics. A file has no context, no prompt, no question text and no store.
Each suite uses the same keys:

| Key | Content |
| --- | --- |
| `meta` | `suite`, `run`, `split`, `git_commit`, `date`, `model`, `provider`, `jev_model`, `thresholds`, `command`, `notes` |
| `arms` | For each arm or mode: `correct`, `total`, `accuracy`, `context_tokens`, `playbook_tokens`, `rules`, `turns_mean`, `gold_retrieved`, `build_seconds`, `lock_ms`, `store_bytes`, `llm_calls`, `jev_calls`, `errors`, and `extra` for the numbers that only one suite has |
| `trajectory` | Rule evolution only. For each arm, one row for each training step: `step`, `v_pre`, `outcome`, `rules`, `playbook_tokens`, `val_accuracy` |
| `per_question` | `ids`, and for each arm (in `arms`) one list for each number of a question, in the order of `ids`: `correct`, `gold_retrieved`, `tokens`, `turns`, and the lists that only one suite has |
| `playbooks` | Rule evolution only. For each arm, the active rules at the end: `text`, `trials`, `mean`, `lcb`, `token_cost` |
| `comparisons` | GDVBench and the generated suite only. For a pair of arms, the paired difference of the score with its 95 % interval |

A file has 3 to 70 KB. Most of a large file is the rule texts and the
training steps. A number that a run did not record is `null`. A `git_commit`
of a run before version 0.1.0 is a commit of a private history: it is not in
this repository.

`drm_mini.py`, `drm_gen_run.py`, `search_qa.py`, `gdv.py`, the `eval` command of `race_qa.py`
and the `train` and `eval` commands of `gdv_arms.py` write their file at the
end of a run.
`race_qa.py` and `gdv_arms.py` measure one arm in one call, so they add the
arm to the file of the run. The runs that were completed before had no such
file. This command makes their files from `benchmarks/runs/`, with no paid
call:

```bash
$PY -I benchmarks/results.py export
```

It stops if a count is not the count in the tables of
[NOTEBOOK.md](NOTEBOOK.md). For these runs,
`git_commit`, `llm_calls` and `jev_calls` are `null`: the runs did not record
them. The rows of `trajectory` come from a replay of the edits of each
training step. For a run with its stores, the replay must give the stored
rules.

| File | Run |
| --- | --- |
| `drm-mini-drm-distract.json` | The distractor run of the small suite, with `contradicts_threshold` 0.80 |
| `longmemeval-s20-knowledge-update.json` | The 20 full histories with 5 and 10 facts in a context |
| `drm-gen-gen-pilot.json`, `drm-gen-gen-full.json` | The generated suite for derived memories: the first 20 scenarios, and all 168 |
| `drm-gen-gen-other.json` | All 168 scenarios again, with the question about a different person |
| `drm-gen-gen-prompts4.json` | The same run with the prompt set `prompts-4` of the Jev client |
| `race-bioasq-race-test.json` | The rule evolution arms on the 100 test questions |
| `race-bioasq-race-dev.json` | The same playbooks (round 2) on the 40 dev questions |
| `race-bioasq-race-round1-dev.json` | Round 1 on dev, with the faulty curator prompt. Its stores are gone, so a rule has no value |

## Final results

| Result | Section of the notebook |
| --- | --- |
| Small suite for derived memories, distractor mode | [Runs with the rule for updates in the engine (2026-12-05)](NOTEBOOK.md#runs-with-the-rule-for-updates-in-the-engine-2026-12-05) |
| Small suite for derived memories, a conclusion with a missing edge | [A conclusion with a missing edge (2026-12-07)](NOTEBOOK.md#a-conclusion-with-a-missing-edge-2026-12-07) |
| Generated suite for derived memories, 168 scenarios | [Result of all scenarios (2026-12-20, one run)](NOTEBOOK.md#result-of-all-scenarios-2026-12-20-one-run) |
| LongMemEval, 20 full histories | [Full histories with a small context (2026-12-05)](NOTEBOOK.md#full-histories-with-a-small-context-2026-12-05) |
| Rule evolution on BioASQ, test set | [Rule evolution on BioASQ factoid questions (2026-12-05)](NOTEBOOK.md#rule-evolution-on-bioasq-factoid-questions-2026-12-05) |
| Rule evolution on GDVBench, test set | [Rule evolution on GDVBench (2026-12-06)](NOTEBOOK.md#rule-evolution-on-gdvbench-2026-12-06) |

## Reactive embeddings, offline

This pilot needs only Python 3.10 or later and the Rust example below.
It does not use the Python binding, a model, an API key or an API cache.
See the [pilot results](NOTEBOOK.md#reactive-embeddings-results-2026-12-20).

```bash
cargo build --offline --release -p elench-runtime --example reactive_probe
PY=crates/py-bridge/.venv/bin/python
$PY -IB benchmarks/reactive.py --scale --run reactive-final
$PY -IB benchmarks/reactive.py --seed 1 --scale --run reactive-repeat
$PY -IB benchmarks/reactive.py --scale-only --repeats 20 --run reactive-time
cargo test --offline -p elench-runtime --example reactive_probe
```

Run from the repository root with the default Cargo target directory.
The first build needs the workspace dependencies in the local Cargo cache.
The Python script generates new inputs. It sends JSON lines to
`crates/runtime/examples/reactive_probe.rs`. The example uses the Elench
evidence graph and solver in memory. Only the Python script has the answer key.

Each of six groups has 20 pairs. The first question in each world asks
for one of 64 outputs. A swap changes which output is correct in one
world. In the other world, a swap of two other records must leave the
answer unchanged. Depth is 1, 3, 6 or 10. The first step joins two
facts. Each later step has one input. A rate applies to eight outputs.
Each output has a stable label. Only the source records have values.
The input gives the dependencies and the records to replace.

| Method | When and how it gets the score |
| --- | --- |
| `walk` | At query time, take the dot product for each source, then the mean at each dependent in graph order |
| `postings` | The same walk with an inverted index on the source trigrams |
| `max` | The walk with the maximum input score at each step |
| `bm25` | Take BM25 scores of source records from the Elench retriever, then use the mean walk |
| `frozen` | Use the initial mixture for ranking. The graph still selects current evidence |
| `mix` | After a write, update each affected vector. Normalize twice the label vector plus the sum of the input vectors |
| `linear` | After a write, update each affected vector to the mean of its input vectors |
| `indexed-linear` | The linear method with an inverted index on the output trigrams |

All vector methods count overlapping trigrams of lower-case ASCII text
and normalize each input text to unit length. The linear method does not
normalize the mean. The dot product with a mean is the mean of the dot
products. The example checks that both linear methods and both mean walks
give the same ranking and lock on each warm-up query. It checks changed
vectors against a full rebuild. Scores are rounded to ten decimal places
before the tie break by node ID.

For each method, the solver gets the first five outputs with a positive
score, weighted by reciprocal rank, plus their dependencies with weight
zero. The limit is 2,048 bytes of node text, one line end per node. A
pair passes if both locks contain the correct output and all its current
sources. The other queries measure time only.

`--pairs` sets the number of pairs per group. `--seed` changes assignments
and identifiers. `--repeats 0` runs the quality check only. By default
one warm-up and five timed rounds each start from the same initial graph.
The order of the methods rotates. `--reads` selects 1 to 64 reads per
swap (default 10). `--scale` adds six graphs with 100 reads per swap.

The script writes `items.jsonl` and `summary.json` in
`benchmarks/runs/<run>/`. Each timed round in the item file has the build
time, the time for a swap, and the search and full read times for each
query, in ns. The summary uses µs. Full read time includes search and
the solver. The total includes one swap and the reads. Build time is
separate. No time includes disk storage or network calls.

`--scale-only` writes `scale.json` only. It compares the four methods
that have the same ranks. For each of 64 and 1,024 orders, one order
has a gate and 1, 7 or 31 other item codes. Two orders exchange gates.
Each question gives a gate code. The script times the first 1, 10 and
100 reads from the same sequence. The 64-order test repeats the first
36 queries at the end. There is no query cache. The output includes
all samples for the swap and ten reads. The scale test measures time.
It checks that the first query finds the new order and compares all
ranks and locks against the mean walk.

## Four retrieval methods offline

See the [results and limits](NOTEBOOK.md#four-representations-results).
Run from the repository root with Python 3.10 or later.

```bash
cargo build --offline --release -p elench-runtime --example reactive_probe
PY=crates/py-bridge/.venv/bin/python
for seed in 0 1; do
    $PY -IB benchmarks/representations.py --seed "$seed" --run "repr-$seed"
    $PY -IB benchmarks/representations.py --seed "$seed" --diagnostics --run "repr-diag-$seed"
done
```

The script runs the challenge and the original pilot separately. The
challenge has 64 outputs per graph. Each output has 4, 8 or 11 sources.
In two groups the same values have different roles. Two more groups
have six extra fields. The last two have nine extra notes. At depth 10
each note enters the graph one level closer to the output. In each pair
two records exchange all fields that differ. Both worlds have the same
question. Only the scorer has the expected output. Candidate selection,
the solver, the budget and the success test are the same as in the pilot.

| Method | Computation |
| --- | --- |
| `postings` | Index the source trigrams. Take the mean at each step of the walk. |
| `multi` | Store a list of distinct source slots per node. For each query word of at least three characters, find the maximum dot product over the output's sources. Average over words. |
| `sparse` | At each derived node keep up to 16 coordinates of the mean. Select by weight divided by the square root of the initial source frequency, with a minimum frequency of one. Index the output vectors. |
| `roles` | Add a unit coordinate for each explicit `role: value` pair. Match adjacent words in the question. Store means at derived nodes and index the outputs. |
| `query` | Walk the graph with the source index. At each step divide the sum of squared input scores by their sum. Return zero for zero sum. |
| `role-walk` | Use the same role features on the indexed mean walk. |
| `word-walk` | In the extra test, walk the graph once per word with a maximum at each step, then average over words. |

`--diagnostics` adds the word walk and changes both role parsers to
read comma-separated fields of the form `role value` or `value as role`.
The probe checks all warm-up rankings and locks for equality between
the two role methods and between the two word methods when available.

Use `--repeats 0` for quality only. By default the number of timed rounds
equals the number of methods. The script saves `challenge.jsonl`,
`pilot.jsonl` and `summary.json` under `benchmarks/runs/<run>/`.
The time units and the round format are the same as in the pilot.

## Autonomous ingest offline

[Results and limits](NOTEBOOK.md#autonomous-ingest-results).
Run from the repository root with Python 3.10 or later and a local
Cargo cache. The probe makes temporary databases. It does not open
an engine database or an API cache.

```bash
cargo build --offline --release -p elench-runtime --example ingest_probe
PY=crates/py-bridge/.venv/bin/python
$PY -IB benchmarks/ingest.py
$PY -IB benchmarks/ingest.py --controls
cargo test --offline -p elench-runtime --example ingest_probe
```

- [ingest_cases.py](ingest_cases.py) makes the documents and a separate
  reference graph. Each step has one or more sources. Each line has one
  statement. The caller identifies a full snapshot, an addendum or a list
  of notes. Notes follow their possible inputs. The input has no links.
- [local_ingest.py](local_ingest.py) gets the document history in order.
  It assigns an ID to each new line. A snapshot preserves equal lines
  across reorders and retracts missing lines. An addendum leaves unmatched
  lines in place. For each source, match new and old lines one to one,
  with the highest score first. The baseline uses word overlap. The local
  method also reads fields such as `Mia.city = Rome`, `Mia's city is Rome`
  and `The city of Mia is Rome`. For two parsed facts the owner and
  attribute must match. Equal values from simultaneous sources give
  support. Different values give a conflict between simultaneous sources
  or a replacement within a source. A note can refer to earlier fields or
  note names. With no explicit match, use up to two positive word matches.
  Omit a note with no input. The scorer counts its missing edges.
- [ingest_probe.rs](../crates/runtime/examples/ingest_probe.rs) gets only
  the predicted operations. It uses the real graph, store and MaxSAT
  solver. Each fact and note has weight one, with no budget. A removal
  adds a marker that supersedes the old fact. The probe excludes markers
  from the solver and reports these edges as `Retract`. This convention
  is local to the experiment. After each step, save an immutable
  generation, close the store, reopen it and compare the snapshot and
  lock. Use the restored graph for the next step.
- [ingest.py](ingest.py) checks the results. A history passes if all
  edges, current facts and dirty notes are correct at every step and
  each lock contains the expected evidence. Either side of a conflict
  can win. Count links once per history, with direction. Count states
  and locks after each revision except the first. A note can have an
  obsolete source even if its expected text did not change. The added
  text check compares the original and expected notes in the generated
  suite. It does not generate new text.

Results go to `benchmarks/runs/<run>/`. The default is `local-ingest`.
See `summary.json`, `controls.json` and the error files for each method.
A line ID is `revision/source/line`. Revisions start at one and lines
start at zero. An empty source endpoint on a retraction denotes the
marker. The extra controls compare an unrelated addition and a version
that checks the owner's name and uses all prior inputs for a note.

## Structural diff and automatic provenance offline

[Results and limits](NOTEBOOK.md#structural-diff-and-automatic-provenance-results).
Run from the repository root with Python 3.10 or later.

```bash
cargo build --offline --release -p elench-runtime --example ingest_probe
crates/py-bridge/.venv/bin/python -IB benchmarks/structural.py
cargo test --offline -p elench-runtime --example ingest_probe
```

The input consists of two tables with unique string IDs and integer
fields. The common decoder accepts JSON arrays, CSV, simple Markdown
pipe tables and a small YAML subset. The YAML input is a sequence of
flat records with JSON scalar syntax. Empty table cells denote absent
fields. A record keeps its ID across revisions.

- [provenance.py](provenance.py) normalizes the input. A row method
  uses one line per record with the previous local matcher. A cell
  method versions each document, record and field tuple separately.
  A read of an absent field can create an input with the absent state.
  Reading all keys can create an input with the sorted set of row IDs.
- The application reads fields, prior results and sets of keys. The
  reader records inputs between output writes. Each write closes one
  trace. The text methods ignore the trace and use the previous
  dependency matcher. The experiment controls access to the application.
- [provenance_cases.py](provenance_cases.py) supplies the edits, a
  separate specification of the required inputs and an independent
  calculation of each output. The application receives no reference
  links. [structural.py](structural.py) scores actual graph edges,
  dirty nodes and the notes selected by MaxSAT.
- The Rust [probe](../crates/runtime/examples/ingest_probe.rs) applies
  the full test in memory. It also commits and reopens each generation
  of the complete trace for the first seed. Use `--memory` to skip
  that additional storage check. Use `--seeds N` to vary the number
  of initial data sets. The default is eight.
- The sequence test runs the application again after each change. The
  probe uses the new calculations for dirty nodes in graph order.
  It replaces the manifest even when a node keeps its text and ID.
  A change of text creates a new node that supersedes the previous one.

The default output folder is `benchmarks/runs/structural/`. Use
`--run NAME` to change the last part. See `summary.json` and one JSONL
file per method. Each item names the edit and lists stale outputs,
missing unchanged outputs and errors in the dirty set.

## Local engine replay

Build the Python module in release mode as in [Setup](#setup). Run
`crates/py-bridge/.venv/bin/python -IB benchmarks/local_runtime.py`
from the repository root. The script writes the structural cases as
files in a temporary directory. It uses the public file readers, graph,
store, rollback, callbacks and context lock. It checks each manifest
and visible value against the reference before and after recompute.
It prints the number of edits, dirty results, callback executions and
verified values. See the [results](NOTEBOOK.md#local-engine-replay).

## Local engine scale

[Results](NOTEBOOK.md#local-engine-scale). Run from the repository
root on macOS or Linux with a local Cargo cache and Python 3.10 or later.

```bash
cargo build --offline --release -p elench-runtime --example local_scale
PY=crates/py-bridge/.venv/bin/python
$PY -IB benchmarks/local_scale.py
$PY -IB benchmarks/local_scale.py --history
cargo test --offline -p elench-runtime --example local_scale
```

The Python driver starts a new Rust worker for each phase. Each trial
uses a temporary redb file. No service, model or API key is necessary.
The driver alternates the order of graph sizes. Use `--trials N` to
change the default of five trials. Use `--nodes 10000 100000` to set
the sizes. Each must be a multiple of five and at least 1,000.

Add `--patch` to either run to send only changed fields through
`patch` and `patch_many`. Setup still loads complete documents. For
the no-op, supply the same price for one record. The partial run saves
results in a `patch/` subfolder. The two methods use the same inputs
for the calculations and the same checks after edits and at reopen.

Use `--atomic` to save partial edits and results in one generation.
The driver times the entire call and writes results under `atomic/`.
The default and `--patch` runs time the edit and refresh separately.
For the comparison, use the median of the totals from each trial.
The history test keeps the final fee edit separate in all modes so
that the worker can measure the walk on the dirty graph.

Repeat the [atomic patch comparison](NOTEBOOK.md#atomic-local-patches)
with the release worker above.

```bash
for mode in --patch --atomic; do
    $PY -IB benchmarks/local_scale.py --nodes 10000 100000 1000000 "$mode"
    $PY -IB benchmarks/local_scale.py --nodes 10000 100000 1000000 "$mode" --history
done
```

For the [batch recompute comparison](NOTEBOOK.md#batch-recompute),
run both commands with `--atomic` on the baseline `33580ce` and the
batch build. Build the worker at each revision. Set `--run batch-before`
or `--run batch-after` to keep the data separate.

For the [bulk graph and deferred invalidation experiment](NOTEBOOK.md#bulk-graph-mutations-and-deferred-invalidation),
run the same two commands with `--atomic` at `ed967aa`, `c7a7cf9`
and the version with deferred invalidation changes. Use separate run
names. Also run the history test at `33580ce` as an earlier control.
In the history report use the `shared` stage for the fee write alone.
The `order` stage times a separate walk. In the mixed report `shared`
includes the refresh.

For the [memory comparison](NOTEBOOK.md#compact-graph-and-string-interning),
build the worker at `e9a78dc`, `63c5f46` and the release with interned
keys. Run both commands with `--atomic` and separate names, such as
`--run memory-base`, `--run memory-compact` and `--run memory-intern`.
Use `peak_mib.edits` for peak memory during mixed edits and
`stages.open.rss_mib` for memory after opening the initial graph.

For the [lazy loading comparison](NOTEBOOK.md#resolved-symbols-and-lazy-loading),
run both series with `--atomic` at each revision. The worker checks
one bill before loading the full graph. The `open_to_read_ms` and
`reopen_to_read_ms` totals include the first point read. The
`open_to_graph_ms` and `reopen_to_graph_ms` totals include full graph
recovery as well. The driver takes the median after adding the
stages in each trial. On an eager build, graph recovery is already
part of open. Use the worker from `476a104` for the eager baseline
at `1856b5f` to get separate first-read measurements.

For the [adjacency comparison](NOTEBOOK.md#persistent-adjacency-and-lazy-graph-mutations),
run both commands with `--atomic`. For the `75eeced` baseline, use the
driver and worker at `85c76a6`. In the worker's `cold` function,
use `handle.load().unwrap().manifest(...)` and remove the assertion
that the graph is still unloaded after the read. Then run `85c76a6`
and the build with lazy patches without changes. Use different run
names. The main series includes two extra processes on a copy of the
initial file. The first reads the manifest of one bill. The second
patches one price and refreshes both affected outputs. Both times
include opening the file. The original mixed and history workers
still load the complete graph before editing.

For N initial nodes the worker makes N/5 minus one orders. Each has
three fields (price, units, tag) and two results (subtotal and bill).
The subtotal reads price and units. The bill reads its subtotal and
a common fee. Two collection keys and three settings complete the graph.

- The first process ingests both documents and computes all results
  in one batch. Another process opens the store and applies edits.
  The last process reopens the last generation and verifies every bill.
- The normal run checks an identical snapshot, an unused setting,
  one price, about 1% of the prices, then the common fee. Each edit
  uses a full snapshot of the affected document by default.
- The history run changes the unused setting 20 times. After reopening,
  change the common fee. Time an extra call to `recompute_order` on
  the dirty graph before any refresh.
- The driver saves raw samples and summary JSON under
  `benchmarks/runs/local-scale/` and its `history/` subdirectory.
  Stage times exclude record generation, RSS measurements and checks.
  Write times include graph changes and generation commits. The driver
  uses `wait4` for peak RSS and the worker uses `ps` for current RSS.
  If the system blocks `ps`, current RSS is null. File length and
  allocated blocks are separate. Neither measures device write traffic.
