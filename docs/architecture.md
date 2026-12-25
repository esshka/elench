# Architecture

Elench stores source facts and calculated results in a versioned graph.
The local and HTTP engines use the same graph primitives. They use
different methods to choose inputs and calculate results.

## Local update path

1. Ingest compares two snapshots by document, record ID and field name.
   A patch checks only the supplied fields.
2. A calculation reads fields, record lists or previous results. Each
   read adds a direct input to its manifest. The graph stores reverse
   links so a changed input can find its readers.
3. The engine marks the readers and their dependents dirty. A context
   excludes these outputs until they are current.
4. Recompute checks inputs in dependency order. If a calculation returns
   the same JSON value, it keeps its ID and updates its manifest. A
   dependent whose inputs have the same IDs can reuse its value.
5. A saved formula that needs a removed field gets a marker with the name
   of the field. The marker is a current value, so the other outputs
   continue. If the field comes back, the output becomes dirty again.
6. The store writes a generation and its indexes together. Rollback
   selects a previous generation without erasing later versions.

A [rule](local-mcp.md#one-rule-for-all-records) is one formula for all
records of a document. The first read of an output puts the record ID in
the formula and saves a normal formula for this output.

See [local storage and reads](local.md#indexed-reads-and-patches-after-open)
and [the orders example](examples/orders.md).

## Identity and state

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

## HTTP engine

The following sections describe model-assisted operations. For the
local engine, see [Local structured memory](local.md). Jev is one
option for System 1. See [Model mode](model-mode.md).

## Evidence graph

The five edge types are `Supports`, `Contradicts`, `DependsOn`, `Supersedes`
and `Cites`.

`DependsOn` and `Cites` answer two different questions about a conclusion:

- `DependsOn`: what did the conclusion read? A change of one of these nodes
  makes the conclusion dirty.
- `Cites`: what does the text of the conclusion use? A context must take only
  these nodes with the conclusion.

A conclusion has `Cites` edges only if it uses a part of its manifest. With no
`Cites` edge, it uses the full manifest.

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
4. The fact with more trust supersedes the other fact. If the trust is equal,
   the fact with the later event time does. Thus the edge can go from the
   candidate to the new fact: a web page with trust 0.2 does not replace a
   statement of the user with trust 1.0. The new fact then stays in the history,
   and no conclusion becomes dirty.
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
- `Cites` goes only to a node in the manifest.
- `Supersedes` never makes a cycle. A fact that becomes true again is a new
  node with a new timestamp, and it supersedes the fact between.
- `Supports` and `Contradicts` can make cycles.
- `Supersedes(new, old)` marks each direct and indirect dependent of `old`
  dirty.
- A derived memory and all its dependents are marked dirty when it gets a
  `DependsOn` edge to a superseded or dirty node.
- `replace_manifest` replaces all `DependsOn` edges of a derived memory in
  one step and removes its `Cites` edges.
- `clear_dirty` refuses a node that has a dirty or superseded dependency.

Lazy recompute (`recompute`):

1. The engine rebuilds the dirty derived memories in dependency order.
2. If no dependency of a node changed, the node becomes clean with no oracle
   call. This stops the cascade.
3. If a dependency changed, System 2 rebuilds the node from the latest versions
   of its dependencies. If the node has `Cites` edges, System 2 gets the cited
   dependencies and the others in two lists, so that it does not add a
   different subject. It cites the dependencies that the new text uses. The
   new manifest has all the dependencies that System 2 read, not only the cited
   ones: a citation can be missing, and a lost dependency hides a later change.
   The citations become `Cites` edges.
4. Jev compares the old and the new text. At the cutoff threshold or above
   (0.85, not calibrated), the node keeps its id and gets the new manifest.
5. Below the threshold, the new text is a new node that supersedes the old
   node. The dependents are then rebuilt from the new node.
6. If an answer of System 2 is not usable, the node stays dirty. The nodes that
   depend on it stay dirty too, with no call. The report has them in `failed`
   and `blocked`, and the other nodes are rebuilt. An error of the service (no
   connection, a bad key, a rate limit) stops the pass and changes nothing.

A caller can also name the nodes to rebuild (`recompute_only`). The pass then
rebuilds only these nodes and the dirty nodes that they depend on. Each other node
stays dirty, but step 2 also applies to it, because this step makes no call. A
later pass finds the current versions of the dependencies through the `Supersedes`
edges, so no change is lost.

The Python and MCP results name each rebuilt memory that has a number which is in
none of its sources (`unsourced_numbers`). System 2 can invent such a number, or
keep an old one. It can also calculate a correct sum, and a source can write the
number as a word. Thus the engine only reports it. The check reads digits only.

## Retrieval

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

## `context.lock`

The following solver produces an in-memory selection. Elench
can also export a [portable context](context-lock.md) and keep
a separate [execution receipt](offline-replay.md).

The candidates are the nodes that the caller gives a weight. Each candidate is
one boolean variable: true means "in the context".

| Edge | Hard clause |
| --- | --- |
| `Contradicts(a, b)` | `!a \| !b` |
| `Supersedes(new, old)` | `!old` |
| `DependsOn(derived, fact)`, if `derived` has no `Cites` edge | `!derived \| fact` |
| `Cites(derived, fact)` | `!derived \| fact` |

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
  selected only if the dependencies that it cites are candidates.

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

## Rules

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
- A stale derived memory is not a candidate, and it uses none of the
  `context_top_k` places. It is stale if it is dirty, or if a newer fact that
  is not in its manifest contradicts it or one of its sources. A fact with
  less trust than the conclusion does not make it stale. The result names the
  stale ones that the query found.
- For two facts with different event times that contradict, the newer fact
  gets the higher weight if the two weights are close
  (`conflict_recency_margin`) and its trust is not lower.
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

## Engine

`Engine` holds the graph in memory, the store, the two oracles and the
retriever. Each workflow changes a copy of the graph, writes it as a new
generation, and only then replaces the graph. Thus an oracle error leaves the
graph equal to the head generation, and a retry is cheap because the cache has
the answers.

The engine has no clock. The caller gives the time to each workflow.

`Engine::rollback` moves the head of the store to an earlier generation and
loads its graph.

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
