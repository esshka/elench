# Backlog

This file has the open tasks in the order of work. When a task is completed, write
the result in `benchmarks/NOTEBOOK.md`. Then remove the task from this file.

Before each paid run, get a confirmation from the user. Before each upload, get a
confirmation from the user.

## Public benchmarks

This is the state on 2026-12-22. We submitted no result to a leaderboard.

### BL-001: Run the two tests of the hybrid retriever again

- The run `gen-embed` has 93 errors in 336 results. The run `stale-embed` has 60
  errors in 60 results. The two runs are not valid.
- Do not commit `benchmarks/results/drm-gen-gen-embed.json` from the run with errors.
- Do not release `d02495f` before this task is completed.
- **Completed when**: The two runs have no API error. The rules in the notebook
  section "The hybrid retriever with the better of two places" have an answer.

### BL-002: Complete the search test on the DolphinBench tasks

- The remaining cost is less than $0.01 with the saved vectors. Without them, the
  cost is approximately $0.04.
- This test uses no agent. The query is the text of a task. A task is correct if the
  first k chats include all source chats of its `load_bearing_facts`.
- The table shows the correct tasks for `alex` and `morgan` (400 tasks). The
  embedding model is `openai/text-embedding-3-small`.

  | Search | k = 10 | k = 20 |
  | --- | --- | --- |
  | BM25 | 212 | 256 |
  | Cosine | 200 | 232 |
  | Sum of the two lists (0.4.1) | 235 | 279 |
  | Better of two places (`d02495f`) | 224 | 267 |

- The two rules use the results for all 600 tasks at k = 10. The limit for the sign
  test is p < 0.05.
- **Rule 1** (we wrote it before the first call): `d02495f` passes if it has a minimum
  of 30 correct tasks more than BM25, and the sign test agrees.
- **Rule 2** (we wrote it after the result for 400 tasks): Compare the sum with
  `d02495f`. If the sum is better and the sign test agrees, use the sum for questions
  and the better place for ingest. If not, keep one method.
- **Completed when**: `riley` (200 tasks) has a result, and the two rules have an
  answer.

### BL-003: Do a small DolphinBench test with an agent

- **After**: BL-001 and BL-002. Do this task only if the search is better than BM25.
- [DolphinBench](https://dolphinbench.ai/run/) has 600 tasks and 3 persons. Mem0 owns
  it. The leaderboard gives our run the label "Self-submitted · Unverified".
- Compare `elench` with BM25. Use the same agent and the same tasks.
- Write the rules and the cost before the run.
- The official judge is `gpt-5.6-sol` on Azure. Thus, an Azure account is necessary.
- **Completed when**: The notebook has the result and a decision about BL-004.

### BL-004: Do the full DolphinBench run and submit the result

- **After**: BL-003. Do this task only if `elench` is better than BM25.
- The official runs with GPT 5.6 Luna cost $61 to $346. This cost does not include the
  judge.
- In these runs, Mem0 has 70.7 % and the built-in memory has 65.7 %.
- On 2026-12-22, the leaderboard page showed that the submission service was not
  available.
- **Completed when**: The user approved the upload, and the leaderboard shows the
  result.

### BL-005: Prepare for the next Agent Memory Leaderboard cycle

- [The rules](https://agentmemoryleaderboard.ai/rules) are for cycle 2. The last day
  for materials was 2026-10-31. We found no date for cycle 3.
- Each participant must host an `Add` API and a `Search` API.
- Open-source entries must use `gpt-4o-mini` for LLM parts and `text-embedding-v4` for
  embeddings.
- Ask the organizers if they permit Jev.
- **Completed when**: We know the date and the answer about Jev, and there is a
  decision.

### BL-006: Publish our STALE result

- **After**: BL-001. Do this task only if the result of `elench` is better by the rules.
- We found no submission procedure for [STALE](https://github.com/icedreamc/STALE).
  But we can publish our result.
- In the pilot, `elench` had 17 correct answers of 57, and `rag` had 16.
- The pilot did not use the reader and the judge of the paper. Do not compare its
  result with the paper.
- **Completed when**: The notebook has a run of all 400 cases. The models of this run
  let us compare the result with the paper.

### BL-007: Run DRM-Bench when its data is public

- DRM-Bench is the best match for Elench, because it tests derived memories
  ([arXiv:2612.03740](https://arxiv.org/abs/2612.03740)).
- On 2026-12-22, we found no public data.
- **Completed when**: A run uses the official data and not `drm_mini.jsonl`.

### BL-008: Make a decision about LongMemEval-V2

- [LongMemEval-V2](https://github.com/xiaowu0162/LongMemEval-V2) accepts results through
  a form. The score uses accuracy and speed.
- The histories come from web agents. They include screenshots and have a maximum of
  115M tokens.
- The reader must be `Qwen3.5-9B`, and the judge must be `gpt-5.2`.
- Of all tasks in this file, this one has the most work.
- **Completed when**: There is a cost estimate for the `small` tier and a decision.

## Engine

### BL-009: Give no fact when no fact answers the query

- **After**: BL-001 and BL-002, because they can change the scores of the search.
- A context divides each score by the best score. Thus the best fact always gets the
  full relevance, also when it does not answer the query.
- [MemKernel](https://github.com/flufy3d/MemKernel) gives no memory if its best
  reranker score is below 0.10. We have no score with an absolute scale.
- **Completed when**: A test with queries that have no answer compares an empty context
  with the current one, and there is a decision.
