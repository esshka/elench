# Benchmark notebook

The records of the benchmark runs of Elench, in time order. The manual for the
scripts is in [README.md](README.md).

Each section is a record of the work on its date. A later section can replace
a statement of an earlier section.

## First pilot (2026-12-05)

Run name `pilot-v2`. Reader, judge and fact extraction: `qwen/qwen4-35b-a3b` on
the provider `alibaba`. Jev `jev-1.14.0` with the prompt set `prompts-3`.
Thresholds: `supersedes_threshold = 0.85`, `context_top_k = 10`. The judge is
not GPT-4o, so do not compare these numbers with published numbers.

### LongMemEval

15 `knowledge-update` questions from `longmemeval_oracle.json`, 47 facts for
each question:

| Mode | Correct | Context tokens | Build time for each question |
| --- | --- | --- | --- |
| `full` | 15 of 15 | 7280 | - |
| `rag` | 14 of 15 | 354 | 0.6 s |
| `elench` | 14 of 15 | 352 | 12.6 s |

`elench` is equal to `rag` here, in accuracy and in tokens. The two modes need
5% of the context tokens of `full` and lose one question.

- The reader gets the date of each fact and the instruction to use the newest
  value. With that, an old value in the context did not cause a wrong answer,
  so the edges had nothing to add. In 10 questions the two contexts were
  equal.
- The one wrong answer is the same in the two modes. The fact with the gold
  answer was in the context. The fact extraction changed "last month" to a
  date, and the reader then selected a trip that a different fact called
  "recent".
- A person read all 45 answers against the gold answers. Each verdict of the
  judge was correct.

The edges that Jev gave, with a label from a person for each pair:

| Edge | Count | Correct | Wrong |
| --- | --- | --- | --- |
| `Supersedes` | 7 | 4 | 3 |
| `Contradicts` | 11 | 5 | 6 |

- The 3 wrong `Supersedes` edges are all of one type: two different lists of
  recommendations of the assistant about the same subject.
- Each question has one pair of facts that is the update of the question. Jev
  gave `Supersedes` to that pair in 1 of 15 questions and `Contradicts` in 1
  of 15. In 13 questions the pair got no edge. In 2 of these 13, a different
  new fact got a `Contradicts` edge to the old fact.
- In each of the 5 dropped conflicts, the solver dropped the old fact. That is
  not a rule of the solver: it keeps the fact with the higher weight.
- With the prompt set `prompts-2`, the result was 13 of 14 correct (one
  question failed on a network error) and 4 `Supersedes` edges.

15 questions show that the pipeline works. They do not show a difference
between `rag` and `elench`. A difference of one or two questions is noise.

### Small suite for derived memories

20 scenarios:

| Mode | SourceUpdate | DerivedUpdate (14) | Derived, cosmetic (6) | `Supersedes` found | Context tokens |
| --- | --- | --- | --- | --- | --- |
| `full` | 20 of 20 | 14 of 14 | 6 of 6 | - | 66 |
| `rag` | 20 of 20 | 14 of 14 | 6 of 6 | 0 of 20 | 72 |
| `elench` | 20 of 20 | 13 of 14 | 6 of 6 | 17 of 20 | 57 |

- The suite is too easy for the reader. It calculates the new conclusion from
  the new fact, also when the old conclusion is in the context. Thus the
  baselines have no error.
- The one error of `elench`: System 2 wrote a wrong date into the rebuilt
  conclusion (26 May, the gold answer is 25 May), and the reader used it. A
  stored conclusion that is wrong is worse than no conclusion.
- With the prompt set `prompts-2`, Jev found the edge in 12 of 20 scenarios,
  and `elench` had 12 of 14 on DerivedUpdate. In the two failures Jev gave
  `Contradicts`, and the solver dropped the new fact.
- Early cutoff: in the 3 cosmetic scenarios with an edge, the first
  conclusion kept its text and its id, and the second conclusion became clean
  with no System 2 call (3 calls made, 3 saved). The model gave the old text
  again, so the Jev comparison was not necessary. With
  `early_cutoff_threshold = 1.01`, the scenarios with an edge gave the same
  result. Thus this suite does not measure the cutoff by Jev.
- A new run on new stores is not fully repeatable, because Jev answers near
  the threshold change: 14 of 14 on DerivedUpdate in one run and 13 of 14 in
  the next, and the edge in 3 of 6 cosmetic scenarios and then in 2 of 6. A
  second run on the same stores gives the same numbers and makes no paid
  request.

### One question of the large file

One `knowledge-update` question of `longmemeval_s_cleaned.json` (run name
`s-probe`), to see the cost of a full history:

| Measure | Value |
| --- | --- |
| Facts | 910 |
| Fact extraction | approximately 3 minutes |
| Build time, `rag` | 8 s |
| Build time, `elench` | 217 s |
| Jev items asked | 7244 |
| Store file, `elench` | 143 MB |
| Store file, `rag` | 109 MB |
| Edges | 824 `Supports`, 16 `Contradicts`, 6 `Supersedes` |

The two modes gave the correct answer with the same context of 340 tokens.

The store was large because each `ingest_fact` wrote one full generation of
the graph. The script uses `ingest_batch` now: one generation for each
session. The same question again (run name `s-probe2`):

| Measure | One generation for each fact | One generation for each session |
| --- | --- | --- |
| Store file, `elench` | 143 MB | 8.9 MB |
| Store file, `rag` | 109 MB | 8.9 MB |
| Build time, `elench` | 217 s | 182 s |
| Build time, `rag` | 8 s | 6 s |

The build time of `elench` is now the time of the 910 Jev requests, one after
the other. For the 500 questions that is approximately 25 hours with one
worker, and 4.5 GB of stores.

### Why the update pairs got no edge

Each of the 15 questions has one pair of facts that is its update (selected by
a person). The tool `edge_probe` reads the Jev answer for a pair from the API
cache of a store. It makes no paid request:

```bash
cargo run --release -p elench-runtime --example edge_probe -- pairs.json
```

| Cause | Pairs |
| --- | --- |
| Retriever miss: the old fact was not a candidate for the new fact | 0 of 15 |
| Jev gave `Supersedes` at 0.85 or more: an edge | 1 of 15 |
| Jev gave `Supersedes` from 0.70 to 0.84 | 8 of 15 |
| Jev gave `Supersedes` from 0.50 to 0.69 | 3 of 15 |
| Jev gave `Supersedes` below 0.50 | 3 of 15 |

- The retriever is not the problem here. BM25 with `ingest_top_k = 8` sent
  each pair to Jev.
- The `Supersedes` values of the 15 pairs: 0.94, 0.84, 0.84, 0.83, 0.79, 0.78,
  0.75, 0.74, 0.72, 0.64, 0.63, 0.52, 0.31, 0.31, 0.21. For 11 of the 15
  pairs, `Supersedes` plus `Contradicts` is 0.90 or more: Jev sees the
  conflict, but it cannot know which statement is newer.
- Of the 3 pairs below 0.50, one got a `Contradicts` edge (0.68). For the
  other two, Jev gave `Unrelated` the highest value (0.47 and 0.48).

All 5122 Jev answers of the pilot, by the `Supersedes` value:

| `Supersedes` at or above | All pairs | Two statements of the assistant | Two facts of the same day |
| --- | --- | --- | --- |
| 0.85 | 7 | 4 | 4 |
| 0.70 | 78 | 59 | 60 |
| 0.60 | 139 | 116 | 109 |
| 0.50 | 237 | 208 | 187 |

A lower threshold alone gives many wrong edges: most pairs with a high value
are two recommendations of the assistant in one session. With two more
conditions (the two facts have different dates, and no fact is a statement of
the assistant), a person labelled the pairs that stay:

| `Supersedes` at or above | Edges | Correct | Update pairs found |
| --- | --- | --- | --- |
| 0.85 (the rule at this time, with no condition) | 7 | 4 | 1 of 15 |
| 0.70, with the two conditions | 13 | 13 | 9 of 15 |
| 0.60, with the two conditions | 17 | 16 | 11 of 15 |
| 0.50, with the two conditions | 20 | 17 | 12 of 15 |

## Rules for a `Supersedes` edge

`supersedes_rules.py` scores candidate rules on stored Jev answers, with no
paid request. A person labelled each pair that a rule selects: correct means
that the new fact makes the old fact out of date. The rules were frozen in a
commit before the holdout questions were read.

- `later`: the new fact has a later event time than the old fact. Two facts of
  one session have the same time.
- `conflict`: `Supersedes` plus `Contradicts`. Jev gets no dates, so it
  divides a true update between these two classes.
- "Assistant out": no edge if one of the two facts is a statement of the
  assistant. The script finds such a fact by the word "assistant" in its text.
  The engine has no such field.

Pilot set (15 questions, the rules came from this set) and holdout set (15
new questions). "Found" is the number of update pairs of the questions that
got the edge:

| Rule | Pilot: correct of edges | Pilot: found | Holdout: correct of edges | Holdout: found |
| --- | --- | --- | --- | --- |
| `supersedes >= 0.85` (the engine at this time) | 4 of 7 | 1 of 15 | 5 of 13 | 4 of 14 |
| `later`, `supersedes >= 0.85` | 3 of 3 | 1 of 15 | 4 of 4 | 4 of 14 |
| `later`, `supersedes >= 0.70` | 13 of 18 | 9 of 15 | 10 of 15 | 8 of 14 |
| `later`, `supersedes >= 0.60` | 16 of 30 | 11 of 15 | 14 of 27 | 10 of 14 |
| `later`, `conflict >= 0.90`, `supersedes >= 0.50` | 13 of 17 | 9 of 15 | 16 of 18 | 12 of 14 |
| `later`, `conflict >= 0.90`, `supersedes >= 0.30` | 14 of 19 | 10 of 15 | 17 of 22 | 12 of 14 |

The same rules with the statements of the assistant out:

| Rule | Pilot: correct of edges | Pilot: found | Holdout: correct of edges | Holdout: found |
| --- | --- | --- | --- | --- |
| `later`, `supersedes >= 0.85` | 3 of 3 | 1 of 15 | 4 of 4 | 4 of 14 |
| `later`, `supersedes >= 0.70` | 12 of 12 | 9 of 15 | 7 of 7 | 7 of 14 |
| `later`, `supersedes >= 0.60` | 15 of 16 | 11 of 15 | 10 of 10 | 9 of 14 |
| `later`, `conflict >= 0.90`, `supersedes >= 0.50` | 12 of 13 | 9 of 15 | 11 of 11 | 11 of 14 |

- The condition `later` removes most wrong edges of a plain threshold: at
  0.70, 60 of the 78 pilot pairs and 61 of the 76 holdout pairs are two facts
  of one session. Those pairs have no label, but most are two lists of
  recommendations of the assistant.
- On the holdout set, the conflict score is better than a plain threshold of
  0.70: more edges are correct (16 of 18 against 10 of 15), and it finds more
  update pairs (12 against 8). On the pilot set the two are equal.
- Most wrong edges of the rules with `later` have a statement of the
  assistant in them. With those statements out, each rule in the table has
  one wrong edge or none.
- One holdout question has no update pair: the fact extraction did not write
  the old value as a fact. Two update pairs of the holdout set got a low
  `Supersedes` value (0.28 and 0.16), so no rule finds them.
- The holdout run with the engine rule of this time: `full` 15 of 15, `rag`
  14 of 15, `elench` 14 of 15, as in the pilot.

## Distractor run (2026-12-05)

Run name `drm-distract`: 42 distractors for each scenario, 5 places in the
context, the engine rule of this time for `Supersedes` (0.85), the same
models as the pilot.

| Mode | SourceUpdate | DerivedUpdate (14) | Derived, cosmetic (6) | New fact in context | Old conclusion in context | Context tokens |
| --- | --- | --- | --- | --- | --- | --- |
| `full` | 20 of 20 | 14 of 14 | 6 of 6 | 14 of 14 | 14 of 14 | 771 |
| `rag` | 20 of 20 | 6 of 14 | 6 of 6 | 6 of 14 | 14 of 14 | 121 |
| `elench` | 20 of 20 | 14 of 14 | 6 of 6 | 14 of 14 | 0 of 14 | 123 |

- `rag` is wrong in each of the 8 scenarios where the new fact is not in the
  five places. The context has the old conclusion, and the reader repeats it.
- `elench` rebuilt the conclusion in 13 of the 14 update scenarios. The
  rebuilt conclusion cites the new fact, so the solver puts the new fact into
  the context with it, also when the retriever did not select it. In the
  other scenario, Jev gave a `Supersedes` edge from the new fact to the old
  conclusion, so the old conclusion left the context with no rebuild.
- **Wrong edges to distractors.** The new fact of a scenario got 22
  `Supersedes` edges: 17 to the old fact, 1 to the old conclusion, and 4 to a
  distractor. Each of the 4 is the same attribute of a different person or
  thing: the gym membership of Paul, the wifi password of the office. Jev
  gave them 0.88 to 0.98. No question asks about a distractor, so the
  accuracy does not show this damage. With the conflict rule of the section
  above, the counts are 20, 3 and 6. The condition `later` does not remove
  these edges.
- `full` is correct with 6 times the context tokens.
- Jev found the `Supersedes` edge in all 14 update scenarios and in 3 of the 6
  cosmetic scenarios. In those 3, early cutoff saved 3 of 6 System 2 calls.
- This is one run of 14 scenarios that we wrote. Jev answers near the
  threshold change between runs.

## Runs with the rule for updates in the engine (2026-12-05)

The engine has the rule `later`, `conflict >= 0.90`, `supersedes >= 0.50` for
two facts. A fact does not supersede a conclusion. `longmemeval.py` gives the
statements of the assistant no edge step (`relate = false`). The models and
the provider are the same as in the pilot.

### LongMemEval, `knowledge-update`

| Run | Mode | Correct | Context tokens | `Supersedes` edges | Correct edges | Questions with an edge for the update |
| --- | --- | --- | --- | --- | --- | --- |
| `holdout` (15 questions) | `full` | 15 of 15 | 7055 | - | - | - |
| | `rag` | 14 of 15 | 356 | - | - | - |
| | `elench` | 13 of 15 | 348 | 11 | 11 | 11 of 14 |
| `pilot-v3` (the 15 pilot questions, new fact extraction) | `full` | 15 of 15 | 7280 | - | - | - |
| | `rag` | 13 of 15 | 367 | - | - | - |
| | `elench` | 13 of 15 | 375 | 12 | 12 | 10 of 15 |

- The engine edges of the holdout run are the edges that `supersedes_rules.py`
  selected offline: 11 edges, each with the label correct.
- No `Supersedes` edge goes from a user fact to an earlier statement of the
  assistant, in the two runs.
- The two runs also have 6 `Contradicts` edges. By the label of a person, 3
  are true updates and 3 are doubtful. One goes from a user fact to an earlier
  statement of the assistant: there the solver dropped the user fact and kept
  the advice of the assistant. (The two facts are 75 days apart. An earlier
  text of this note said "in the same session", which was wrong.)
- The edges of `pilot-v3` have new fact texts, so a person read them again:
  12 of 12 are true updates.
- **An edge can make an answer wrong.** Two questions ask about the change
  itself: "did I switch to more water or less?" and "how many engineers did I
  lead when I started, and how many now?". The old value is superseded, so it
  is not in the context, and `elench` is wrong where `rag` is correct. In one
  other question, `elench` is correct and `rag` is wrong, because the old
  value is gone.
- The accuracy of `elench` is not higher than the accuracy of `rag` on these
  questions. With dates in the context, the reader selects the newest value
  without help.

### Small suite for derived memories, distractor mode

Run name `drm-distract`, 42 distractors, 5 places in the context:

| Mode | SourceUpdate | DerivedUpdate (14) | Derived, cosmetic (6) | New fact in context | Context tokens |
| --- | --- | --- | --- | --- | --- |
| `full` | 20 of 20 | 14 of 14 | 6 of 6 | 14 of 14 | 771 |
| `rag-facts-only` | 20 of 20 | 8 of 14 | 2 of 6 | 8 of 14 | 97 |
| `rag` | 20 of 20 | 6 of 14 | 6 of 6 | 6 of 14 | 121 |
| `elench` | 20 of 20 | 14 of 14 | 6 of 6 | 14 of 14 | 123 |

- `rag-facts-only` stores no conclusion. It is correct when the retriever
  gives the new fact, and wrong in the other 6 update scenarios. It fails 4
  of the 6 cosmetic questions, because the facts for the conclusion are not
  in the five places.
- With the new rule, Jev found the update edge in 20 of 20 scenarios (17
  before). Early cutoff saved 6 of 12 System 2 calls in the 6 cosmetic
  scenarios.
- 3 `Supersedes` edges go from the new fact to a fact about a different
  person or thing. Before, there were 4 such edges, and 2 of them went to a
  conclusion of a distractor.
- The second run of each script was free: 4365 engine calls came from the
  cache of the run and 9 were made.

## History of a replaced fact (2026-12-05)

A superseded fact is never active, so a question about a change had no old
value. `build_context_lock` now gives, for each active node, the nodes that it
replaced. The mode `elench-history` writes them into the line of the new fact.
The solver and the lock are the same as for `elench`.

| Run | Mode | Correct | Context tokens |
| --- | --- | --- | --- |
| `holdout` | `rag` | 14 of 15 | 356 |
| | `elench` | 13 of 15 | 348 |
| | `elench-history` | 14 of 15 | 373 |
| `pilot-v3` | `rag` | 13 of 15 | 367 |
| | `elench` | 13 of 15 | 375 |
| | `elench-history` | 14 of 15 | 397 |

- The two questions about a change are correct now: "did I switch to more
  water or less?" and "how many engineers did I lead when I started, and how
  many now?". No other answer changed.
- The cost is 24 and 22 tokens for each question (7 % and 6 %). 11 of 15
  questions have one line with a history, in each run.
- The one wrong answer that stays in each run is wrong in `rag` too. The
  context names the gold value, but no fact in the context says it directly
  (for example, that the user bought the 70-200mm lens).
- The history is not in the token budget of the lock: `max_tokens` counts the
  active nodes only.
- A wrong `Supersedes` edge shows a fact that is still true with the label
  "replaces".
- These runs use the prompt set `prompts-3`, and they made no Jev request.

## Probe of the Jev wording (2026-12-05)

`wording_probe.py` asks Jev about 150 labelled pairs with three wordings of the
edge classes, and applies the rule of the engine. It changes nothing in the
engine. The results are in `analysis/wording_probe.json`.

- `engine`: the wording of the engine at this time (prompt set `prompts-3`).
- `entity`: plus "the same attribute of a different person, place or entity
  does not supersede" and "is unrelated".
- `owner`: `Supersedes` is "different values for the same attribute of the
  same person or thing", plus the same two sentences without the word "place".

| Pairs | `engine` | `entity` | `owner` |
| --- | --- | --- | --- |
| `drm_mini` updates found | 20 of 20 | 20 of 20 | 20 of 20 |
| Wrong edges to a distractor of the scenario (a different person or thing) | 6 of 60 | 3 of 60 | 3 of 60 |
| LongMemEval updates found, user facts | 23 of 30 | 20 of 30 | 24 of 30 |
| LongMemEval wrong edges, user facts | 1 of 3 | 1 of 3 | 1 of 3 |
| LongMemEval updates found, with a statement of the assistant | 7 of 8 | 7 of 8 | 5 of 8 |
| LongMemEval wrong edges, with a statement of the assistant | 7 of 29 | 6 of 29 | 3 of 29 |

- `owner` is the best of the three: it finds the most updates of user facts,
  and it has half of the wrong edges to a different person or thing.
- `entity` loses 3 updates of user facts. One is a painting that moved from
  the living room to the bedroom: the word "place" makes a change of place
  look unrelated.
- The 3 wrong edges that stay with `owner` are the wifi password of the home
  against the wifi password of the office (2 edges), and a dentist
  appointment of the user against a dentist appointment of a child.
- This is one run. A value near a threshold changes between runs, so a
  difference of one or two pairs is not a result.

### More probe runs, and the order of the JSON keys

Jev does not give the same answer two times. Run 2 repeats run 1 with no
change: a probability moved by 0.18 at most, and the decision of the rule
changed for 9, 2 and 6 of the 150 pairs (`engine`, `entity`, `owner`).

**Runs 1 and 2 did not ask Jev in the way of the engine.** The engine sends
the keys of each JSON object in sorted order, so the criteria go as
`contradicts`, `supersedes`, `supports`, `unrelated`. The probe sent them as
`supports`, `contradicts`, `supersedes`, `unrelated`. The answer of Jev
changes with this order. Two pairs of the holdout run show it (five or more
requests for each range):

| Pair | Value | Wording | In the engine store | Probe order | Engine order |
| --- | --- | --- | --- | --- | --- |
| "wore the sneakers for the sixth time" against "owns new sneakers" | `contradicts` | `prompts-3` | 0.49 | 0.30 to 0.42 | 0.49 to 0.56 |
| | | `owner` | 0.55 | 0.33 to 0.40 | 0.52 to 0.60 |
| "attended five sessions" against "went to three sessions" | `supersedes` | `prompts-3` | 0.53 | 0.65 to 0.66 | 0.54 to 0.62 |
| | | `owner` | 0.39 | 0.47 to 0.54 | 0.38 to 0.47 |

The other candidates in the request do not change the answer: a request with
all 8 candidates gave the same values as a request with one pair.

`wording_probe.py` now sends the keys in sorted order. Run 3 is the first run
that asks in the way of the engine: for the 70 LongMemEval pairs, its
`supersedes` value is 0.03 from the stored engine value on average (0.06 in
run 2).

| Pairs | Run | `engine` | `entity` | `owner` |
| --- | --- | --- | --- | --- |
| `drm_mini` updates found (of 20) | 1, 2, 3 | 20, 20, 20 | 20, 20, 20 | 20, 20, 20 |
| Wrong edges to a distractor (of 60) | 1, 2, 3 | 6, 8, 9 | 3, 3, 3 | 3, 3, 4 |
| LongMemEval updates found, user facts (of 30) | 1, 2, 3 | 23, 21, 23 | 20, 20, 21 | 24, 24, 21 |
| LongMemEval wrong edges, user facts (of 3) | 1, 2, 3 | 1, 1, 1 | 1, 1, 0 | 1, 0, 0 |
| LongMemEval updates found, with a statement of the assistant (of 8) | 1, 2, 3 | 7, 7, 6 | 7, 7, 6 | 5, 6, 4 |
| LongMemEval wrong edges, with a statement of the assistant (of 29) | 1, 2, 3 | 7, 6, 4 | 6, 6, 3 | 3, 3, 4 |

The files are `analysis/wording_probe.json`, `wording_probe_run2.json` and
`wording_probe_run3.json`.

- In the order of the engine (run 3), `owner` has less than half of the wrong
  edges to a different person or thing (4 against 9), and it finds 2 updates
  of user facts less (21 against 23).
- The order of the criteria is a setting of its own. No run examined a
  different order for the engine.

### The engine with the wording `owner`

The wording was on a local branch as prompt set `prompts-4`. It was not
merged, and the branch is deleted. The text of the wording is `owner` in
`wording_probe.py`. One run for each suite, with new Jev answers:

| Suite | Value | `prompts-3` | `prompts-4` |
| --- | --- | --- | --- |
| `drm-distract` | DerivedUpdate, `elench` | 14 of 14 | 14 of 14 |
| | Update edge found | 20 of 20 | 20 of 20 |
| | `Supersedes` edges to a distractor | 3 | 1 |
| `holdout` | Correct, `elench` | 13 of 15 | 11 of 15 |
| | Correct, `elench-history` | 14 of 15 | 12 of 15 |
| | `Supersedes` edges, all correct | 11 | 10 |
| | `Contradicts` edges | 4 | 5 |
| `pilot-v3` | Correct, `elench` | 13 of 15 | 13 of 15 |
| | Correct, `elench-history` | 14 of 15 | 14 of 15 |
| | `Supersedes` edges | 12 | 12 |
| | `Contradicts` edges | 2 | 1 |

- The two answers that the holdout run lost have one cause: a `Contradicts`
  edge, and the solver dropped the fact with the answer.
  - "Five sessions" against "three sessions" is a true update. With `owner`,
    its `supersedes` value is 0.38 to 0.47, below the limit of 0.50 (0.54 to
    0.62 with `prompts-3`). So the edge is `Contradicts`, and the solver kept
    the older fact and dropped the newer fact. This loss comes from the
    wording.
  - "Wore the sneakers for the sixth time" against "owns new sneakers" is a
    wrong edge of two facts of one session. Its `contradicts` value is at
    the limit of 0.50 with the two wordings. The stored `prompts-3` answer
    is 0.49, so that run has no edge. Four of five new `prompts-3` requests
    gave 0.50 or more.
- Thus one loss comes from the wording. The other is a value at a threshold:
  a run of `prompts-3` with new Jev answers can lose that answer too.

## Diagnosis of the `Contradicts` edges (2026-12-05)

A `Contradicts` edge removes a fact from a context, as a `Supersedes` edge
does: the solver keeps only one of the two facts. But the edge needs only
`contradicts >= 0.50`. This diagnosis made no paid request.

- `conflict_probe` (an example of `elench-runtime`) lists the edges of a
  store with the stored Jev answers, and solves the context of the question
  with the retriever and the solver of the engine. For the two LongMemEval
  runs, it gives the same dropped pairs as the benchmark (30 of 30 stores).
- `contradicts_rules.py` has the candidate rules. They were frozen before a
  person wrote the labels. The rows with the labels are in
  `analysis/contradicts.json`.
- Labels: a **true update** (the newer fact replaces the older fact), a
  **true conflict** (the two cannot be true together and no one is newer), or
  **false** (the two can be true together).

### All edges

| Stores | Edges | True updates | True conflicts | False | Facts that the solver dropped | Wrong drops of the fact with the answer |
| --- | --- | --- | --- | --- | --- | --- |
| `holdout`, `pilot-v3`, `drm-distract`, `prompts-3` | 13 (8 different pairs) | 3 | 0 | 10 | 5: 3 old values of an update, 2 wrong | 0 |
| The same three runs, `prompts-4` (branch) | 17 (12 different pairs) | 4 | 0 | 13 | 10: 3 old values, 7 wrong | 2 |
| `s-probe2`: one history of 910 facts, `prompts-3`. No label of it existed before the rules | 4 | 0 | 1 | 3 | 0 | 0 |
| `s-probe2`, the edges of an older engine: the new fact is a statement of the assistant | 8 | 0 | 0 | 8 | 0 | 0 |

- The run `s-probe2` is from an older engine, which gave a statement of the
  assistant an edge step. 8 of its 12 edges have such a new fact. The engine
  makes no such edge at this time, so the tables below use the other 4.
- A correct drop can hide a part of an answer too. For "do I go to the gym
  more frequently than before?", the old value (3 days) is a correct drop,
  and the question is about the change. The `replaces` list has the old fact
  only for a `Supersedes` edge.

- **Most edges are false.** Examples: "the plumber has a free slot on Friday
  afternoon" against "the Friday afternoon work call is at 16:30" (0.57, in 6
  stores), and "the session took place on 2023-05-07" against a fact of a
  different session (0.65 and 0.72).
- The true edges are updates that Jev put in the wrong class. Only one pair
  of the 26 different pairs is a true conflict ("lives in Canada" against "2
  hours from Greenville, South Carolina").
- With `prompts-3`, no answer is lost. One answer is gained: for "is my mom
  using the same grocery list method?", the old fact is gone and `elench` is
  correct where `rag` is wrong (0.66).
- The values are at the threshold. Of 3438 asked pairs of the two LongMemEval
  runs, 6 have `contradicts >= 0.50`, 3 of them below 0.60, and 7 more are
  from 0.40 to 0.50. (33 of the 3438 pairs are from an older run of the
  holdout set: the engine did not ask them in the last run.) Jev moves a
  value by 0.18 at most between two equal requests, so a new run can give a
  different set of edges.
- The wording `owner` (`prompts-4`) has 2 wrong `Supersedes` edges to a
  distractor less in `drm-distract`, and 4 false `Contradicts` edges more (7
  became 11). Of the 3 wrong `Supersedes` edges of `prompts-3`:
  - one is gone (the gym membership of a different person, 0.88)
  - one stays (the wifi password of the office, 0.98)
  - one became a `Contradicts` edge, which still drops a fact (`supersedes`
    0.52 and `contradicts` 0.42 became 0.36 and 0.54).

### The three cases

| Case | The two facts | Values | Why the fact was dropped |
| --- | --- | --- | --- |
| Lost answer, `prompts-4` | "wore the sneakers for the sixth time" against "owns new sneakers", one session | `contradicts` 0.55 (0.49 with `prompts-3`) | A false edge at the threshold. The two facts have the same event time, so the weight decides: 0.34 against 0.66, and the fact with the answer goes |
| Lost answer, `prompts-4` | "five sessions" (2023-10) against "three sessions" (2023-05) | `supersedes` 0.39, `contradicts` 0.59, sum 0.98 (0.53 and 0.45 with `prompts-3`) | A true update below `supersedes_min`, so it is a `Contradicts` edge. The older fact is ahead by 0.18, more than `conflict_recency_margin` (0.1), so the newer fact goes |
| No answer lost, the two prompt sets | "the user dedicates Fridays to admin tasks" (2023-08-15) against "the assistant recommended a weekly schedule" (2023-05-31) | `contradicts` 0.61, sum 0.97 | A false edge: advice and the real routine can be true together. The older advice is ahead by 0.26, more than the margin, so the newer user fact goes |

So the three causes that were examined all occur, and there is a fourth: the
edge is false. The fourth is the most frequent one.

### The frozen rules

Edges that each rule keeps (true updates + true conflicts + false):

| Rule | `prompts-3` runs | `prompts-4` runs | 910-fact history (4 edges) |
| --- | --- | --- | --- |
| `contradicts >= 0.50` (the engine at this time) | 3 + 0 + 10 | 4 + 0 + 13 | 0 + 1 + 3 |
| `contradicts >= 0.60` | 2 + 0 + 2 | 2 + 0 + 9 | 0 + 1 + 3 |
| `contradicts >= 0.70` | 1 + 0 + 1 | 2 + 0 + 1 | 0 + 1 + 1 |
| `contradicts >= 0.80` | 1 + 0 + 1 | 1 + 0 + 1 | 0 + 0 + 0 |
| `contradicts >= 0.90` | 0 | 0 | 0 |
| No edge for two facts of the same event time | 3 + 0 + 9 | 4 + 0 + 12 | 0 + 1 + 3 |
| No edge to a statement of the assistant | 3 + 0 + 9 | 4 + 0 + 12 | 0 + 1 + 3 |

- The two structural rules remove few false edges.
- No threshold gives clean edges. At 0.80, two edges stay in the benchmark
  runs: one true update and one false edge from a fact to a conclusion about
  a different person (0.81). It keeps no wrong drop, and it loses the gain
  of the "mom" question (0.66).
- "The newer fact always wins" repairs the "five sessions" case. But with a
  false edge it removes the older fact, which can be the fact of the
  question: in `drm-20`, the newer distractor fact would win against the fact
  about the work call.
- One more rule was tried after the labels were read: an edge only if
  `supersedes + contradicts >= 0.90`, as for `Supersedes`. On the 4 edges of
  the 910-fact history it keeps one false edge and removes the one true
  conflict. It is not a solution.
- A lower `supersedes_min` (0.30) does not find more updates on the holdout
  set (11 of 14 with the two values).

## The `Contradicts` threshold of 0.80 (2026-12-05)

The engine has a threshold of its own for a `Contradicts` edge:
`contradicts_threshold`, default 0.80. `edge_threshold` (0.50) is for
`Supports` only. The runs below read the stored `prompts-3` answers: no Jev
request, and a reader request only for a context that changed.

| `contradicts_threshold` | `Contradicts` edges: `holdout`, `pilot-v3`, `drm-distract` | `holdout`: `elench` / `elench-history` | `pilot-v3`: `elench` / `elench-history` | `drm-distract` DerivedUpdate |
| --- | --- | --- | --- | --- |
| 0.50 (before) | 4, 2, 7 | 13 / 14 | 13 / 14 | 14 of 14 |
| 0.80 (default) | 1, 0, 1 | 12 / 13 | 12 / 13 | 14 of 14 |
| 0.90 | 0, 0, 0 | 13 / 14 | 12 / 13 | 14 of 14 |

`rag` has 14 and 13 of 15. The value 0.50 was run again with
`--thresholds '{"contradicts_threshold": 0.5}'`: it gives the contexts and
the verdicts of the earlier runs.

- With 0.80, 11 of the 13 edges are gone, and each wrong drop with them.
- **One answer less in each set**, each for one question and one reader
  answer:
  - `pilot-v3`, "is my mom using the same grocery list method?": the edge
    (0.66) is gone, so the old fact is in the context again. The reader
    starts with "No" and then says that the mom uses the same app at this
    time. The judge says wrong, as it does for `rag`. This loss was known.
  - `holdout`, "do I go to the gym more frequently than before?": this loss
    was not expected. The gym edge (0.83) stays, and it still drops the old
    value (3 days). Before, the reader took "3 times a week" from the
    schedule that the assistant recommended. The false edge to that schedule
    is gone, so one fact more is in the context, and the reader now says
    that it does not know the earlier value.
- A limit that the gym question shows: the `replaces` list has the old fact
  only for a `Supersedes` edge. An update that Jev puts in `Contradicts`
  hides the old value with no history.
- At 0.90, no stored sample has a `Contradicts` edge.
- The differences are one question in 15. That is at the level of the change
  between two Jev runs, so these rows do not select a threshold.

## Probe of two Noul questions (2026-12-05)

The TypeSafe docs recommend one judgment for each question. `noul_probe.py`
compares the 4-way Choice of the engine (`prompts-3`) with two Noul questions
in one request: `same_target` (the same person or thing and the same
attribute) and `incompatible` (values that cannot be true together). Code
that knows the event times then makes the edge. The probe changes nothing in
the engine. All requests have sorted JSON keys, as the engine sends them. The
answers are in `analysis/noul_probe.json`.

- 322 pairs: the 150 pairs of the wording probe, 22 more pairs of the
  `Contradicts` diagnosis, and 150 control pairs.
- **The control pairs** are a fixed sample of asked LongMemEval pairs with a
  stored best class of `supports` or `unrelated`
  (`analysis/noul_control_pairs.json`). The other pairs are pairs that a rule
  of the Choice selected, so only the control can show a new wrong edge.
- Each method ran two times, to count the decisions that change between two
  equal requests ("flips"). The thresholds of the 2-Noul were written before
  the first answer was read.
- "Choice" is the rule of the engine: the `Supersedes` rule, or
  `contradicts >= 0.80`.

**The fair comparison is on the `drm_mini` pairs**, because no answer of the
Choice selected them. The second run is in parentheses:

| Method | Updates found (of 20) | Wrong edges to a distractor fact (of 40) | Wrong edges to a distractor conclusion (of 20) | Flips |
| --- | --- | --- | --- | --- |
| Choice | 20 (20) | 3 (4) | 0 (0) | 1 |
| 2-Noul, the two >= 0.70 | 16 (17) | 1 (1) | 0 (0) | 1 |
| 2-Noul, the two >= 0.75 | 13 (15) | 1 (1) | 0 (0) | 2 |
| 2-Noul, the two >= 0.80 | 13 (13) | 0 (0) | 0 (0) | 0 |
| 2-Noul, product >= 0.50 | 18 (18) | 1 (1) | 2 (1) | 0 |
| 2-Noul, product >= 0.60 | 16 (16) | 1 (1) | 0 (0) | 0 |
| 2-Noul, product >= 0.70 | 13 (13) | 0 (0) | 0 (0) | 0 |

- This is a trade: the 2-Noul loses 2 to 7 of 20 updates and removes 2 to 3
  wrong edges of 40. The numbers are small: 20 and 40 pairs of our own data.

**The LongMemEval pairs favor the Choice.** They are pairs that a rule of the
Choice selected before, so its hits are in the sample and its misses are not.
Thus its recall is too high there, and its wrong edges are too many. No
sample here can show an update that the Choice missed: the texts of the 4
missed update pairs of the earlier analysis were not stored.

All 150 labelled pairs with a fact as the old node (62 with a conflict, 88
with no conflict), with this limit:

| Method | Edges: correct + wrong | Precision | Recall | Flips |
| --- | --- | --- | --- | --- |
| Choice | 50 + 7 (51 + 8) | 0.88 | 0.81 | 4 |
| 2-Noul, the two >= 0.70 | 32 + 1 (34 + 1) | 0.97 | 0.52 | 2 |
| 2-Noul, the two >= 0.75 | 24 + 1 | 0.96 | 0.39 | 4 |
| 2-Noul, the two >= 0.80 | 18 + 0 (19 + 0) | 1.00 | 0.29 | 3 |
| 2-Noul, product >= 0.50 | 40 + 3 (42 + 5) | 0.93 | 0.65 | 6 |
| 2-Noul, product >= 0.60 | 31 + 1 (31 + 1) | 0.97 | 0.50 | 0 |
| 2-Noul, product >= 0.70 | 20 + 0 | 1.00 | 0.32 | 2 |

Edges for each set of pairs, first run:

| Pairs | Choice | The two >= 0.70 | Product >= 0.50 |
| --- | --- | --- | --- |
| `drm_mini` updates (20) | 20 | 16 | 18 |
| LongMemEval updates, user facts (30) | 22 | 8 | 14 |
| LongMemEval updates, with a statement of the assistant (8) | 7 | 6 | 6 |
| Diagnosis pairs with a conflict (4) | 1 | 2 | 2 |
| Wrong: distractor of a scenario (60, of them 20 conclusions) | 3 | 1 | 3 |
| Wrong: LongMemEval, with a statement of the assistant (29) | 3 | 0 | 2 |
| Wrong: LongMemEval, user facts (3) | 1 | 0 | 0 |
| Wrong: diagnosis pairs with no conflict (18) | 1 | 0 | 0 |
| Control pairs, no label (150) | 0 | 0 | 0 |

- On the selected LongMemEval pairs, the 2-Noul finds far fewer updates: 8
  of the 30 updates of user facts with the two at 0.70, where the Choice
  finds 22. The Choice selected these pairs, so this number is an upper
  limit of the loss, not a measure of it.
- The two questions are not always easier for Jev than the Choice. For the
  30 updates of user facts, `same_target` is below 0.70 in 14 and
  `incompatible` is below 0.70 in 14. Examples: a list that has 25 titles
  against 20 titles
  (`incompatible` 0.60), a later page of the same book (0.26), and a new
  bike computer against the GPS of a phone (`same_target` 0.45).
- Lower thresholds do not repair this. These rows were calculated after the
  answers were read: the two at 0.50 give 47 + 14 (precision 0.77, recall
  0.76), and a product of 0.30 gives 52 + 15. At the recall of the Choice,
  the 2-Noul has two times the wrong edges.
- No method makes an edge for a control pair.
- **The answers change between two equal requests as much as for the
  Choice:** a value moves by 0.009 to 0.013 on average for each method.
- **The order of the JSON keys changes a Noul too.** With the written order
  in place of the sorted order, `same_target` moves by 0.06 on average (0.33
  at most), against 0.013 between two equal requests. For "the two at 0.70",
  15 decisions change with the key order, and 2 between two equal runs.
- Of the 3 true updates of the `Contradicts` diagnosis, the 2-Noul finds the
  "gym" pair and the "mom" pair (`incompatible` 0.94 for each). The two
  facts have different dates, so the rule makes a `Supersedes` edge, and the
  `replaces` list then has the old value. The Choice puts these two in
  `Contradicts` (0.82 and 0.67), where the old value has no history.
- On the 18 diagnosis pairs with no conflict, the Choice with the threshold
  of 0.80 has 1 wrong edge and the 2-Noul has 0. The threshold removed most
  of these edges already.
- Limits: this is one wording of the two questions. The run with the written
  key order changed the order of the top-level keys, of the two questions
  and of `true` and `false` together, so it does not show which one moves
  the answer.
- One more row after the answers were read: the Choice edge only if
  `same_target >= 0.30`. It removes 2 of the 7 wrong edges and loses no
  update. A difference of 2 pairs is below the flips, so it is not a result.
- The probe sent 1610 requests at 12 requests in one second. No request got
  the status 429.

## Full histories with a small context (2026-12-05)

The file `longmemeval_s_cleaned.json` has the full history of each question:
40 to 51 sessions, about 490,000 characters. The run uses 20
`knowledge-update` questions that no earlier run and no rule used (questions
31 to 50 of the type), the modes `rag`, `elench` and `elench-history`, and 5
and 10 facts in a context.

```bash
$PY -I benchmarks/longmemeval.py --file longmemeval_s_cleaned.json \
    --question-types knowledge-update --skip 30 --limit 20 \
    --modes rag,elench,elench-history --top-k 5,10 \
    --provider alibaba --workers 6 --run s20
```

**The rule for "a real gap", written before the run.** With 20 questions,
one reader answer is 5 points. A gap between two modes at one budget is real
only if the two conditions are true:

1. The net difference is 3 questions or more.
2. A person read each question where the two modes differ, and the cause is
   an edge or the history, not a different reader answer for the same facts
   and not a miss of the retriever.

### Result

One run, 24 minutes with 6 workers, no error row. `prompts-3`,
`contradicts_threshold` 0.80, the reader and the judge of the earlier runs.

| Mode | Facts in a context | Correct | Questions with a fact of an answer session | Context tokens |
| --- | --- | --- | --- | --- |
| `rag` | 5 | 20 of 20 | 20 | 170 |
| `elench` | 5 | 19 of 20 | 20 | 173 |
| `elench-history` | 5 | 19 of 20 | 20 | 189 |
| `rag` | 10 | 20 of 20 | 20 | 366 |
| `elench` | 10 | 19 of 20 | 20 | 369 |
| `elench-history` | 10 | 19 of 20 | 20 | 385 |

**No real gap, by the rule above.** The net difference is one question, and
`rag` is at the top of the scale: the retriever finds a fact of an answer
session for each question, with 5 facts too, and the reader selects the
newest value by its date. These questions cannot show a gain of the edges.

- The one different question asks for the old value: "what was my previous
  personal best time?". `elench` does not have the old fact. `elench-history`
  has it in the `replaces` text, but the reader answers with the new value
  and names the old value only as "replaced". `rag` gives the two facts as
  two dated lines, and the reader is correct. The cause is the reader with
  the history text, not a wrong edge.
- No `Contradicts` edge dropped a fact from a context (0 dropped pairs in
  the 40 locks).
- 10 questions have one `replaces` line. A person read the 10 edges: each is
  a true update (for example a score of 124 that became 132).

Cost for each question, on average:

| Value | `elench` | `rag` |
| --- | --- | --- |
| Facts | 990 | 990 |
| Facts with an edge step (one Jev request each, at most) | 342 (34 % of the facts: a statement of the assistant has no edge step) | 0 |
| Pair answers of Jev | 2709 | 0 |
| Build time | 169 s for 19 questions with 6 engines that share 12 requests in one second. 75 s for one question with one engine | 8 s |
| Store size | 8.9 MB | 8.9 MB |
| `Supersedes` edges | 3.1 (0 to 8) | 0 |
| `Contradicts` edges | 0.9 (0 to 7) | 0 |

- **The request limit does not make one engine faster.** One engine sends
  one Jev request at a time, and one request takes about 0.19 s. Thus one
  engine makes about 5 requests in one second, with a limit of 5 or of 12:
  372 requests in 75 s for the question that ran alone. The earlier history
  took 182 s because it had 910 requests (the statements of the assistant
  had an edge step then). The limit of 12 helps a run with many engines.
  To make one engine faster, it must send the requests of one batch
  together.

**Most conflict edges of a full history are wrong, but no wrong edge changed
one of the 40 contexts.** The run has 80 such edges (62 `Supersedes`, 18
`Contradicts`). A person read the 35 edges with no line about the session
itself. A word match found the other 45.

- 18 lines are in a `rag` context and not in the `elench` context. Each one
  is the old value of one of the 10 true updates.
- 41 `Supersedes` edges and 4 `Contradicts` edges have a line about the
  session itself, such as "the session took place on 2023-04-02". The fact
  extraction of the benchmark writes these lines. They are not facts about
  the user. In 16 `Supersedes` edges the two sides are such lines. In 17,
  such a line supersedes a different fact, which is then hidden from each
  context of that store. No question of this run needed one of those facts.
- Of the other 21 `Supersedes` edges, 10 are clear updates, 7 are doubtful
  and 4 are wrong (2 of them go to a statement of the assistant).
- Of the other 14 `Contradicts` edges, 3 are true conflicts. 5 are about a
  line such as "the user did not state a request in this session".
- The lines about the session itself are a known artifact of the fact
  extraction in `longmemeval.py`. It is not repaired: these questions cannot
  show a gain of the edges, so the work on this benchmark stops here.
- Limits: a LongMemEval store has no conclusion, so this run does not test
  the rebuild of a derived memory. The engine does not count the retries
  after a status 429, so the run shows only that a total of 12 requests in
  one second gave no error row.

## Rule evolution on BioASQ factoid questions (2026-12-05)

`race_qa.py` measures the rule evolution of the engine (`evolve_rules_step`,
after RACE, arXiv:2612.03366).

- **Data:** `PaperSearchQA/BioASQ_factoid` on Hugging Face: 1,607 different
  factoid questions, each with golden answers and gold snippets. The script
  downloads it to `benchmarks/data/race/` (not in git).
- **Split:** `race_split.json` has the ids: 40 train, 40 dev, 100 test, with
  seed 42 and each BioASQ folder in its part. All tuning uses dev. The test
  set runs one time.
- **Task:** the 18,357 different gold snippets of all questions are facts in
  one store (no Jev request, 8.4 MB). For a question, the engine retrieves 5
  facts and routes the rules, and one System 2 call gives the answer
  (`run_task`). A lock on this store takes 47 ms (median).
- **Score:** the exact match of the official RACE code: lower case, no
  punctuation, no articles, against each golden answer. It is deterministic.
- **The format line:** each arm gives the same line after the question
  ("one name, one term or one number ... no parentheses"). It is the
  `instructions` of the task, so it retrieves no fact: with the line in the
  query, the gold snippet is in the 5 facts for 90 of 120 questions, and for
  112 without it. Without the line, an arm with rules would only show the
  effect of this one line (12 of 40 correct with a loose instruction, 22 of
  40 with the line, in a probe with a different prompt).
- **This is not the benchmark of the paper.** The paper uses a search agent
  with up to 10 turns on 16 million abstracts. The numbers do not compare.

```bash
$PY -I benchmarks/race_qa.py split
$PY -I benchmarks/race_qa.py train --arm elench --provider alibaba --run race
$PY -I benchmarks/race_qa.py eval --arm elench --split dev --provider alibaba --run race
$PY -I benchmarks/race_qa.py rules --arm elench --provider alibaba --run race
```

The arms:

| Arm | Training | Rules in a context |
| --- | --- | --- |
| `no-rules` | None | None |
| `ace-style` | Each set of edits that can be applied stays (`gate_edits = false`), and no rule gets a value (`probe_rules = false`). This is Elench with the gate off, not ACE itself | Each rule (`rule_routing_threshold = 0`) |
| `elench` | The gate and the leave-out probes of the engine | The rules that Jev routes to the question (threshold 0.5) |
| `elench-full` | As `elench` | Each rule |

A training is one pass over the 40 train questions, one `evolve_rules_step`
for each, with the bandit values of the official RACE code (`ucb_beta` 0.2,
`ema_alpha` 0.2). The curator gets the golden answers in the goal, as the
reflector of RACE does. The agent does not get them.

### Dev results

Two training rounds. Round 1 had a fault in the curator prompt: the curator
wrote rules about "the answer list of the Goal line", which the agent never
gets. Round 2 has the repaired prompt (the curator is told that the agent
does not get the goal): 0 of its 94 edits name the goal.

| Arm | Round 1: dev correct | Rules | Playbook tokens | Round 2: dev correct | Rules | Playbook tokens | Rule tokens in a context |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `no-rules` | 26 of 40 | 0 | 0 | 26 of 40 | 0 | 0 | 0 |
| `elench` | 26 of 40 | 5 | 372 | 23 of 40 | 7 | 639 | 157 |
| `elench-full` | 23 of 40 | 2 | 306 | 24 of 40 | 8 | 1087 | 1087 |
| `ace-style` | 23 of 40 | 9 | 974 | 24 of 40 | 17 | 3211 | 3211 |

The gold fact is in the context for 33 of 40 questions in each arm.

- **No arm with rules is better than `no-rules` on dev.** In round 2 each
  one is 2 or 3 questions below it. Against `no-rules`, the arms gained 1, 0
  and 0 questions and lost 4, 2 and 2.
- **These differences are at the level of the noise.** With 40 questions,
  one standard error is about 3 questions. The reader is also not fully
  repeatable: the two rounds of `no-rules` use the same prompt, but 9 of 40
  answer texts and 2 verdicts are different (the count is 26 in each).
- **The gate keeps the playbook small.** In round 2 `elench` has 639 tokens
  and `ace-style` has 3211, with about the same accuracy.
- **A rule from one task hurts a different task.** The gate measures an edit
  on the task that gave it. Example: one task gave the rule "answer with
  the specific subtype that the indication names". A dev question then got
  "relapsing multiple sclerosis", and the golden answer is "multiple
  sclerosis". The exact match does not forgive such a change. RACE selects
  the best playbook on a validation set each 10 steps. This run does not.
- **The arms do not show if Jev routing helps.** `elench` and `elench-full`
  have different playbooks, because the routing changes the training too,
  and the dev numbers go in opposite directions (26 against 23 in round 1,
  23 against 24 in round 2). In round 2, 39 of 40 dev questions got a rule
  in the `elench` arm (11 of 40 in round 1): its rules are more general.
- **`prune_rules` removed no rule in the two rounds.** No rule has a mean
  below 0.5, and most rules have only their start trial. So the smaller
  playbook comes from the gate and from the rewrites of the curator, not
  from the removal by LCB. `elench-full` against `ace-style` is the clean
  pair for the gate: the two give each rule to each question.
- **A solved task takes a short path:** no sample run and one curator try,
  because only a shorter playbook can be kept for it. For each gated arm
  this saved 78 to 81 sample runs and 52 curator tries at most (26 or 27 of
  the 40 steps). The curator gave edits on 4 to 8 of those steps, and 3 or
  4 were accepted (of 10 to 13 accepted steps in total): a `replace` with a
  shorter text, or a `retire`. The weak point: such a rewrite is measured
  only on the solved task, not on the task that made the rule.
- The final rules of round 2 have no golden answer of a train question in
  the two gated arms. One rule says "the expected answer is ...", as advice
  about the form.

Training cost of one arm: about 12 minutes, 550 to 650 new engine calls,
and a store of 67 to 113 MB (each step writes a generation with all 18,357
snippets). Of 40 train questions, 26 to 28 are solved before the step. One
step of round 2 had an error (a timeout of the provider), and the run went
on.

### The rule for a real gap on the test set

Written before the test run. With 100 questions, one standard error is
about 5 points, and one training order is one sample. A gap between two arms
is real only if the two conditions are true:

1. The net difference is 8 questions or more.
2. The exact sign test on the questions where the two arms differ gives a
   probability below 0.05.

### Test results

One run on the 100 test questions, with the playbooks of round 2 that dev
measured. No training ran again, and no run had an error. The gold fact is in
the context for 96 of 100 questions in each arm.

| Arm | Test: correct | Rules | Playbook tokens | Rule tokens in a context | Against `no-rules`: gained, lost | Sign test |
| --- | --- | --- | --- | --- | --- | --- |
| `no-rules` | 65 of 100 | 0 | 0 | 0 | - | - |
| `elench` | 60 of 100 | 7 | 639 | 161 | 2, 7 | 0.18 |
| `elench-full` | 61 of 100 | 8 | 1087 | 1087 | 3, 7 | 0.34 |
| `ace-style` | 63 of 100 | 17 | 3211 | 3211 | 4, 6 | 0.75 |

- **No real gap, by the rule above.** No net difference is 8 questions, and
  no sign test is below 0.05. This is true for each pair of arms.
- **No arm with rules is better than `no-rules`.** Each one is 2 to 5
  questions below it, as on dev.
- The gate gives a playbook that is 3 to 5 times smaller than the playbook
  with no gate (639 and 1087 tokens against 3211), with no gain in accuracy.
- **The setting has no room for a search strategy:** of the 35 wrong answers
  of `no-rules`, 32 have the gold fact in the context.
- **A rule moves the form of an answer.** A person read the 20 losses of
  the three arms on the test set. Most are the same entity in a different
  form: "Reduces" for "anti-inflammatory" (from the rule "give one word for
  the direction of the change"), "Hepatocyte nuclear factor 4-alpha" for
  "HNF4α", "chromosome 20" for "20", "moderate-to-severe atopic dermatitis"
  for "atopic dermatitis". In 3 questions the arm gave a different entity.
- The conclusion for this setting: one model call with the evidence in the
  context and an exact-match score has no room for a playbook. The work on
  this setting stops here.

## PaperSearchQA with a search agent (2026-12-05)

The setting of the RACE paper for search QA: an agent with a search tool and
many turns. `search_qa.py` is the start of it: the corpus, the split, the
agent and a pilot with no rules. It has no training arm at this time.

```bash
uv run --offline --no-project --with pyarrow python -I benchmarks/search_qa.py index
$PY -I benchmarks/search_qa.py split
$PY -I benchmarks/search_qa.py recall --split pilot
$PY -I benchmarks/search_qa.py eval --split pilot --limit 20 --provider alibaba \
    --reasoning none --run search-pilot-qwen-none
```

Only `index` uses `pyarrow`, to read the parquet files. Without `--offline`,
`uv` can wait for the network for more than one minute.

- **Corpus.** `PaperSearchQA/pubmed_abstract_corpus` has 16.2 million
  abstracts in 24 files, in the order of the PMID, from new papers to old.
  The index has one file from the middle, `train-00012-of-00024.parquet`:
  675,785 abstracts (rows 8,109,420 to 8,785,204, PMID about 16.8 to 18.0
  million, the years 2006 and 2007), in a SQLite FTS5 table of 1.6 GB. The
  paper uses all 24 files, so its numbers do not compare.
- **Questions.** `PaperSearchQA/PaperSearchQA` (54,907 train and 5,000 test
  questions) gives the title of the paper of each question, and a corpus
  row has no PMID. 803 of these titles have exactly one row in the corpus
  file. 6 of them have a PMID far from the range of the file: a different
  paper with the same title. The split drops them and takes one question for
  each other paper: 40 pilot, 40 train, 100 validation, 100 test
  (`search_split.json`, seed 42). Thus the gold abstract of each question is
  in the corpus in the same form as each other row, and no paper is in two
  sets. This is different from a random set of questions with their gold
  abstracts added to the corpus: all papers are of two years, and the test
  set does not use only the test file of the dataset (that file has 65
  papers in the corpus file).
- **Search.** `search(query)` gives the 3 best abstracts by the BM25 of
  FTS5. Each word of the query is a term, joined with `OR`, without the
  English stop words of Lucene. One search takes about 0.75 s.
- **Agent.** A port of the search agent of the official RACE code: its
  system prompt (without its second tool format), `<think>`, `<search>` and
  `<answer>` tags, the stop sequences `</search>` and `</answer>`, the result
  as `Doc N(Title: ...) abstract` in `<information>` tags, a turn limit,
  and an order to answer on the last turn. The limit is 5 (`--max-turns`).
  The RACE code has 10, and the first pilot below used 10. The system prompt
  ends with the format
  line of `race_qa.py`. The score is the exact match of `race_qa.py`.
  One difference: this model gives its reasoning in a separate field of the
  API answer, not in `<think>` tags. So a later turn reads the earlier
  searches and results, but not the earlier reasoning.
- **Runner shape.** `agent(llm, db, context, task, decoding, prefix)` gives
  the steps and the answer. `context` is the playbook text, and `prefix` is
  the first steps of an earlier run: the run continues after them. This is
  the shape that the engine will call. The engine has no such call at this
  time.

### One search with the question (no model)

Before a paid call: in how many questions does one search with the question
as the query find the gold abstract?

| Set | Questions | Gold in top 1 | Gold in top 3 | Gold in top 10 |
| --- | --- | --- | --- | --- |
| pilot | 40 | 24 | 30 | 30 |
| train | 40 | 23 | 25 | 28 |
| validation | 100 | 44 | 60 | 69 |
| test | 100 | 45 | 57 | 68 |

The gold abstract is in the top 3 for 172 of 280 questions (61 %). On the
BioASQ snippet store this number was 131 of 150 (87 %), which was too easy
for a search strategy. The corpus file is not too easy by this check.

### The go rule for the PaperSearchQA pilot, written before the first paid call

The pilot is one deterministic run with no rules, with up to 10 turns, for each of the 40 pilot
questions. A wrong answer goes in the first class that is true:

1. **Gold abstract not retrieved:** no search of the run gave it.
2. **Retrieved, no answer:** the run has no `<answer>` tag.
3. **Retrieved, wrong form:** the judge model says that the answer names the
   same thing as a golden answer, in a different form.
4. **Retrieved, wrong entity:** the judge says that it names a different
   thing.

A person reads each wrong answer and corrects a wrong class of the judge.
A search or reading strategy can change the classes 1, 2 and 4. The class 3
is the exact-match problem of the BioASQ setting.

**Go** (build the runner call of the engine and train the arms) only if the
three conditions are true:

1. `no-rules` has 30 or fewer correct answers of 40 (75 %).
2. The classes 1, 2 and 4 together have 8 questions or more (20 %). The
   rule for a real gap on the test set asks for a net gain of 8 of 100
   questions, and a playbook does not repair each failure.
3. The class 3 has no more than half of the wrong answers.

If condition 1 is false, the corpus is too easy: add corpus files. If
condition 2 or 3 is false, this setting has the problem of the BioASQ
setting: change the score or the task before a training.

A run with more than 4 error rows gives no verdict: run it again.

### Pilot result

One run of 2.5 minutes with 101 model calls (94 of the agent, 7 of the
judge) and no error row. The file is
`results/search-qa-search-pilot-pilot.json`.

| | Questions of 40 |
| --- | --- |
| Correct | 27 (68 %) |
| A search of the run gave the gold abstract | 31 |
| The first search gave the gold abstract | 28 |
| Answer with no search | 4 (3 correct) |
| Wrong: gold abstract not retrieved | 6 |
| Wrong: retrieved, no answer | 0 |
| Wrong: retrieved, wrong form | 5 |
| Wrong: retrieved, wrong entity | 2 |

A run has 2.35 turns as a mean: 1.35 searches and the answer.

**The rule says go, at its limit.** 27 is not more than 30. The classes 1, 2
and 4 have 6 + 0 + 2 = 8 questions, and the limit is 8. The class 3 has 5 of
the 13 wrong answers, which is not more than half.

**A person read the 13 wrong answers, and the room for a strategy is
smaller than the rule shows.** The judge gave no wrong class. But the class
"gold abstract not retrieved" has three different causes:

| Cause | Wrong answers | Examples |
| --- | --- | --- |
| The form of the answer | 6 | "Polymerase chain reaction (PCR)" for "PCR", "Ribosomes" for "ribosomal fraction", a different character for the prime in "3'-S-phosphorothiolate", "Polyacrylic acid (carbomer)" for "Carbomer" (this one is in the class 1) |
| The question does not name its paper | 3 | "What pharmacological agent is used to block nitric oxide synthesis in experimental models?": the agent found a paper with L-NAME, and the paper of the question used L-NNA. No search can know which paper the question is about |
| A search that a strategy can change | 2 | One answer from memory with no search, and one answer from memory after 2 searches that did not find the abstract |
| The reading of the gold abstract | 2 | A different gene of the same abstract, and "Central venous catheter" for "Tunnelled dialysis catheter" |

Thus a search or reading strategy can change about 4 of 40 questions
(10 %). The form of the answer is the largest cause (6 of 40), as in the
BioASQ setting, and 3 of 40 questions have no single answer. The rule did
not expect a question that does not name its paper.

No training ran, and the engine has no runner call at this time.

## Cheaper settings for the search agent (2026-12-06)

The agent model gives hidden reasoning on each turn, which adds completion
tokens and answer time. This pilot measures two cheaper settings on the first 20 pilot questions, with 5 turns, on the same
corpus file. The judge of the failure classes stays `qwen/qwen4-35b-a3b`
with reasoning.

| Run | Agent model | Provider | Reasoning |
| --- | --- | --- | --- |
| `search-pilot-qwen` | `qwen/qwen4-35b-a3b` | `alibaba` | The default of the model (the baseline) |
| `search-pilot-qwen-none` | `qwen/qwen4-35b-a3b` | `alibaba` | `--reasoning none` |
| `search-pilot-inkling-none` | `thinkingmachines/inkling-2-mini` | `deepinfra` | `--reasoning none` |

**What counts, written before the first paid call.** A setting is cheaper if
the completion tokens and the answer time for one question are each less
than half of the baseline. A lower score is not room for a playbook. A
person reads each wrong answer and gives it one cause, as in the first
pilot: the form of the answer, a question that does not name its paper, a
search that a strategy can change, or the reading of the retrieved
abstract. A setting has room for a strategy if the two last causes together
have 4 questions or more of 20 (20 %, the share of the go rule), and the
form of the answer has no more than half of the wrong answers. 20 questions
give a direction, not a result: one question is 5 points.

### Result

Each run has 20 questions and 8 workers, with no error row. The files are
`results/search-qa-search-pilot-qwen-pilot.json`, `...-qwen-none-pilot.json`
and `...-inkling-none-pilot.json`.

| Run | Correct of 20 | Mean turns | A search gave the gold abstract | Completion tokens for one question: mean, median | Answer time for one question: mean, median | Cost of the run |
| --- | --- | --- | --- | --- | --- | --- |
| `search-pilot-qwen` (baseline, 49 of its 52 calls are stored answers of 2026-12-05, made with one worker) | 12 | 2.40 | 14 | 374, 245 | 2.9 s, 2.1 s | $0.006 (from the token counts) |
| `search-pilot-qwen-timing` (the baseline again, all calls new, a cache of its own) | 14 | 2.15 | 13 | 310, 224 | 2.6 s, 2.3 s | $0.004 |
| `search-pilot-qwen-none` | 13 | 2.05 | 10 | 172, 114 | 2.0 s, 1.6 s | $0.003 |
| `search-pilot-inkling-none` | 12 | 2.75 | 10 | 3768, 447 | 9.9 s, 3.4 s | $0.027 |

- **Qwen with no reasoning** has 55 % of the completion tokens and 76 % of
  the answer time of the baseline that ran on the same day with the same
  workers (`search-pilot-qwen-timing`). No number passes the limit of one
  half: one call takes 1.0 s and not 1.2 s. In that baseline run, 88 % of
  the completion tokens are reasoning (6066 of 6858). With no reasoning,
  the model writes its thoughts in the answer text.
- **The score does not change in the limits of the noise.** The same
  baseline has 12 and 14 correct in two runs, and the run with no reasoning
  has 13.
- **Inkling 2 Mini is not cheaper here.** It writes its reasoning in the
  answer text (447 tokens for a question as a median). One call did not
  stop: it gave the question again and again for 65,536 tokens and 128 s. In
  4 questions it sent the word `query` of the prompt example as its search.
- **The cost was small before the change.** A run of 20 questions costs
  less than one cent with each setting. The time of a run comes from the
  number of calls and from calls one after the other: the first pilot took
  146 s for 40 questions with one worker, and a run of 20 questions takes 8
  to 10 s with 8 workers.
- With no reasoning, Qwen searches less: 4 answers with no search (2 for
  the baseline), and a search gave the gold abstract for 10 questions, not
  14. In one question it wrote "Let me search" and then stopped with no
  search tag, so the run has no answer.

**No setting has more room for a strategy.** The cause of each wrong
answer, from a person:

| Cause | Baseline (8 wrong) | Qwen, no reasoning (7 wrong) | Inkling, no reasoning (8 wrong) |
| --- | --- | --- | --- |
| The form of the answer | 4 | 3 | 2 |
| The question does not name its paper | 2 | 2 | 2 |
| A search that a strategy can change | 1 | 1 | 1 |
| The reading of the retrieved abstract | 1 | 0 | 1 |
| A fault of the tag format or a call that did not stop | 0 | 1 | 2 |

The two causes that a strategy can change have 2, 1 and 2 of 20 questions.
The rule asks for 4. A cheaper agent did not make the task harder
in the way that a playbook can repair.

## Reasoning of System 2 on the engine path (2026-12-06)

The search agent above is a Python client. The System 2 of the engine is a
different path: one call with a JSON schema for each task run. This run
measures the reasoning switch there: `no-rules` on the 40 BioASQ dev
questions, two times with new calls on the same day, with 8 workers and the
token limit of 4096.

```bash
$PY -I benchmarks/race_qa.py eval --arm no-rules --split dev --provider alibaba --run race-reasoning-on
$PY -I benchmarks/race_qa.py eval --arm no-rules --split dev --provider alibaba \
    --reasoning none --run race-reasoning-off
```

`eval` has `--workers` (default 8). One engine does one call at a time, so
each worker gets an engine on a copy of the store, and the copies are erased
at the end. `Engine.llm_usage()` gives the tokens of the System 2 requests.

**The rule for "no reasoning does not hurt", written before the run.** With
40 questions, one standard error is about 3 questions, and the stored
`no-rules` runs have 26 correct two times. No reasoning does not hurt if its
count is not more than 3 below the count of the run with reasoning. Then the
pilot below uses no reasoning. If not, it uses reasoning.

### Result

Each run made 40 new System 2 calls. The files are
`results/race-bioasq-race-reasoning-on-dev.json` and
`...-reasoning-off-dev.json`.

| Run | Correct of 40 | Error rows | Completion tokens of the 40 calls | Of them reasoning | Time for one question: mean, median | Cost | Time of the run |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Reasoning (the default) | 25 | 1 | 12,694 | 9,218 | 1.41 s, 1.22 s | $0.0055 | 19.9 s |
| `--reasoning none` | 26 | 0 | 3,002 | 0 | 0.87 s, 0.87 s | $0.0020 | 5.2 s |

- **No reasoning does not hurt, by the rule:** 26 against 25. It gained 2
  questions and lost 1, and 24 of the 40 answer texts are the same.
- It has 24 % of the completion tokens, 36 % of the cost and 62 % of the
  time for one question. The slowest question took 1.3 s and not 5.0 s.
- The error row of the run with reasoning is the token limit: the reasoning
  of one question did not stop before 4096 tokens.
- The run with 8 engines takes 5 to 20 s. The time includes the 8 copies of
  the store.
- This is one System 2 call for a short task. The curator call of a
  training has a longer prompt, and it has no measurement here.

## One abstract for each search (2026-12-06)

A harder search tool on the same corpus file: `--top-k 1`, so one search
gives one abstract and not 3. The run uses the first 20 pilot questions, 5
turns, and Qwen with the reasoning setting that the rule above selects. It
compares with the stored run of 3 abstracts that has the same reasoning
setting.

**The rule, written before the run.** A person gives each wrong answer one
cause, with the causes of the tables above. The tool makes real room for a
strategy if a search that a strategy can change and the reading of the
retrieved abstract together have 6 questions or more of 20. The limit of the
earlier rule is 4, one question is 5 points, and the same baseline gave 12
and 14, so 6 is the smallest count that is clearly above 4. The form of the
answer must have no more than half of the wrong answers. The report also
gives the answers with no search and the runs that end at the turn limit.

- 6 or more: build the runner call of the engine, then `no-rules` against
  `elench` with `rollout_branches` 2 and `curator_tries` 2.
- Less than 6: stop the work on PaperSearchQA and select a different task.

### Result

The rule above selected no reasoning. One run of 20 questions: 31 new calls
and 20 from the cache (the first turn of a question has the same request as
in the run with 3 abstracts). The file is
`results/search-qa-search-pilot-qwen-none-top1-pilot.json`.

| | 3 abstracts (`search-pilot-qwen-none`) | 1 abstract (`search-pilot-qwen-none-top1`) |
| --- | --- | --- |
| Correct of 20 | 13 | 12 |
| Mean turns | 2.05 | 2.45 |
| A search gave the gold abstract | 10 | 10 |
| Answers with no search | 4 | 4 |
| Runs that end at the turn limit | 1 | 2 |
| Completion tokens for one question | 172 | 232 |
| Answer time for one question | 2.0 s | 2.3 s |

The cause of each of the 8 wrong answers with 1 abstract, from a person:

| Cause | Wrong answers |
| --- | --- |
| The form of the answer | 3 |
| The question does not name its paper | 2 |
| A search that a strategy can change | 1 |
| The reading of the retrieved abstract | 1 |
| A fault of the tag format (the run stops with no search tag) | 1 |

**No real room for a strategy, by the rule.** The two causes that a
strategy can change have 2 of 20 questions, and the rule asks for 6. The
agent makes more searches with 1 abstract (2.45 turns and not 2.05), but it
does not find more gold abstracts and does not lose them: the count is 10
in the two runs. The 4 answers with no search are the same 4 questions.

The work on PaperSearchQA stops here. Four settings of this task (reasoning
on and off, a different agent model, 1 abstract) have 1 or 2 of 20
questions that a strategy can change. The engine has no runner call, and no
training ran.

## GDVBench with text only (2026-12-06)

GDVBench is the benchmark of the RACE paper where the paper shows its
largest gain (mean Jaccard 36.9 to 46.3). An input is a gene, a disease, a
mode of inheritance and one paper. The agent gives the experimental evidence
of the paper as entries with one of 11 categories, and ClinGen curators made
the reference entries. The score is graded, so the form of an answer text is
not a problem here.

```bash
$PY -I benchmarks/gdv_docs.py coverage
$PY -I benchmarks/gdv.py split
$PY -I benchmarks/gdv.py eval --split pilot --provider alibaba --reasoning none --run gdv-pilot
```

- **This is not the setting of the paper.** The paper parses each PDF with
  MinerU and reads page images with a vision model. `gdv_docs.py` takes the
  full-text XML of PubMed Central: paragraphs, figure and table captions and
  table cells as text blocks. A result that is only in a figure image or in
  a supplement is not in the text. The numbers do not compare with the paper.
- **Data.** The annotations and the SOP text are `capybaraczh/GDVBench` on
  Hugging Face (MIT). The three SOP files are equal. A paper comes from PMC
  under its own license: the XML stays in `benchmarks/data/` and no paper
  text is in git.
- **Search.** The rule of the RACE paper: the 5 blocks that have each
  keyword, with the most keyword occurrences first. A block is cut at 2000
  characters.
- **Agent.** Our own prompt, not the prompt of the RACE code (that code has
  no license file). The user text is the SOP file, the gene, the disease and
  the paper id. The answer is a JSON list of entries with the keys of the SOP.
  The turn limit is 20, as in the RACE code.
- **Score.** Written from the dataset card: each category is one of the 11
  SOP categories (the subtypes `A` and `B` and the kinds of protein
  interaction are merged), a predicted category matches one curator entry at
  most, and the score of an input is TP / (TP + FP + FN). The points of an
  entry have no score here.

### The limit for the PMC coverage, written before the check

The pilot continues only if 75 % or more of the 391 papers have usable text
(10,000 characters or more in the blocks), and 60 or more train inputs have
it: 20 for the pilot and 40 for a training.

**Result of the check (no paid call).** Each of the 391 papers has a PMC id
and a body in the XML. 388 have usable text (99 %): 92 of 92 train papers,
100 of 100 validation papers and 196 of 199 test papers. All 100 train
inputs have it. A paper has about 45,000 characters of text as a median.
6 old train papers are one block of scanned text: their lines go into blocks
of 1500 characters. The check passes the limit.

### The go rule for the GDVBench pilot, written before the first paid call

The pilot is one deterministic run with no rules for each of 20 train inputs
(`gdv_split.json`, seed 42, with 26 curator entries). The agent is Qwen
with `--reasoning none`, the token limit of 4096 and 8 workers. The estimate
is about 260 calls, and 420 at most. Two more train inputs are a smoke test
of the prompt and the tool format before the pilot.

A reference with no model: one entry of the most frequent category
(`Model Systems Non-human model organism`) for each pilot input has a mean
Jaccard of 0.350.

The judge model (Qwen with reasoning) reads the text that the agent could
read, the curator entries and the agent entries of each input with a score
below 1. Each error gets one cause, in three groups:

| Group | Cause |
| --- | --- |
| A: a rule can change it | A curator entry that the agent gave with a wrong category |
| | A curator entry that is in the text and that the agent did not report |
| | An agent entry that is no curator entry: the experiment of a different agent entry, a different experiment of the paper, or not evidence for this gene and disease |
| B: text only cannot give it | A curator entry that is not in the text (only in a figure image or a supplement) |
| C: a fault of the harness | No valid answer, an error row, or a run that ends at the turn limit |

A person reads each "not in the text" verdict and corrects a wrong one.

**Go** (build the runner call of the engine and train `no-rules` against
`elench`) only if the four conditions are true:

1. The mean Jaccard is 0.70 or less.
2. Group B has 6 or fewer of the 26 curator entries (25 %). With more, the
   task needs the page images.
3. Group A has an error in 8 or more of the 20 inputs, and it has two times
   the errors of group B or more.
4. Group C is in 3 or fewer inputs. With more, the harness gets a repair and
   the pilot runs again: there is no verdict.

A limit of the breakdown: an agent entry with the cause "a different
experiment of the paper" can be evidence that the curators scored and that
the dataset removed. One run cannot tell, so the report gives this count
separately.

### Pilot, run 1: no verdict

`results/gdvbench-gdv-pilot-pilot.json`: 158 calls, $0.025, 30 s. The mean
Jaccard is 0.17, below the reference with no model (0.35).

Group C has 6 of the 20 inputs, so by condition 4 there is no verdict. The
raw replies show the fault. With no reasoning, the model did not obey the
tool format on its first turn:

- 3 inputs: an answer from memory with no search, as Markdown text and not
  as a JSON list. One of them names authors that the paper does not have.
- 1 input: an empty list on turn 1, with no search (the score counted it as
  a valid answer).
- 1 input: a search in the tool-call format of the model
  (`<tool_call><function=search>`), which the harness did not read.
- 1 input: an answer with no text from the provider (the error row).

**The repair of the harness.** The system prompt says that the first reply
must be a search. A reply that the harness cannot use gets a correction as
its step, and the run continues: an answer before the first search, a reply
with no tag, and an answer that is not a JSON list. The harness reads the
keyword list of a tool call in the format of the model. Nothing else is
different. The pilot runs again one time as `gdv-pilot-2`.

### Pilot, run 2: the rule says go

`results/gdvbench-gdv-pilot-2-pilot.json`: 258 calls (241 of the agent and
17 of the judge), 1.38 million prompt tokens, $0.026, 41 s with 8 workers.
A run has 12.1 turns as a mean.

| | Run 2 |
| --- | --- |
| Mean Jaccard of the 20 inputs | 0.25 (the reference with no model has 0.35) |
| Precision, recall (on the 26 curator entries) | 0.38, 0.38 |
| TP, FP, FN | 10, 16, 16 |
| Inputs with a Jaccard of 1 | 2 |
| Inputs with an empty list as the answer | 8 |
| Inputs with a correction of the harness | 4 |

| Group | Cause | Entries | Inputs |
| --- | --- | --- | --- |
| A | A wrong category | 1 | 17 with an error of group A |
| A | In the text, not reported | 14 | |
| A | An agent entry that is no curator entry: a different experiment of the paper | 15 | |
| A | An agent entry that is no curator entry: the experiment of a different agent entry | 1 | |
| B | Not in the text | 0 | 0 |
| C | No valid answer (a search on the last turn) | 2 | 1 |
| C | A run that ends at the turn limit | - | 2 (one is the input above) |

**The rule says go.** The mean Jaccard is 0.25 (the limit is 0.70). Group B
has 0 of the 26 curator entries (the limit is 6). Group A has an error in 17
inputs (8 or more) and 31 errors (two times group B or more). Group C is in
2 inputs (3 or fewer).

**A person checked the 14 entries "in the text, not reported"** with
keywords of each experiment on the text blocks: each experiment is in the
text, in the part of a block that the agent can get. One paper is scanned
text that names the gene "clone 73". The judge gave no "not in the text"
verdict to check. The 14 entries are 12 experiments: two inputs have two
equal curator rows after the merge of the subtypes, so an agent that counts
an experiment one time cannot get a score of 1 there.

What the missed entries show:

- **The paper does not relate its experiments to the disease.** In 7 of
  the 8 answers that are an empty list, the last reply of the agent gives
  this cause in its own words: it found the experiments, but "the paper
  does not mention or study the disease". These are papers about the gene
  product (a yeast ortholog, a binding partner, the expression in a tissue),
  some from before the disease was known. The curators score them. In 5 of
  the 10 papers with a missed entry, the text does not have the head word of
  the disease name. The 8th empty list came after 2 searches with no result.
- **Our prompt is a part of this.** The system prompt asks for evidence
  "for the role of the gene in the disease" and permits an empty list. The
  SOP has the same condition, but a base prompt with different words can
  give fewer empty lists. The recall of this pilot is 0.38, and the base
  agent of the paper has 0.69 in its own setting.
- **The paper does not use the gene symbol.** 5 of these papers do not
  have the gene symbol: they have a different name for the gene product
  (Mgm1 for OPA1, uroplakin III for UPK3A, peripherin for PRPH, MuRF1 for
  TRIM63, the delta subunit of AP-3 for AP3D1). The agent finds the name in
  most of them, after searches with no result.
- **Keyword use.** Some searches give a phrase of many words as one
  keyword, which matches no block.
- **Extra entries.** The agent divides one experiment into two or three
  entries (one for each figure), or adds a second category for it. The SOP
  says that a piece of evidence counts one time. Some of the 15 extra
  entries can be evidence that the curators scored and that the dataset
  removed: this run cannot tell.

Limits of this result:

- One run of 20 inputs with no reasoning. Run 1 had no verdict, and the
  harness changed one time between the two runs.
- The score is below the reference with no model, and 7 of the 20 answers
  are an empty list for one cause. A large part of the room can be one rule
  ("score an experiment that the paper does not relate to the disease").
  A line in the base prompt can do the same, so a gain of a playbook here
  shows that the curator finds that rule, not more.
- The gain of the paper is precision (39 to 52), with a lower recall. In
  this pilot that is the extra entries, not the missed entries. The extra
  entries have the weakest evidence here: the verdicts of the judge only.
- No reasoning is a part of the result. It caused the faults of run 1, and
  the same inputs with reasoning have no measurement.
- A person checked the missed entries. The causes of the extra entries are
  the verdicts of the judge only.
- The reading of the text only lost no curator entry in this pilot. The
  three test papers with no usable text stay a loss in a full run.

### The same 20 inputs with reasoning (2026-12-06)

Run 2 has no reasoning. This run (`gdv-pilot-reasoning`) has the same 20
inputs, the same prompt, the same harness and the same token limit of 4096,
with the reasoning of the model on (its default). The estimate is about 260
calls, and 420 at most.

**What counts, written before the run.**

- Reasoning removes the empty lists if 2 or fewer of the 20 answers are an
  empty list (run 2 has 8). The empty lists stay if 5 or more are there.
- If they stay, the next step is a check of the words of our base prompt
  against the SOP text, with no paid call, before a change of the prompt.
- An answer that the token limit cuts is an error row. With an error row or
  no valid answer in more than 3 inputs, the run gives no verdict.
- 20 inputs give a direction: one input is 5 points of the mean.

**Result.** `results/gdvbench-gdv-pilot-reasoning-pilot.json`. The first
start of the run stopped on a network fault, and the second start read its
318 answers from the cache.

| | No reasoning (run 2) | Reasoning |
| --- | --- | --- |
| Mean Jaccard of the 20 inputs | 0.25 | 0.36 |
| Precision | 0.38 | 0.39 |
| Recall | 0.38 | 0.65 |
| TP, FP, FN | 10, 16, 16 | 17, 27, 9 |
| Answers that are an empty list | 8 | 1 |
| Error rows (an answer that did not stop before 4096 tokens) | 0 | 3 |
| On the inputs with an answer: Jaccard, recall | 0.25, 0.38 (20 inputs) | 0.43, 0.85 (17 inputs) |
| Agent entries for one answer (a curator has 1.3) | 1.3 | 2.6 |
| Mean turns, runs at the turn limit | 12.1, 2 | 20.0, 17 |
| LLM calls | 258 | 408 |
| Completion tokens for one input | 713 | 17,393 |
| Answer time for one input | 10.7 s | 78.1 s |
| Cost of the run | $0.026 | $0.158 |

- **Reasoning removes the empty lists:** 1 of 20, and the limit is 2. With
  the same prompt, the model scores an experiment that the paper does not
  relate to the disease. So the words of the base prompt are not a hard
  limit: the model with no reasoning reads them to the letter.
- **The score does not clearly go up.** The difference of the mean Jaccard
  is 0.11, and its standard error is 0.10: 8 inputs are higher with
  reasoning, 7 are lower and 5 are equal. Reasoning moves the errors from
  missed entries to extra entries. The two inputs with a score of 1 with no
  reasoning have 0.5 with reasoning, each with one extra entry.
- **The numbers are near the base agent of the paper,** which has Jaccard
  0.369, precision 0.393 and recall 0.691. This is not a reproduction: 20
  inputs, a different model, text only and our own scorer. The room that
  stays is precision: the judge gives 25 of the 27
  extra entries a cause (24 are a different experiment of the paper, 1 is
  the same experiment two times), and 2 are in an input where the judge
  answer did not stop before the token limit.
- **3 inputs are error rows, and they are not random.** One agent call did
  not stop before 4096 tokens: the last turn with the answer in 2 inputs,
  and turn 18 in 1. Each of the 3 inputs has 2 curator entries, and the
  pilot has only 6 such inputs. So the limit cuts the answers with the most
  evidence, and the recall of 0.85 on the inputs with an answer is too high.
  This is at the limit of the rule (more than 3 gives no verdict).
- **The extra entries, from a person, for 4 inputs with 13 of them:** 6 are
  one more part of the experiment of the curators (one more phenotype of the
  same knockout mouse, one more test of the same knockdown), which the SOP
  counts one time. 7 are a different experiment with a different category
  (expression, biochemical function, protein interaction) that the curators
  did not score, or that the dataset removed. The judge gave the two kinds
  the same cause.
- **Each run with reasoning goes to the turn limit.** The agent makes 19
  different searches and answers only on the last turn.
- **The cost of reasoning:** 7 times the answer time and 6 times the cost
  for one input.

### A fair base prompt with no reasoning (2026-12-06)

The arms will train with no reasoning: one run is 12 calls and 11 s, and
not 20 calls and 78 s. With no reasoning, the model reads the condition "for
the role of the gene in the disease" to the letter and gives an empty list
for a paper that does not name the disease. The system prompt gets one line
for this, with the words of the SOP categories ("consistent with the
phenotype", "relevant to the disease"):

> The paper does not have to name the disease. As the categories say, an
> experiment counts if it shows a function, an interaction, an expression or
> a phenotype that is relevant to the disease or consistent with it.

The line is a part of the base prompt of each arm, as the format line of
`race_qa.py`. A person read the 20 pilot inputs before this line, so the
measurement uses 20 different train inputs (`fresh` in `gdv_split.json`,
with 29 curator entries, and one paper is also in the pilot, for a different
gene). The run is `gdv-fresh-line`: no reasoning, the token limit of 4096,
8 workers, about 260 calls and 420 at most.

**What counts, written before the run.** The base prompt is fair and fast if
the four conditions are true:

1. 3 or fewer of the 20 answers are an empty list for an input with a
   curator entry in the text.
2. The recall is 0.55 or more (the run with reasoning has 0.65).
3. Precision is the larger gap: the false positives are not fewer than the
   false negatives.
4. An error row or no valid answer is in 3 or fewer inputs.

A limit: no run measures these 20 inputs without the line. The effect of the
line is a comparison with the 20 pilot inputs, which are different inputs.

**Result.** `results/gdvbench-gdv-fresh-line-fresh.json`: 168 calls, $0.030,
38 s with 8 workers. A run has 7.8 turns as a mean and 8.8 s of answer time.

| | Pilot inputs, no line (run 2) | Pilot inputs, reasoning | Fresh inputs, with the line |
| --- | --- | --- | --- |
| Reasoning | No | Yes | No |
| Mean Jaccard | 0.25 | 0.36 | 0.29 |
| Precision | 0.38 | 0.39 | 0.36 |
| Recall | 0.38 | 0.65 | 0.59 |
| TP, FP, FN | 10, 16, 16 | 17, 27, 9 | 17, 30, 12 |
| Answers that are an empty list | 8 | 1 | 3 |
| Error rows | 0 | 3 | 2 |
| Agent entries for one answer | 1.3 | 2.6 | 2.6 |
| Mean turns | 12.1 | 20.0 | 7.8 |
| Cost of the run | $0.026 | $0.158 | $0.030 |

**The base prompt is fair and fast, by the four conditions.** 3 answers are
an empty list (3 or fewer). The recall is 0.59 (0.55 or more). The false
positives are 30 and the false negatives are 12, so precision is the larger
gap. 2 inputs are error rows (3 or fewer). The first and the last condition
pass at or near their limit.

- **The empty lists.** One of the 3 has the cause of the pilot (a paper
  about the structure of a protein complex, "no evidence for the disease").
  One came after 2 searches with no result. One gives no cause.
- **The error rows.** In 2 runs, the provider gave an answer with no text
  on turn 6 or 7, after good searches. The harness makes such a run an
  error. A correction step for an empty reply is a repair for the runner.
- **The judge:** 29 extra entries are "a different experiment of the
  paper", and one input has no cause, because the judge answer did not stop
  before the token limit. The reading of a person for the pilot inputs says
  that about half of such entries are one more part of the experiment of the
  curators.
- **The limit of this comparison:** the columns have different inputs. The
  fresh inputs have no run without the line.

**The run again, to complete the 2 error rows** (6 new calls, the other 168
from the cache). One of the two inputs has an answer now, and the other got
a reply with no text again. The result file has these numbers:

| | First run | Completed |
| --- | --- | --- |
| Mean Jaccard | 0.29 | 0.31 |
| Precision, recall | 0.36, 0.59 | 0.37, 0.62 |
| TP, FP, FN | 17, 30, 12 | 18, 31, 11 |
| Empty lists, error rows | 3, 2 | 3, 1 |

The four conditions pass with the two sets of numbers.

- **The reply with no text** has the finish reason `stop`, no content and 5
  completion tokens. It was in 3 of the 60 runs with no reasoning (1 in run
  1 of the pilot, 0 in run 2, 2 here), and one time more in the second
  start. The harness must give it a correction step or a new try
  before a training: a training step has up to 6 runs.
- **Where the 11 false negatives are:** 4 in the 3 empty lists, 1 in the
  error row, 4 in one input where the curators have 6 rows of 2 categories
  and the agent gave one entry for each, and 2 in two other inputs. The
  other 13 inputs miss nothing.
- **The extra entries are not from the line.** The agent has 2.6 entries
  for one answer here, and 2.6 with reasoning and no line on the pilot
  inputs (different inputs).
- **An answer after one search** (one input, 4 entries on turn 2) has its
  entries in the 5 passages of that search. It is not an answer from memory.
- **The spread for a dev set.** The standard deviation of the Jaccard of one
  input is 0.26. The standard error of a mean is 0.057 with 20 inputs, 0.040
  with 40 and 0.026 with 100. The gain of the paper is 0.09.

### Two equal runs (2026-12-06)

The gate of a training step compares one run with one run on one input:
`v_post > v_pre`. A different playbook gives a different prompt, and a
different prompt can change a run with no effect of a rule. Two runs with an
equal prompt give the floor of this noise. The check runs the 20 fresh
inputs a second time with a cache of its own (`gdv-fresh-line-b`, no judge,
about 170 calls), after the first run is complete with the new step for a
reply with no text.

**What "reasonable" means, written before the run.** The noise is
reasonable if 4 or fewer of the 20 inputs have a different Jaccard in the
two runs, and the two means differ by 0.057 or less (one standard error of
20 inputs). The report gives each change, and the number of steps of a
training of 40 steps with 2 tries where an edit with no effect passes the
gate: 40 × (1 − (1 − q)²), where q is the share of inputs with a higher
score in the second run. If the noise is not reasonable, the work stops
before the runner, and the gate gets no change without a decision.

**Result: the noise is not reasonable by this rule.** The first run is
complete now (the last error row got its answer after a correction step:
mean Jaccard 0.36, precision 0.38, recall 0.66). The second run made 194
calls for $0.017.

| | Run A (`gdv-fresh-line`) | Run B (`gdv-fresh-line-b`) |
| --- | --- | --- |
| Mean Jaccard | 0.364 | 0.351 |
| Precision, recall | 0.38, 0.66 | 0.37, 0.62 |
| Error rows | 0 | 0 |

| The 20 inputs, run B against run A | Inputs |
| --- | --- |
| A different Jaccard | 8 (the limit is 4) |
| Higher in run B, lower in run B | 4, 4 |
| The same categories in the answer | 10 |
| The same list of searches | 1 |

- **The means agree** (a difference of 0.013), so a dev set of 100 inputs
  measures an arm well.
- **One input does not.** The changes of the 8 inputs are 0.05, 0.05, 0.08,
  0.08, 0.17, 0.17, 0.17 and 0.50. A real gain on one input has the same
  size: one extra entry less moves a score from 0.33 to 0.50.
- **The model is not repeatable at temperature 0 with a seed.** 19 of the 20
  runs have different searches in the two runs.
- **For the gate:** q is 0.2. In a training of 40 steps with 2 tries, an
  edit with no effect passes `v_post > v_pre` in about 14 steps (8 steps
  with 1 try). The leave-out reward of a rule has the same noise.

By the rule above, the work stops here, before the runner. The gate has no
change.

## Rule evolution on GDVBench (2026-12-06)

`gdv_arms.py` trains and measures a playbook for the agent of `gdv.py`. The
agent is the task runner of the engine (`runner` of `evolve_rules_step` and
`run_task`): the engine gives it the rules as the context text, and each run
goes into the API cache with the version text of the runner (the model, the
provider, the reasoning setting, the limits and a hash of the prompts).

```bash
$PY -I benchmarks/gdv_arms.py train --arm elench --provider alibaba --reasoning none --run gdv-arms
$PY -I benchmarks/gdv_arms.py eval --arm no-rules --split dev --provider alibaba --reasoning none --run gdv-arms
$PY -I benchmarks/gdv_arms.py eval --arm elench --split dev --provider alibaba --reasoning none --run gdv-arms
```

| Arm | Training | Rules in a context |
| --- | --- | --- |
| `no-rules` | None | None. The prompt is the prompt of the runs above |
| `elench` | One `evolve_rules_step` for each of the 40 train inputs, with the gate and the leave-out probes | Each rule (`rule_routing_threshold` 0): the rules are about the procedure, and the text of an input (a gene, a disease, a paper id) gives Jev nothing to route them with |

- **Settings of the training:** `eval_runs` 3 and `min_gain` 0.10 (from the
  check of two equal runs above), `rollout_branches` 2, `curator_tries` 2,
  and the bandit values of the RACE code (`ucb_beta` 0.2, `ema_alpha` 0.2).
  The 3 runs of a score run at the same time. A sample run has the
  temperature 1.0 and continues after some of the first steps of the first
  measured run.
- **The models:** the agent and the curator (System 2 of the engine) are
  Qwen with `--reasoning none` and the token limit of 4096. Jev scores the
  steps of the runs for the evidence text.
- **The curator gets the curator entries of ClinGen** in the goal text, as
  the reflector of RACE gets the reference. The agent does not get them.
- **Sets** (`gdv_split.json`): `train` is 40 inputs of the train file that
  no run and no person used before (64 curator entries). 2 of their papers
  are also in the pilot or fresh sets, for a different gene or disease. `dev` is the 100
  inputs of the validation file (143 curator entries), which no run used
  before. No paper is in the two sets. One gene with its disease is in the
  two sets, with different papers. The test file has no use at this time.
- **A free check of the engine path:** `eval --arm no-rules` on the 20 fresh
  inputs reads the 157 model calls of run A from the cache and gives the
  score of run A for each of the 20 inputs.

### The rule for a real gap on dev, written before the first training

Each arm has one run for each of the 100 dev inputs. For each input, d is
the Jaccard of `elench` minus the Jaccard of `no-rules`. The gap is real only
if the two conditions are true:

1. The mean of d is 0.05 or more.
2. The 95 % interval of the mean (the mean ± 1.96 × the standard deviation
   of d / 10) does not have 0 in it.

The same rule with the opposite sign says that `elench` is worse. If not,
there is no real gap. The report also gives the precision, the recall, the
entries for one answer, the playbook and the cost. The other arms and the
test file run only after a real gap for `elench`.

### Result on dev: a real gap, with a playbook that has a fault

The files are `results/gdvbench-gdv-arms-train.json` and
`results/gdvbench-gdv-arms-dev.json`.

**The training** (40 steps, 30 minutes): 19 steps kept an edit, 16 had edits
that the gate did not keep, 3 had no edit and 2 had an edit that cannot be
applied. No step had an error. 38 steps made a leave-out probe, and 21 steps
used the second try of the curator. The playbook has 12 rules and 1072
tokens at the end.

**Dev** (100 inputs, one run for each input and arm, no error row):

| | `no-rules` | `elench` |
| --- | --- | --- |
| Mean Jaccard | 0.291 | 0.478 |
| Precision | 0.31 | 0.53 |
| Recall | 0.67 | 0.66 |
| TP, FP, FN | 96, 213, 47 | 95, 84, 48 |
| Inputs with a Jaccard of 1 | 6 | 26 |
| Entries for one answer (a curator has 1.4) | 3.1 | 1.8 |
| Answers that are an empty list | 14 | 12 |
| Mean turns | 11.1 | 9.8 |
| Rules, playbook tokens | 0, 0 | 12, 1072 |

**The gap is real, by the rule above.** The mean of the paired difference
is +0.187, and its 95 % interval is +0.122 to +0.252 (standard deviation
0.330). `elench` is higher for 58 inputs, lower for 11 and equal for 31.

- **The gain is precision, as in the paper.** The agent gives 1.8 entries
  for one answer and not 3.1, and the recall is the same. The gain is there
  for the 71 inputs with one curator entry (0.26 to 0.46) and for the 29
  inputs with more (0.38 to 0.52).
- **It is more than a shorter answer.** A control with no model call: the
  `no-rules` answer cut to its first entry has a Jaccard of 0.40 (precision
  0.61, recall 0.36), and cut to its first two entries 0.36. The playbook
  has 0.48, because the recall stays.
- **Each dev input had each rule:** the rule tokens of each context are
  1072.

**The fault of the playbook: its rules speak of text that the agent does
not get.** The curator of the rules gets the ClinGen entries in the goal
text. Each of the 12 rules refers to them as a part of the task: "when the
task provides an evidence entry with its category", "the curator's list is
exhaustive", "use terms from the description of the evidence entry". The
agent gets no such entry, in the training and on dev. The prompt of the
curator says that the agent does not get the goal, but the curator, with no
reasoning, wrote the rules this way. The same fault was in round 1 of the
BioASQ training.

- No answer of a dev input is in a rule, and no paper is in the two sets,
  so the gain is not a leak. The rules work through their second half: one
  entry for one experiment, no extra entry, no second category for the same
  experiment.
- 2 of the 12 rules have the name of the gene product of a train input as
  an example: "saposin B" (the gene PSAP) and "FX" (the gene GFUS). No rule
  has a gene symbol or a disease name.
- The playbook says few things in many words: most of the 12 rules are one
  of two orders (no extra entry, the category of the entry) in 1072 tokens.
- 2 rules about the search say to try a different name of the gene after a
  search with no result.

**The cost:**

| Part | LLM calls | Cost | Time |
| --- | --- | --- | --- |
| `no-rules` on dev | 1,110 | $0.099 | 150 s |
| Training: the agent | 3,805 | $0.326 | 1,824 s |
| Training: the curator | 61 | $0.017 | (in the training) |
| `elench` on dev | 978 | $0.098 | 131 s |
| Total | 5,954 | $0.54 | 35 minutes |

**Free checks of the result** (no paid call):

- **The reference with no model on dev** (one entry `Model Systems
  Non-human model organism` for each input) has a mean Jaccard of 0.36.
  `no-rules` is below it, and `elench` is above it.
- **The gain is not a guess of the frequent category.** The entries that
  match a curator entry are about the same in the two arms for each
  category (for example 41 and 43 of the 45 model-organism entries). The
  playbook removes entries: 79 to 48 for the model organism, 42 to 25 for
  the functional alteration, 31 to 11 for the expression. It also loses
  expression entries that match (9 to 5 of 17).
- **`Biochemical Function` is missed by the two arms:** 1 of 15.
- **No answer is from memory.** Each answer with an entry, in the two arms,
  has a search that gave a passage.
- **`prune_rules` retires no rule:** each rule has a mean of 0.50 or more,
  and the call takes only a rule with a mean below 0.5.

Limits: one training and one run of each arm on dev, so the interval does
not cover a second training. The curator had no reasoning. A line in the
base prompt can give a part of this gain (the SOP says that a piece of
evidence counts one time): no run measured that. The test file had no use.

### A second training with a label on the goal text (2026-12-06)

One change: the goal text of each training step starts with a label for the
curator of the rules. It says that the text is a reference for the writer of
the rules only, that the agent never gets it, and that a rule must be useful
for an agent that does not know these entries. The curator has no reasoning,
as before. `--curator-reasoning` can give the curator a different setting
from the agent: it has no use in this run.

**The pass rule for the rule texts, written before the probe.** A person
reads each rule that a step keeps. A rule fails if it refers to something
that the agent does not get: an evidence entry, a list or a category that
"the task provides", the curators, the reference, or the score of an answer.
A playbook also fails if two of its rules say the same thing. The probe is 3
training steps (`gdv-arms-probe`, about 300 calls). The training of 40 steps
(`gdv-arms-2`) starts only if no rule of the probe fails. If a rule fails,
the next probe gives the curator reasoning, and nothing else changes.

This is a second look at the dev inputs: the test file stays out of it.

**The probes** (3 steps each, on the first 3 train inputs):

| Probe | Curator | Calls | Result |
| --- | --- | --- | --- |
| `gdv-arms-probe` | The label, no reasoning | 144 | No rule refers to the goal text. But 2 of the 3 kept rules say the same thing (do not divide one experiment into many entries): the playbook fails the pass rule |
| `gdv-arms-probe-2` | The label, reasoning, the limit of 4096 tokens | 101 | 2 of the 3 steps are an error: the reasoning of the curator did not stop before the limit |
| `gdv-arms-probe-3` | The label, reasoning, a limit of 16,384 tokens for the curator only | 119 | No error. 4 rules in 2 kept edits, each about a different thing. No rule refers to an entry, a list or the reference. The probe passes |

So the second training has three changes, not one: the label, reasoning for
the curator, and a token limit of 16,384 for the curator
(`--curator-reasoning default --curator-max-tokens 16384`). The agent keeps
no reasoning and the limit of 4096.

One note on the pass: a rule of probe 3 ends with "every additional entry
adds no credit and dilutes the answer". It names no score of the task, and
the SOP says that a piece of evidence counts one time, so it passes. The
final playbook gets the same reading.

### Result of the second training

The files are `results/gdvbench-gdv-arms-2-train.json` and
`results/gdvbench-gdv-arms-2-dev.json`.

**The training** (40 steps, 44 minutes): 29 steps kept an edit, 9 had edits
that the gate did not keep, 1 had no edit, and 1 is an error (an answer of
the agent did not stop before 4096 tokens). The curator with reasoning
writes a rule again more often than it adds one: the kept edits have 42
`replace`, 23 `add` and 11 `retire`. The playbook has 12 rules and 1974
tokens at the end.

**Dev** (the same 100 inputs, and `no-rules` comes from the cache, with the
numbers of the first run):

| | `no-rules` | `elench`, playbook 1 | `elench`, playbook 2 |
| --- | --- | --- | --- |
| Mean Jaccard | 0.291 | 0.478 | 0.486 |
| Precision | 0.31 | 0.53 | 0.56 |
| Recall | 0.67 | 0.66 | 0.56 |
| TP, FP, FN | 96, 213, 47 | 95, 84, 48 | 80, 62, 63 |
| Inputs with a Jaccard of 1 | 6 | 26 | 30 |
| Entries for one answer | 3.1 | 1.8 | 1.4 |
| Mean turns | 11.1 | 9.8 | 7.6 |
| Rules, playbook tokens | 0, 0 | 12, 1072 | 12, 1974 |
| Jaccard, 71 inputs with 1 curator entry | 0.26 | 0.46 | 0.52 |
| Jaccard, 29 inputs with 2 or more | 0.38 | 0.52 | 0.40 |

**The gap to `no-rules` is real again:** the paired difference is +0.195,
with a 95 % interval of +0.123 to +0.268 (higher for 57 inputs, lower for
14, equal for 29).

**The two playbooks have the same score.** Playbook 2 minus playbook 1 is
+0.008, with an interval of -0.064 to +0.080. They get there in different
ways: playbook 2 gives fewer entries (1.4), so its precision is higher and
its recall is lower. It gains on the inputs with one curator entry and
loses on the inputs with more: there its recall is 0.46, and `no-rules` has
0.68.

**The rule texts, by the pass rule:**

- **No rule refers to the goal text.** None of the 12 rules speaks of an
  entry, a list or a category that the task provides, of the curators or of
  the reference. One rule says that "an empty list matches nothing, while
  one well-documented entry can match": this is the nearest to a word about
  the score.
- **No rule has a name from a train input.**
- **The playbook is not free of repeats.** 3 rules give the same advice for
  a search with no result (one broad word: a tissue, a protein family, a
  domain, a method), and 3 rules say to put the experiments that support a
  finding into its entry. The rules are long: 164 tokens as a mean.
- **One rule has a claim that is wrong for this set:** "for most
  gene-disease pairs the stated finding is the detection, level or
  localisation of the gene product". The most frequent curator category is
  the model organism. This rule and two others came in the last 3 steps and
  have one trial each.

More checks, with no paid call: each answer with an entry has a search that
gave a passage. `prune_rules` retires no rule (no mean is below 0.5). The
expression entries that match go down again: 9 for `no-rules`, 5 for
playbook 1, 3 for playbook 2, of 17. `Biochemical Function` stays at 1 of 15.

**The cost of this round:**

| Part | LLM calls | Cost | Time |
| --- | --- | --- | --- |
| 3 probes | 364 and 13 of the curator | $0.05 | 5 minutes |
| Training: the agent | 3,816 | $0.344 | 44 minutes |
| Training: the curator (with reasoning) | 46 | $0.082 | (in the training) |
| `elench` on dev | 755 | $0.082 | 113 s |
| Total | 4,994 | $0.56 | 51 minutes |

Limits: dev was used two times, so the numbers of playbook 2 on dev are not
a clean measurement any more. The test file had no use. Each training is
one run.

### The `ace-style` arm and the test set (2026-12-06)

Playbook 2 is frozen as the playbook of `elench`: the store of `gdv-arms-2`,
12 rules, 1974 tokens. No more training of `elench` runs.

**`ace-style`** is the engine with the gate off (`gate_edits = false`) and
no leave-out probe (`probe_rules = false`): each set of edits that can be
applied stays, and no rule gets a value. This is not ACE itself. All other
settings are those of the second `elench` training: the label on the goal
text, the curator with reasoning and a limit of 16,384 tokens, the agent
with no reasoning and 4096 tokens, 3 runs for `v_pre`, 2 sample runs, each
rule in each context, the same 40 train inputs in the same order.

```bash
$PY -I benchmarks/gdv_arms.py train --arm ace-style --provider alibaba --reasoning none \
    --curator-reasoning default --curator-max-tokens 16384 --max-calls 7000 --run gdv-arms-2
$PY -I benchmarks/gdv_arms.py eval --arm ace-style --split dev ... --run gdv-arms-2
$PY -I benchmarks/gdv_arms.py compare --split dev --run gdv-arms-2
```

`compare` adds `comparisons` to the result file: for each pair of arms, the
paired difference of the Jaccard of each input, with its 95 % interval.

**The test set** is each input of the test file with usable text: 197
inputs of 196 papers, with 272 curator entries (`test` in
`gdv_split.json`). No paper of it is in the train file or in the validation
file. 6 of its gene-disease pairs are also in the 40 train inputs, and 16
in dev, each with a different paper. No rule of playbook 2 has a gene or a
disease name.

**The rule for the test set, written before its run.** The test set runs
one time: one run for each input and each of the three arms, with the
frozen playbooks. An error row has the score 0.

1. `elench` against `no-rules` is the first question. The gap is real if
   the mean of the paired difference is 0.05 or more and its 95 % interval
   does not have 0 in it: the rule of dev.
2. `elench` against `ace-style` gets the same rule in the two directions:
   better, worse, or no real gap. The report gives the playbook tokens of
   the two arms with it.
3. The numbers of dev do not go into a claim: dev was used two times.

### `ace-style` on dev

The training of `ace-style` (40 steps, 21 minutes): 32 steps kept their
edits with no gate, 7 had no edit and 1 is an error (an answer of the agent
did not stop before 4096 tokens). The playbook has 29 rules and 5628 tokens.
No rule refers to the goal text, and no rule has a train gene symbol.

| Dev, 100 inputs | `no-rules` | `ace-style` | `elench` |
| --- | --- | --- | --- |
| Mean Jaccard | 0.291 | 0.388 | 0.486 |
| Precision, recall | 0.31, 0.67 | 0.40, 0.63 | 0.56, 0.56 |
| Rules, playbook tokens | 0, 0 | 29, 5628 | 12, 1974 |

Paired differences on dev: `elench` minus `ace-style` is +0.098 (interval
+0.028 to +0.168), and `ace-style` minus `no-rules` is +0.097 (+0.039 to
+0.156). Dev is not a clean measurement for `elench` (two looks).

### Test result (2026-12-06, one run)

`results/gdvbench-gdv-arms-2-test.json` has the three arms, the playbooks
and the paired differences. One run for each of the 197 inputs and each
arm, with the frozen playbooks. No error row.

| Test, 197 inputs | `no-rules` | `ace-style` | `elench` |
| --- | --- | --- | --- |
| Mean Jaccard | 0.270 | 0.426 | 0.459 |
| Precision | 0.30 | 0.42 | 0.54 |
| Recall | 0.64 | 0.67 | 0.52 |
| TP, FP, FN | 173, 398, 99 | 182, 247, 90 | 142, 122, 130 |
| Inputs with a Jaccard of 1 | 7 | 31 | 58 |
| Entries for one answer (a curator has 1.4) | 2.9 | 2.2 | 1.3 |
| Answers that are an empty list | 25 | 8 | 20 |
| Mean turns | 11.7 | 8.7 | 8.2 |
| Rules, playbook tokens | 0, 0 | 29, 5628 | 12, 1974 |
| Jaccard, 138 inputs with 1 curator entry | 0.24 | 0.42 | 0.49 |
| Jaccard, 59 inputs with 2 or more | 0.35 | 0.45 | 0.40 |

| Paired difference of the Jaccard | Mean | 95 % interval | Higher, lower, equal |
| --- | --- | --- | --- |
| `elench` minus `no-rules` | +0.189 | +0.139 to +0.239 | 100, 33, 64 |
| `elench` minus `ace-style` | +0.033 | -0.014 to +0.080 | 64, 47, 86 |
| `ace-style` minus `no-rules` | +0.156 | +0.117 to +0.195 | 106, 22, 69 |

By the rule that was written before the run:

1. **`elench` against `no-rules`: a real gap.** The mean difference is
   +0.189, and the interval does not have 0.
2. **`elench` against `ace-style`: no real gap.** The mean difference is
   +0.033, below 0.05, and the interval has 0. `elench` gets this score with
   1974 playbook tokens, and `ace-style` with 5628: 35 %.

- **The two playbooks gain in different ways.** `elench` cuts the extra
  entries (1.3 for one answer, precision 0.54) and loses recall (0.52).
  `ace-style` keeps the recall (0.67) with a smaller gain in precision
  (0.42). `elench` is better on the inputs with one curator entry, and
  `ace-style` on the inputs with more.
- **The difference of `elench` and `ace-style` on dev (+0.098) is not there
  on test (+0.033).**
- **References with no model:** one entry of the most frequent category
  for each input has 0.347, and the `no-rules` answer cut to its first entry
  has 0.364. The two playbooks are above them.
- **No answer is from memory:** each answer with an entry, in the three
  arms, has a search that gave a passage. Each input of an arm with rules
  had each rule of its playbook.

**The cost of this round:**

| Part | LLM calls | Cost | Time |
| --- | --- | --- | --- |
| `ace-style` training (the agent, and 38 calls of the curator) | 1,452 | $0.20 | 21 minutes |
| `ace-style` on dev | 849 | $0.10 | 124 s |
| Test, `no-rules` | 2,286 | $0.19 | 300 s |
| Test, `elench` | 1,610 | $0.16 | 225 s |
| Test, `ace-style` | 1,717 | $0.20 | 251 s |
| Total | 7,914 | $0.86 | 36 minutes |

Limits of the test result:

- One training for each arm and one run for each input. An interval is for
  these inputs with these two playbooks. It does not cover a second
  training, and two equal runs of one input can differ.
- The score counts the categories of the entries only, not their text and
  not their points.
- Text only: the numbers do not compare with the RACE paper, which reads
  page images and has a different model.
- The base prompt has one line from the SOP that the pilot inputs gave the
  reason for. A different base prompt can change the room for a playbook.
- `ace-style` is the engine with the gate off, not ACE itself.

## A conclusion with a missing edge (2026-12-07)

The agent gives the manifest of a conclusion. The engine does not make sure
that the manifest is full. The 20 scenarios give each manifest by hand, and
each manifest is full. Thus the runs before this one did not measure a
missing edge.

The mode `elench-missing-edge` removes the first fact from each manifest.
The facts and the Jev edges are the same as for `elench`. The engine refuses
an empty manifest. Thus the mode cannot remove the only source of a
conclusion: that is 8 of the 14 update scenarios. The mode uses the other 6.
An agent can also give the id of a wrong item for a conclusion with one
source. The suite does not measure that case.

```bash
$PY -I benchmarks/drm_mini.py --provider alibaba --distractors 42 --top-k 5 --kinds update \
    --modes elench,elench-missing-edge --run drm-missing-edge \
    --cache-dir benchmarks/runs/drm-distract --max-tokens 0
```

`--cache-dir` and `--max-tokens 0` read the engine answers of the run
`drm-distract`. 42 distractors, 5 places in the context:

| Mode | Scenarios | SourceUpdate | DerivedUpdate | New fact in context | Old conclusion in context |
| --- | --- | --- | --- | --- | --- |
| `elench` | 14 | 14 of 14 | 14 of 14 | 14 of 14 | 0 of 14 |
| `elench`, the 6 scenarios of the mode below | 6 | 6 of 6 | 6 of 6 | 6 of 6 | 0 of 6 |
| `elench-missing-edge` | 6 | 6 of 6 | 1 of 6 | 2 of 6 | 5 of 6 |

- The new value supersedes the first fact in 6 of 6 scenarios. But no
  conclusion becomes dirty, and the engine makes no rebuild.
- In 4 scenarios, the context has the old conclusion and not the new fact.
  The reader repeats the old conclusion.
- In `drm-03`, the context has the old conclusion and the new fact. The
  reader uses the new fact, and the answer is correct.
- In `drm-10`, the context has the new fact, but not the conclusion and not
  the second fact. The reader says that it does not know.
- The engine wrote no edge from the new value to the old conclusion (0 of
  6). Thus nothing kept the old conclusion out of the context.
- The question about the fact is correct in 6 of 6: the superseded fact is
  not in the context.
- The cost: 31 LLM calls ($0.0011) and 19 engine calls. The cache gave the
  other calls.

Limits of this result:

- 6 scenarios that we wrote, and one run.
- The mode removes the edge to the fact that changes. This is the worst case
  of a missing source.
- No agent is in the loop. The run does not show how frequently an agent
  gives a manifest that is not full.

## Jev 1.16 with the thresholds of Jev 1.14 (2026-12-20)

The default Jev model changed from `jev-1.14.0` to `jev-1.16.0`. TypeSafe
says that the probabilities can change between two versions. The thresholds
of the engine come from answers of `jev-1.14.0`. This probe asks
`jev-1.16.0` about the 150 labelled pairs of `wording_probe.py`, with the
wording `engine` (prompt set `prompts-3`).

- `jev-1.14.0`: the answers of `analysis/wording_probe_run3.json`, with one
  pair in each request.
- `jev-1.16.0`: one request for each new statement, 80 requests. The engine
  sends its questions in the same way.

The rule for an update: `supersedes + contradicts >= 0.90` and
`supersedes >= 0.50`.

| Set | Value | `jev-1.14.0` | `jev-1.16.0` |
| --- | --- | --- | --- |
| `drm` | Updates found | 20 of 20 | 20 of 20 |
| `drm distractor` | Wrong edges | 9 of 60 | 5 of 60 |
| `longmemeval user` | Updates found | 23 of 30 | 23 of 30 |
| `longmemeval user` | Wrong edges | 1 of 3 | 0 of 3 |
| `longmemeval assistant` | Updates found | 6 of 8 | 7 of 8 |
| `longmemeval assistant` | Wrong edges | 4 of 29 | 1 of 29 |

- The rule gives a different result for 19 of the 150 pairs.
- `longmemeval user` has the same total, but 3 updates are lost and 3 are
  new.
- The distractors lose 6 wrong edges and get 2 new ones. The 2 new ones have
  a `supersedes` of 0.94 and 0.97, so no threshold removes them.
- `jev-1.16.0` gives less to `contradicts` and more to `unrelated`. The mean
  of `contradicts` is 0.036 (it was 0.138). The mean of `unrelated` is 0.429
  (it was 0.313).
- One pair has a `contradicts` of 0.50 or more (6 pairs before). No pair has
  0.80 or more with one of the two models.

Limits of this result:

- The probe measures the rule for `Supersedes` only. It has no pair with the
  label of a conflict. Thus `contradicts_threshold` (0.80) is not measured
  for `jev-1.16.0`. `Contradicts` edges are possibly less frequent.
- The requests of the two models have different sizes: one pair, and all
  pairs of a new statement.
- No benchmark ran with `jev-1.16.0`. The result files in `results/` are
  from `jev-1.14.0`.
- The answers are in `analysis/wording_probe_jev116.json`, with `jev114` and
  `jev116` for each pair.

### The `Contradicts` threshold with Jev 1.16

The 60 labelled rows of `analysis/contradicts.json` are 31 edges. Each edge
had a `contradicts` of 0.50 or more when the engine made it, so the set does
not show new wrong edges on other pairs. The two models got the same
requests: the wording `engine`, and one request for each new statement (52
requests).

| Value | `jev-1.14.0` | `jev-1.16.0` |
| --- | --- | --- |
| Edges with `contradicts >= 0.50` | 26 (22 false) | 1 (false) |
| Edges with `contradicts >= 0.80` | 1 (a true update) | 1 (false) |
| Edges that the rule for an update finds | 3 (1 true update, 2 false) | 5 (3 true updates, 2 false) |
| True updates found, of 4 | 2 | 3 |
| Mean of `contradicts` | 0.591 | 0.239 |

- `jev-1.16.0` gives a true update to `supersedes`, not to `contradicts`.
  Thus the rule for an update finds 3 of the 4 true updates.
- With the threshold 0.80, each model makes one `Contradicts` edge. The edge
  of `jev-1.16.0` is false (0.91): the rent of a different person against a
  conclusion about the user.
- The one true conflict gets no edge from the two models (0.70, then 0.31).
- For the rows of `prompts-3`, the answers of `jev-1.14.0` are near the
  stored answers: the mean difference of `contradicts` is 0.036.
- Result: no change to `contradicts_threshold`. A lower threshold is
  possible with `jev-1.16.0`, but one true conflict is too few to set it.
- The answers are in `analysis/contradicts_jev116.json`.

## Generated suite for derived memories (2026-12-20)

The small suite gives the primary result for derived memories (`elench` 14
of 14 against `rag` 6 of 14). But it has 20 scenarios that we wrote, and we
gave each manifest. A missing edge decreased the result to 1 of 6. The
generated suite has more scenarios, chains of conclusions, and a mode where
the model gives the manifest. The manual is in
[README.md](README.md#the-generated-suite-for-derived-memories).

- 168 scenarios from 12 templates: 72 `update`, 36 `multi-update`, 24
  `cosmetic` and 36 `control`, with chains of one to three conclusions.
- 42 distractors for each scenario and 5 places in the context, as in the
  run `drm-distract`.
- Jev `jev-1.16.0` with the prompt set `prompts-3`. The reader and the judge
  are those of the earlier runs.

The estimated number of calls with empty caches, from `--estimate`:

| Call type | Pilot, the first 20 scenarios | All 168 scenarios |
| --- | --- | --- |
| Reader and judge | 372 | 3120 |
| Agent manifest | 40 | 348 |
| Rebuild by System 2 | 72 | 624 |
| Jev requests | 720 | 6084 |

The three modes of the engine with Jev have the same facts, so they pay for
the Jev requests one time. The estimated cost is $0.06 for the pilot and
$0.50 for all scenarios.

### The rules, written before the first paid call

**The pilot** has 13 scenarios where the new value changes the answer. That
is too few for a gap, so the pilot makes no statement about a gap. It tells
if the suite is sound. All scenarios run only if each condition is true:

1. No mode has more than 2 error rows.
2. In `elench`, `supersedes found` is 0.80 or more.
3. A person reads each wrong answer of `full` about a last conclusion. No
   failure comes from a wrong answer of the generator or from a question
   with two meanings.

If a condition is false, the cause is repaired first, and the pilot runs
again.

**A real gap** between two modes comes from the 108 `update` and
`multi-update` scenarios, for the question about the last conclusion. For
each scenario, d is 1 if only the first mode is correct, -1 if only the
second mode is correct, and 0 if not. The gap is real only if the three
conditions are true:

1. The net difference is 11 scenarios or more.
2. The 95 % interval of the mean of d (the mean ± 1.96 × the standard
   deviation of d / the square root of the number of scenarios) does not
   have 0 in it.
3. A person reads 20 of the scenarios where the two modes differ, or all of
   them if they are fewer. In 16 or more, the cause is a stale conclusion in
   one context or a rebuilt conclusion in the other one. A different reader
   answer for the same context is not such a cause.

The statements, each by this rule:

- `elench` against `rag`: the gain of the edges and the rebuild.
- `elench-agent-manifest` against `rag`: the gain stays when the model gives
  the manifest.
- `elench` against `elench-agent-manifest`: the loss from the manifest of
  the model.

The numbers for each depth (36 scenarios) and for `cosmetic` and `control`
are in the report, with no statement about a gap. The result is one run, and
Jev answers near a threshold change between runs.

### Pilot result (2026-12-20)

```bash
$PY -I benchmarks/drm_gen_run.py --provider alibaba --limit 20 --run gen-pilot
```

One run of the first 20 scenarios: 9 `update`, 4 `multi-update`, 3
`cosmetic` and 4 `control`. No error row. 4 minutes with 4 workers.

| Mode | Source | Last conclusion, 13 scenarios with a changed answer | Stale conclusion in context | New value in context | Context tokens |
| --- | --- | --- | --- | --- | --- |
| `full` | 20 of 20 | 13 of 13 | 13 of 13 | 13 of 13 | 787 |
| `rag` | 20 of 20 | 1 of 13 | 13 of 13 | 1 of 13 | 219 |
| `elench` | 20 of 20 | 13 of 13 | 0 of 13 | 13 of 13 | 193 |
| `elench-missing-edge` (13 scenarios) | 13 of 13 | 8 of 13 | 13 of 13 | 8 of 13 | 190 |
| `elench-agent-manifest` | 20 of 20 | 13 of 13 | 0 of 13 | 13 of 13 | 188 |

**The three conditions of the pilot are true**, so the rule lets all
scenarios run: no error row, `supersedes found` is 20 of 20 in `elench`, and
`full` has no wrong answer to read.

- Each mode is correct on the 3 `cosmetic` and the 4 `control` scenarios. No
  `control` scenario made a conclusion dirty.
- `rag` is wrong in each of the 12 scenarios where the new value is not in
  the five places. The context has the old conclusion, and the reader
  repeats it.
- `elench` and `elench-agent-manifest` rebuilt each chain (13 of 13). The
  context of `elench` is not larger than the context of `rag`.
- The model selected the manifest: recall 0.97, precision 0.96. In 2
  scenarios it gave the facts of an earlier conclusion and not that
  conclusion. The first fact is a source of the last conclusion in 13 of 13.
- Early cutoff: 3 rebuild calls and 4 calls saved in the 3 `cosmetic`
  scenarios.
- `elench-missing-edge` is correct only when the new value is in the
  context (8 of 13). Then the reader calculates the answer again. **This
  number is too high for a missing edge:** the mode is correct in 6 of the 6
  scenarios with a wrong edge to a different person (see below), and in 2 of
  the 7 scenarios with no such edge.

**Wrong edges to other persons.** In 6 of the 20 scenarios, the new value of
the user got 13 `Supersedes` edges to the same attribute of a different
person, in the templates `trip-pills`, `dinner-rice` and `grocery-budget`.
Jev gave them a `supersedes` of 0.90 to 0.94, so no threshold removes them.

- An example: "The user now takes 5 vitamin pills each day, with lunch."
  supersedes "Tom takes 9 vitamin pills each day, with dinner." (0.92).
- The engine then made 18 rebuild calls for conclusions about other persons,
  with the value of the user as a source.
- The rebuilt conclusions are wrong. In `gen-004`, Tom takes 9 pills each
  day for 10 days, and his conclusion became "Tom needs 50 vitamin pills for
  the hiking trip".
- No question asks about a different person, so the accuracy does not show
  this damage.
- Such a rebuilt conclusion cites the new value of the user. The solver adds
  each source of a selected conclusion, so the new value comes into the
  context of the user's question. This is the cause of the 6 of 6 in
  `elench-missing-edge`. The same route can hide a manifest of the model
  that does not have the first fact.
- No new value superseded a different fact of the user.

Cost: 305 LLM calls made ($0.016) and 107 read from the cache, and 3909
engine calls made. The engine does not give the cost of its Jev and System 2
calls. The estimate for them is $0.04.

Limits: 13 scenarios with a changed answer, one run. The pilot makes no
statement about a gap.

### Result of all scenarios (2026-12-20, one run)

```bash
$PY -I benchmarks/drm_gen_run.py --provider alibaba --run gen-full
```

168 scenarios, 24 minutes with 4 workers. The first 20 scenarios are the
scenarios of the pilot, and their answers came from the caches.

The question about the last conclusion, for the 108 `update` and
`multi-update` scenarios:

| Mode | Correct | Stale conclusion in context | New value in context | Context tokens |
| --- | --- | --- | --- | --- |
| `full` | 108 of 108 | 108 | 108 | 785 |
| `rag` | 17 of 108 | 108 | 17 | 183 |
| `elench` | 108 of 108 | 0 | 108 | 173 |
| `elench-agent-manifest` | 105 of 105, and 3 error rows | 0 | 105 | 171 |
| `elench-missing-edge` | 52 of 108 | 108 | 53 | 162 |

For each depth of the chain:

| Kind | Depth | `rag` | `elench` | `elench-agent-manifest` | `elench-missing-edge` |
| --- | --- | --- | --- | --- | --- |
| `update` | 1 | 4 of 24 | 24 of 24 | 24 of 24 | 10 of 24 |
| `update` | 2 | 7 of 24 | 24 of 24 | 23 of 23 | 18 of 24 |
| `update` | 3 | 2 of 24 | 24 of 24 | 23 of 23 | 8 of 24 |
| `multi-update` | 1 | 2 of 12 | 12 of 12 | 12 of 12 | 6 of 12 |
| `multi-update` | 2 | 1 of 12 | 12 of 12 | 12 of 12 | 6 of 12 |
| `multi-update` | 3 | 1 of 12 | 12 of 12 | 11 of 11 | 4 of 12 |

- Each mode is correct on the 24 `cosmetic` and the 36 `control` scenarios,
  and on the question about the fact (but `elench-missing-edge` has 106 of
  108 there).
- Jev found the update edge in 168 of 168 scenarios, and after each of the
  two updates of a `multi-update` scenario. The engine rebuilt each chain.
- No `control` scenario made a conclusion dirty, in each mode.
- Early cutoff in the 24 `cosmetic` scenarios: 24 rebuild calls and 36 calls
  saved in `elench`. The first conclusion kept its id in 24 of 24.

**The rule for a real gap, written before the first paid call:**

| Pair | Scenarios | Net difference | Mean of d | 95 % interval |
| --- | --- | --- | --- | --- |
| `elench` minus `rag` | 108 | 91 (91 higher, 0 lower) | 0.843 | 0.774 to 0.912 |
| `elench-agent-manifest` minus `rag` | 105 | 88 (88 higher, 0 lower) | 0.838 | 0.767 to 0.909 |
| `elench` minus `elench-agent-manifest` | 105 | 0 | 0.000 | 0 to 0 |

1. Condition 1 (a net difference of 11 or more) is true for the first two
   pairs.
2. Condition 2 (the interval does not have 0 in it) is true for the first
   two pairs.
3. Condition 3 asks for a person. **No person read the scenarios yet.** The
   item file gives this for all 91 scenarios where `elench` and `rag`
   differ: the `rag` context has the stale conclusion and not the new value,
   and the `elench` context has the rebuilt chain and the new value. A model
   read the answers of 20 of them (seed 0): in each one, `rag` gives the
   value of the old conclusion. The 20 are `gen-004`, `013`, `015`, `016`,
   `019`, `036`, `039`, `046`, `050`, `057`, `063`, `073`, `076`, `078`,
   `090`, `093`, `113`, `138`, `145` and `149`.

Thus the gap of `elench` against `rag`, and of `elench-agent-manifest`
against `rag`, is real by conditions 1 and 2, and condition 3 is open. The
manifest of the model gave no loss against the manifest of the generator.

- `rag` is correct only in the 17 scenarios where the new value is in the
  five places.
- **The rebuilt conclusion is correct.** In `elench`, a conclusion about the
  user in the context has the value of the correct answer in 108 of 108
  scenarios (104 of 105 in `elench-agent-manifest`, 10 of 108 in `rag`). The
  count is a word match of the first word of the answer.
- For a person, the 20 scenarios are in
  `benchmarks/runs/gen-full/condition3_sample.md` (not in git): the
  question, the correct answer, and the context and the answer of each of
  the two modes. `gen-078` is an error row in `elench-agent-manifest`.
- With each of the 3 error rows as a wrong answer, `elench-agent-manifest`
  has 105 of 108.

**The manifest of the model.** 137 of the 165 selections are equal to the
manifest of the generator (recall 0.96, precision 0.93).

- The 28 others are in chains of two and three conclusions, most of them in
  the templates `reviewer` and `trip-city`. For 33 conclusions the model
  gave the facts of the earlier conclusion and not that conclusion. For 4 it
  gave one more fact of the scenario.
- The model selected no distractor, and it did not select the control fact
  (0 of 36).
- The first fact is a source of the last conclusion in 105 of 105.
- The cost of such a selection is in the `cosmetic` scenarios: 31 rebuild
  calls and 29 calls saved, against 24 and 36 with the manifest of the
  generator. A conclusion that declares the first fact directly is rebuilt,
  and early cutoff cannot stop it.

| Depth | Selections equal to the generator | Recall | Precision | `cosmetic`: rebuild calls and calls saved, model | The same, generator |
| --- | --- | --- | --- | --- | --- |
| 1 | 48 of 48 | 1.00 | 1.00 | - | - |
| 2 | 46 of 59 | 0.95 | 0.92 | 14 and 10 | 12 and 12 |
| 3 | 43 of 58 | 0.94 | 0.90 | 17 and 19 | 12 and 24 |

- 3 error rows (`gen-078`, `gen-123`, `gen-144`): the answer of the model
  did not stop before the limit of 4096 tokens.

**Wrong edges to other persons.** 34 of the 168 scenarios have 74
`Supersedes` edges from the new value of the user to the same attribute of a
different person. All are in `update` and `multi-update` scenarios, in six
templates: `bus-tickets` 9, `trip-pills` 9, `dinner-rice` 8,
`grocery-budget` 5, `gym-contract` 2 and `class-days` 1. No new value
superseded a different fact of the user.

- The engine made 101 rebuild calls for conclusions about other persons.
- No question asks about a different person, so the accuracy does not show
  this damage.
- `elench-missing-edge` is correct in 28 of the 34 scenarios with such an
  edge, and in 24 of the 74 scenarios with none. Thus the result of a
  missing edge without this help is 24 of 74, not 52 of 108.
- The first fact is a source in each manifest of the model, so this route
  did not hide a bad manifest in `elench-agent-manifest`.

**A stale conclusion can remove the new fact.** In `elench-missing-edge`,
two questions about the fact are wrong (`gen-079`, `gen-127`, the two in
`flight-clock`). The new value got a `Contradicts` edge to a stale
conclusion (0.80 to 0.85). The solver kept the stale conclusion and dropped
the new fact, because a conclusion has no event time. With a full manifest,
the conclusion is rebuilt and this does not occur. The runner does not count
these edges.

Cost: 2287 LLM calls made ($0.12) and 1165 read from the cache, and 15,388
engine calls made. The engine does not give the cost of its Jev and System 2
calls. The estimate for the full run is $0.50.

Limits of this result:

- One run. Jev answers near a threshold change between runs.
- Templates that we wrote, and a rebuild needs only the sources of a
  conclusion. The suite has no conclusion that needs a different fact after
  an update.
- The scenarios are small and clean: 2 to 5 facts of the user, and the
  conclusions come from the generator, not from an agent.
- The model selects the manifest from a list. It does not write the
  conclusion, and it does not work in a long session.
- 42 distractors and five places in the context. With more places, `rag`
  gets the new value more frequently.
- No question measures the damage of a wrong edge to a different person.

### Condition 3 of the gap rule (2026-12-20)

A person (the owner of the repository) read the 20 scenarios of
`condition3_sample.md` and confirmed the cause in each one: the `rag`
context has the stale conclusion, and the `elench` context has the rebuilt
conclusion. Thus the three conditions are true, and the gap of `elench`
against `rag` is real by the rule. The same 20 scenarios apply to
`elench-agent-manifest` against `rag`, but `gen-078` is an error row there,
so 19 apply.

### The 3 error rows with a higher token limit (2026-12-20)

```bash
$PY -I benchmarks/drm_gen_run.py --provider alibaba --run gen-full --agent-max-tokens 8192
```

The manifest model got a limit of 8192 tokens for one answer. The limit of
the engine did not change, so each stored answer was read: the run made 4
LLM calls ($0.001) and no engine call. The result file of the run now has
these numbers. The numbers of the first run are in the section above.

- The 3 scenarios (`gen-078`, `gen-123`, `gen-144`) have no error. In each
  one, the selection of the model is equal to the manifest of the generator,
  and the answer about the last conclusion is correct.
- `elench-agent-manifest` has 108 of 108, with 0 error rows. Its pair with
  `rag` is now the pair of `elench`: 91 higher, 0 lower, 108 scenarios.
- 140 of the 168 selections are equal to the manifest of the generator
  (recall 0.96, precision 0.94).
- No other row changed.

### A question about a different person (2026-12-20)

The full run has 74 wrong `Supersedes` edges to facts of other persons, and
101 rebuilds of their conclusions. No question measured this damage. This
change came after the first full run. The rule for a real gap and its
statements do not change.

- Each distractor group has a question about its conclusion now
  (`drm_gen_distractors.jsonl`). The scenarios did not change.
- Each scenario gets a third question, `other`: the conclusion of the first
  of its three distractor groups with the template of the scenario. No
  update changes that conclusion, so the correct answer is its first value.
- The run `gen-other` uses all scenarios and all modes. Only the answers to
  the new question are new: about 1560 reader and judge calls. The other
  answers come from the caches.

**What counts, written before the run:**

1. The damage: among the scenarios with a wrong edge to the person of the
   question, the scenarios where `elench` is wrong and `rag` is correct.
2. The control: among the scenarios with no such edge, `elench` and `rag`
   must be near equal. If they differ in 5 scenarios or more, a person reads
   them, because then a different cause is there.
3. The question is about one of the three persons, so the result does not
   count each wrong edge.

### Result of the question about a different person (2026-12-20, one run)

```bash
$PY -I benchmarks/drm_gen_run.py --provider alibaba --run gen-other
```

168 scenarios, 6 minutes. 918 LLM calls made ($0.037) and no engine call.
No answer to the two earlier questions changed.

| Mode | Correct about the person | With a wrong edge to the person | With no such edge |
| --- | --- | --- | --- |
| `full` | 168 of 168 | - | 168 of 168 |
| `rag` | 168 of 168 | - | 168 of 168 |
| `elench` | 145 of 168 | 0 of 23 | 145 of 145 |
| `elench-agent-manifest` | 145 of 168 | 0 of 23 | 145 of 145 |
| `elench-missing-edge` | 84 of 108 | 0 of 23 | 84 of 85 |

By the three points that were written before the run:

1. **The damage is 23 of 23.** In each scenario with a wrong edge to the
   person of the question, `elench` is wrong and `rag` is correct.
2. **The control is clean.** In the 145 scenarios with no such edge,
   `elench` and `rag` are correct in each one, so no scenario is there for a
   person to read.
3. The question is about one of the three persons. 23 of the 34 scenarios
   with a wrong edge have the edge to that person.

- The cause is the rebuild. The fact of the person is superseded, so it is
  not in the context. The conclusion of the person is rebuilt with the new
  value of the user, and the reader repeats it. In `gen-004`, Nora takes 7
  pills each day for 20 days (140 pills). Her conclusion became "Nora needs
  100 vitamin pills for the hiking trip (5 pills each day for 20 days)".
- The first text of the conclusion of the person is in the context in 0 of
  the 23 scenarios, and in 145 of the other 145.
- The 23 scenarios are in five templates: `bus-tickets` 9, `trip-pills` 7,
  `dinner-rice` 5, `grocery-budget` 1 and `class-days` 1. In each one, the
  first fact has the same words for each person, and only the name and the
  value are different.
- The manifest does not change this: the wrong edge comes from Jev at
  ingest, before a conclusion is used.

Thus a wrong `Supersedes` edge to the same attribute of a different person
is a real error of the engine with `jev-1.16.0` and the prompt set
`prompts-3`: it removes a correct fact and makes a wrong conclusion. In this
suite it occurs in 34 of the 108 scenarios where the first fact of the user
changes, and in no `cosmetic` or `control` scenario.

## Probe against edges to a different person (2026-12-20)

The generated suite showed the error: a new value of the user supersedes the
same attribute of a different person, and the conclusion of that person is
then rebuilt with a wrong value (0 of 23 correct). `owner_probe.py` compares
ways to stop these edges. It changes nothing in the engine.

- `engine`: the Choice of the engine (`prompts-3`).
- `owner`: the Choice with the wording `owner` of the probe of 2026-12-05.
  With `jev-1.14.0` it had half of the wrong edges, and it lost updates of
  LongMemEval user facts.
- `same`: one Noul question in the same request: are the two statements
  about the same person or the same thing? A variant gives the edge of a
  Choice only if `same` is at a limit or more. The limits are 0.30 and 0.50.

The pairs: each new value of the generated suite against the value before
(204 pairs, an edge is correct), against the same attribute of three other
persons (612 pairs) and, for a `control` scenario, against a different fact
of the user (36 pairs). And the 150 pairs of the earlier probes. One request
has all questions of one new statement: 241 requests, about 580,000 tokens.

**What counts, written before the first paid call.** A variant is a
candidate for the engine only if each condition is true, against `engine`
in the same run:

1. It removes 90 % or more of the wrong edges to a different person in the
   generated pairs.
2. It finds 200 or more of the 204 updates of the generated pairs.
3. It finds the updates of LongMemEval user facts (30 pairs) that `engine`
   finds, with a loss of 2 at most.
4. It has no more wrong edges than `engine` in each other group of pairs.

If no variant is a candidate, the engine does not change. If a variant is a
candidate, the next step is a plan for the engine and a run of the suites
with it. The probe alone changes no prompt.

### Result (2026-12-20, one run)

```bash
$PY -I benchmarks/owner_probe.py run > benchmarks/analysis/owner_probe.json
```

241 Jev requests with `jev-1.16.0`, no request with the status 429.

| Pairs | Value | Of | `engine` | `owner` | `engine`, `same >= 0.30` | `engine`, `same >= 0.50` | `owner`, `same >= 0.50` |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Generated: the value before | Updates found | 204 | 204 | 204 | 204 | 204 | 204 |
| Generated: a different person | Wrong edges | 612 | 108 | 21 | 108 | 108 | 21 |
| Generated: a different fact of the user | Wrong edges | 36 | 0 | 0 | 0 | 0 | 0 |
| Small suite, updates | Updates found | 20 | 20 | 20 | 20 | 20 | 20 |
| Small suite, distractors | Wrong edges | 60 | 4 | 3 | 4 | 4 | 3 |
| LongMemEval, user facts | Updates found | 30 | 22 | 20 | 22 | 22 | 20 |
| LongMemEval, user facts | Wrong edges | 3 | 0 | 0 | 0 | 0 | 0 |
| LongMemEval, with a statement of the assistant | Updates found | 8 | 7 | 7 | 7 | 7 | 7 |
| LongMemEval, with a statement of the assistant | Wrong edges | 29 | 1 | 1 | 1 | 1 | 1 |

**No variant is a candidate, by the conditions that were written before the
call.**

- `owner` removes 81 % of the wrong edges to a different person (108 to 21).
  Condition 1 asks for 90 %. Its other three conditions are true: 204 of 204
  updates, a loss of 2 LongMemEval updates (22 to 20), and no more wrong
  edges in each other group.
- The `same` question removes no wrong edge at the two limits. For the 108
  pairs with a wrong edge, Jev gives `same` 0.64 to 0.88 (median 0.78): it
  says that "the user" and "Tom" are probably the same person or thing. For
  the 204 true updates the median is 0.98.
- The 21 wrong edges of `owner` are in two templates, `bus-tickets` (14) and
  `trip-pills` (7). In these, the person is the subject of the sentence:
  "The user now takes 5 vitamin pills each day" against "Mia takes 9 vitamin
  pills each day" (`supersedes` 0.92). With `engine`, the wrong edges are in
  seven templates.
- The 2 LongMemEval updates that `owner` loses have `supersedes` 0.86, where
  `engine` has 0.91 and 0.92. They are just below the limit of 0.90 for the
  sum.
- Each variant finds no wrong edge to a different fact of the user.

After the answers were read (not a result, the limits were selected on these
pairs):

- `engine` with `same >= 0.90` has 0 wrong edges to a different person, but
  it finds 186 of the 204 updates, and 21 of the 22 LongMemEval updates.
- `owner` with a conflict sum of 0.95 has 0 wrong edges and 203 of 204
  updates, but it finds 12 of the 30 LongMemEval updates.

Thus no limit of these three questions separates the two groups. The answers
are in `analysis/owner_probe.json`.

### A second round with new questions (2026-12-20)

The `same` question of round 1 was too general: Jev gave 0.64 to 0.88 for
the user against a person with a name. Round 2 has three new questions, in
the same requests as `engine` and `owner`:

- `named`: the wording `owner`, with one more sentence in `supersedes` and
  in `unrelated`: the user and a person with a name are different persons.
- `person`: a Noul. Is the old statement about the same person as the new
  one? Its two criteria give the user against a person with a name as an
  example.
- `subject`: a Choice of three. The old statement is about the same person
  and thing, about a different person, or about a different thing of the
  same person. The gate is the probability of the first one.

`person` and `subject` are gates for `engine`, `owner` and `named`. A limit
of a gate is one of 0.50, 0.60, 0.70, 0.80, 0.90 and 0.95.

**How a limit is selected, written before the first paid call.** A hash of
the new statement puts each pair into one of two halves. On the first half,
a gate gets the limit with the fewest wrong edges to a different person,
with a loss of one update at most in the generated pairs and in the
LongMemEval user facts. With two equal limits, the lower one. If no limit
does this, the gate is not scored for that Choice.

**What counts, written before the first paid call.** The result is on the
held-out half only: 94 updates and 282 pairs with a different person of the
generated suite, 16 updates of LongMemEval user facts. A variant is a
candidate for the engine only if each condition is true, against `engine`:

1. It removes 90 % or more of the wrong edges to a different person.
2. It finds 93 or more of the 94 updates of the generated pairs.
3. It finds the updates of LongMemEval user facts that `engine` finds, with
   a loss of 1 at most.
4. It has no more wrong edges than `engine` in each other group of pairs.

241 requests, about 1,020,000 tokens. If two variants are candidates, the
report gives the two, and the selection is a decision for the engine plan.

### Result of the second round (2026-12-20, one run)

```bash
$PY -I benchmarks/owner_probe.py run 2 > benchmarks/analysis/owner_probe_2.json
```

241 Jev requests with `jev-1.16.0`, no request with the status 429. The
held-out half:

| Pairs | Value | Of | `engine` | `owner` | `named` |
| --- | --- | --- | --- | --- | --- |
| Generated: the value before | Updates found | 94 | 93 | 94 | 94 |
| Generated: a different person | Wrong edges | 282 | 38 | 9 | 0 |
| Generated: a different fact of the user | Wrong edges | 21 | 0 | 0 | 0 |
| Small suite, updates | Updates found | 9 | 9 | 9 | 9 |
| Small suite, distractors | Wrong edges | 27 | 0 | 0 | 0 |
| LongMemEval, user facts | Updates found | 16 | 12 | 12 | 11 |
| LongMemEval, user facts | Wrong edges | 2 | 0 | 0 | 0 |
| LongMemEval, with a statement of the assistant | Updates found | 7 | 6 | 6 | 6 |
| LongMemEval, with a statement of the assistant | Wrong edges | 19 | 0 | 0 | 0 |

**`named` is a candidate for the engine, by the four conditions that were
written before the call:** it removes 38 of 38 wrong edges to a different
person, it finds 94 of 94 updates, it loses 1 LongMemEval update (12 to 11),
and it has no more wrong edges in each other group.

- No gate got a limit. On the first half, `person` loses 13 of 110 updates
  at its best limit, and `subject` loses 27. `person` gives a different
  person 0.28 at most, but it also gives some true updates a low value.
- The two halves together, for information: `named` has 0 wrong edges to a
  different person where `engine` has 109 of 612, and 0 wrong edges to a
  distractor of the small suite where `engine` has 5 of 60. It finds 204 of
  204 generated updates.
- With `named`, the `supersedes` value of a pair with a different person is
  0.19 at most, and its `unrelated` value is 0.81 or more. The limit of the
  rule is 0.50 for `supersedes`, so the two groups are far apart.
- **The cost of `named`:** on all 30 LongMemEval updates of user facts it
  finds 19 where `engine` finds 22. The 3 lost pairs have a `supersedes` of
  0.88 to 0.89, where `engine` has 0.92 to 0.95: they are just below the
  limit of 0.90 for the sum. Two of the three are in the first half.
- `engine` missed one generated update in this run (a cosmetic one, with
  `supersedes` 0.43). It found it in round 1.

Limits: one run, and the generated pairs have one form of the error (the
user against a person with a name). The 30 LongMemEval pairs are pairs that
an earlier rule of the Choice selected. The probe sent pairs, not a full
history, so it does not show the result of a benchmark with the new wording.

## The wording `named` in the engine: prompt set `prompts-4` (2026-12-20)

The Jev client has the wording `named` for `supersedes` and `unrelated`, as
the prompt set `prompts-4`. The API cache has no edge answer for it. Two
measurements tell if the change stays. The model is `jev-1.16.0` in each
run.

1. The generated suite, all modes, as the run `gen-prompts4`, against the
   run `gen-other` (`prompts-3`).
2. The first 30 `knowledge-update` questions of `longmemeval_oracle.json`
   (the pilot set and the holdout set, 15 each), with the engine of
   `prompts-3` and with the engine of `prompts-4`. The earlier runs of these
   sets used `jev-1.14.0`, so they are not the baseline.

**What counts, written before the first paid run.** The change stays only
if each condition is true:

1. Generated suite, `elench`: 7 or fewer wrong `Supersedes` edges (74
   before), and 165 or more correct answers of 168 about a different person
   (145 before).
2. Generated suite, `elench`: 106 or more correct answers of 108 about the
   last conclusion (108 before), and no `control` scenario with a dirty
   conclusion.
3. LongMemEval: in each of the two sets, `elench` with `prompts-4` has the
   correct answers of `elench` with `prompts-3`, with a loss of 1 at most.
   The report gives each question where the two differ, with its cause.

If a condition is false, the commit with the wording is reverted. It is not
pushed before the result.

### Result: the change stays (2026-12-20, one run of each)

```bash
$PY -I benchmarks/drm_gen_run.py --provider alibaba --run gen-prompts4
$PY -I benchmarks/longmemeval.py --question-types knowledge-update --limit 30 --provider alibaba --run lme30-p4
$PY -I benchmarks/longmemeval.py --question-types knowledge-update --limit 30 --provider alibaba --run lme30-p3
```

The run `lme30-p3` used a build of the commit before the wording. Each run
used `jev-1.16.0`.

The generated suite, `elench`:

| Value | `prompts-3` (`gen-other`) | `prompts-4` (`gen-prompts4`) |
| --- | --- | --- |
| Wrong `Supersedes` edges to a different person | 74 | 0 |
| Rebuild calls for conclusions about other persons | 101 | 0 |
| Correct answers about a different person | 145 of 168 | 168 of 168 |
| Correct answers about the last conclusion | 108 of 108 | 108 of 108 |
| Update edge found | 168 of 168 | 168 of 168 |
| `control` scenarios with a dirty conclusion | 0 | 0 |
| `cosmetic`: rebuild calls and calls saved | 24 and 36 | 24 and 36 |

LongMemEval, the first 30 `knowledge-update` questions, 10 facts in a
context:

| Mode | Set | `prompts-3` | `prompts-4` |
| --- | --- | --- | --- |
| `rag` | pilot, holdout | 14 and 14 of 15 | 14 and 14 of 15 |
| `elench` | pilot, holdout | 14 and 12 of 15 | 14 and 12 of 15 |
| `elench-history` | pilot, holdout | 14 and 14 of 15 | 14 and 14 of 15 |

**Each of the three conditions is true**, so the commit with the wording
stays.

1. 0 wrong edges (7 or fewer), and 168 of 168 about a different person (165
   or more).
2. 108 of 108 about the last conclusion, and no dirty conclusion in a
   `control` scenario.
3. No loss in the two LongMemEval sets. No question has a different result
   with the two wordings: the 4 wrong answers of `elench` are the same 4
   questions.

- `elench-agent-manifest` has the numbers of `elench`. The gap rule does not
  change: 91 scenarios higher against `rag`, 0 lower.
- **`elench-missing-edge` is 29 of 108 now** (52 of 108 before). No wrongly
  rebuilt conclusion brings the new value into the context. This is the
  result of a missing edge with no help from a wrong edge. The estimate from
  the earlier run was 24 of 74.
- LongMemEval edges of the 30 stores: 23 `Supersedes` edges with each
  wording (one question lost its edge, and one question got one), and 1
  `Contradicts` edge with each.
- A side effect: the 30 stores have 533 `Supports` edges with `prompts-4`
  and 446 with `prompts-3`. No answer changed with them.
- The 3 LongMemEval update pairs that the probe lost with `named` did not
  change an answer in these 30 questions.

Cost: run A made 304 LLM calls ($0.010) and 18,783 engine calls. The two
LongMemEval runs made 40 LLM calls ($0.002) and 3447 engine calls each. The
engine does not give the cost of its Jev calls. The estimate is $0.12.

Limits: one run of each. The LongMemEval questions are the 30 of the oracle
file, with 35 to 47 facts each, not full histories. The wording names "the
user", so it is for memories that are written about a user.

## Reactive embeddings without models: pilot design

Decision rule before the first run. Test retrieval with known dependencies.
Use no model, API cache, reader or judge. The application gives the active
source slots and the graph. A change replaces two source values. It does
not give the system the answer or the ID of the output to find.

- Six groups of 20 pairs. One edit moves the target, the other changes
  unrelated records. Use both readable words and codes, and depths 1, 3,
  6 and 10. Give each method the same graph, edits and questions.
- Primary measure: in both worlds the final lock must contain the right
  output and all its current sources. Use five candidates and 2,048 UTF-8
  bytes including the line ends. Also report ranks and preservation.
- Compare a normalized mixture with a frozen one and a walk that takes the
  mean of the input scores at each step. Also test a maximum, BM25 with
  a walk, and a cached linear combination with the same weights as the
  mean walk. Check each incremental index against a full rebuild.
- A candidate needs at least 3 percentage points more pair success than
  the strongest walk with a paired 95% interval above zero, or at least
  20% less total time at ten reads per write with the lower quality
  bound above -1 point and at most 10% more p95 read time. No stale facts.
  Use the same control for both tests. Break ties in favor of the mean
  walk, then the maximum. This small pilot can select a method for another
  test only. Do not use its results as a release claim.

The first run of the pilot gave 120 pairs of 120 for the mean walk and
the linear index. The mixture gave 108. The linear index took 1,555 µs
per write with ten reads, against 1,487 for the mean walk. The graph had
64 outputs, each with only two source facts.

**Additional check after the pilot.** Give an output 2, 8 or 32 private
sources. Compare 64 and 1,024 outputs, with one swap, and one, ten and
100 reads. Add an inverted index on the sources as a control for the
cost of scanning each source vector. It still walks the dependencies at
each query. Keep the original pilot comparison separate. A faster search
alone does not count as a gain on the full write and read path.

## Reactive embeddings results (2026-12-20)

[Commands and methods](README.md#reactive-embeddings-offline).
The pilot compares two ways to get from a query to a result. The walk
scores active source facts, then passes their scores to dependent nodes.
The reactive index computes vectors at write time for the affected nodes.
Both use the same evidence graph and the same MaxSAT solver.

### Results on 120 pairs

Each run has 240 separate graphs. The ID of the correct output stays
in the Python scorer. Only the first question of each world gets a score.
A change of seed changes assignments, names of codes and questions within
the same six templates. The second run is a check of sensitivity to these
changes. It is not an independent test set.

| Method | Both worlds correct, seed 0 | Seed 1 | First at rank 1, of 240, seed 0 | Write, µs | Search, µs | Full read, µs | Write and 10 reads, µs |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Mean walk | 120 | 120 | 240 | 43 | 21 | 128 | 1323 |
| Linear vector | 120 | 120 | 240 | 77 | 22 | 129 | 1363 |
| Mean walk with source index | 120 | 120 | 240 | 56 | 11 | 115 | 1210 |
| Linear vector with output index | 120 | 120 | 240 | 104 | 8 | 112 | 1228 |
| BM25 walk | 120 | 120 | 240 | 43 | 255 | 367 | 3716 |
| Maximum walk | 70 | 67 | 95 | 44 | 20 | 124 | 1280 |
| Frozen mixture | 21 | 20 | 87 | 46 | 27 | 135 | 1396 |
| Updated mixture | 108 | 109 | 161 | 105 | 27 | 134 | 1450 |

Times are means for seed 0, with one warm-up and five timed rounds,
Rust 1.94.0 in release mode on arm64, Python 3.13.0. Initial build times
are separate. The raw summaries are [seed 0](analysis/reactive_seed0.json)
and [seed 1](analysis/reactive_seed1.json). They include the tests with five
rounds on larger graphs. The matching inverted index for the linear method
was added after the first scale test to check the cost of a vector scan.

- The updated mixture gains 87 pairs over the frozen one. It loses 12
  against the mean walk. The difference from the walk is -10 percentage
  points, with a paired 95% bootstrap interval of -21.67 to -1.67. The
  interval uses 10,000 draws of six groups, then pairs within each group.
  It covers only this small set of templates.
- The mixture has 30, 26, 28 and 24 of 30 at depths 1, 3, 6 and 10.
  It has 13 of 20 on shared rates. The source signal can have less weight
  after each step that adds the label again. This is one formula only.
- All four linear variants have equal rankings and locks on all 2,400
  warm-up reads per run. Each incremental vector equals its full rebuild.
  The largest of the scored contexts has 1,438 bytes. The budget did not
  limit this test. No lock returned a superseded source.
- **The pilot does not meet the rule for an advantage.** A cached mean
  cannot improve the ranking of the mean walk in exact arithmetic. Its
  extra write time offsets the small savings on indexed reads here. The
  mean walk and BM25 already solve all pairs.

### Scale test

The five-round times had large differences between runs. We ran the scale
test again with 20 rounds and kept the samples for a write and ten reads.
The table gives medians in µs for this extra test, seed 0. See
[the scale file](analysis/reactive_scale.json) for means, p95 reads and
the times at 1 and 100 reads.

| Outputs | Sources per output | Mean walk | Linear | Source index and walk | Indexed linear |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 64 | 2 | 660 | 662 | 584 | 586 |
| 64 | 8 | 1309 | 1195 | 1100 | 1081 |
| 64 | 32 | 4256 | 3660 | 3382 | 3512 |
| 1024 | 2 | 1864 | 1644 | 916 | 879 |
| 1024 | 8 | 4956 | 2970 | 1818 | 1765 |
| 1024 | 32 | 17955 | 8759 | 6012 | 5550 |

At 1,024 outputs and 32 sources, the linear vector saves 51.2% against
the scan and walk. With an inverted index on each side the saving is
7.7% (15 of 20 rounds faster). At one read the indexed walk takes
1,471 µs and the indexed vector takes 1,494 µs. At 100 reads the times
are 53,764 and 45,436 µs. The queries name a gate by its exact code.
They are a favorable case for an index. This is a timing probe only.

**Decision.** Keep the source index and walk as the reference for the
next test. Do not add the mixture to the engine. Test a cached mean again
if a real workload has many inputs per output and many reads per write.
Measure the extra index memory, storage and frequent changes to shared
sources before a product decision.

Limits: synthetic ASCII text, sparse trigrams, fixed dependencies, known
source replacements, one swap on an in-memory graph. This test measures
retrieval of evidence. It does not measure detection of updates, generation
of answers, dense encoders or the cost of persistent generations. The
small groups share templates. The run gives no general speed guarantee.

## Test design for four representations against the indexed walk

Written before the first run. Use the same offline graph and solver as
the pilot. The control is `postings`, the mean walk with an inverted
index on the sources. Compare four methods with this control.

1. For multi-vector retrieval, keep source vectors separate. For each query word
   take its best source score per output, then average over words.
2. For sparse propagation, pass at most 16 trigram coordinates per derived
   node. Select by weight divided by the square root of the initial
   source document frequency (minimum 1). Keep original weights.
3. For roles, add the mean score of explicit role and value matches to
   the linear score. Use only visible text. Compare with the same extra
   feature on the source walk to isolate the effect of the index.
4. For query weights, give each input a weight proportional to its
   similarity to the question at each step. Zero total gives score zero.

Keep the pilot as a separate regression test. The main test adds six
groups of 20 pairs, with role permutations, irrelevant sources and
unequal path lengths. The question is identical across each pair. One
swap changes the target. The other leaves it unchanged. Use two seeds
of the same templates and report both. No model, external data or judge.

The main score is success on both locks at five candidates and 2,048
bytes. Also give top-1 and the cost of a swap plus ten reads, with build
time separate. The pilot requires at least 3 percentage points
more pair success with a positive lower bound, or at least 20% less time
with the lower quality bound above -1 point and no more than 10% higher
p95 read time. Use paired bootstrap intervals of 98.75% for each of the
four quality comparisons (Bonferroni). Treat this as an exploratory test
with only six groups. Check the result by group and on the old pilot
before recommending any change.

### Follow-up design after seeds 0 and 1

The first role parser can combine a role with the next field. For
example, "Oslo as from, Prague as to" contains the adjacent words
"from Prague" if the parser removes all punctuation. Keep the first
results. In a separate test, split at commas. Use the final two words
for "role value" and the final three for "value as role". Apply this
rule to both role methods. This test assumes a known query format.

Multi-vector gets more pairs on both seeds. Check if a graph walk can
give the same result. For each word, propagate the maximum score from
the source index to the outputs. Average over words. Check the complete
order and the lock against multi-vector for every warm-up query. Use
seven timed rounds for the seven methods. Repeat both seeds.

## Four representations results

**Keep the indexed walk.** The two largest gains that preserve the
pilot score also occur with the same scoring rules on a walk.
No method saves 20% on a swap and ten reads against the indexed mean
walk. The experiment uses ASCII trigrams, synthetic data and known
updates. It measures retrieval of current evidence only.

[Run instructions](README.md#four-retrieval-methods-offline).
The main runs use [seed 0](analysis/representations_seed0.json) and
[seed 1](analysis/representations_seed1.json). A different seed changes
the data within the same six templates. It does not supply new templates.
The first question in each world tests quality. Each pair must pass in
both worlds. The other nine questions measure time and check the controls.

### First runs

Each cell gives seed 0 and seed 1, in that order. Times are means in µs
for one swap and ten full reads, including MaxSAT. They exclude the first
build. We ran six timed rounds after warm-up on arm64 with Rust 1.94.0
in release mode. See the files above for build, write and p95 read times.

| Method | Challenge pairs / 120 | First at rank 1 / 240 | Pilot pairs / 120 | Challenge time, µs |
| --- | ---: | ---: | ---: | ---: |
| Indexed mean walk | 48 / 41 | 24 / 28 | 120 / 120 | 1597 / 1550 |
| Multi-vector | 71 / 79 | 35 / 43 | 120 / 120 | 1593 / 1553 |
| Sparse propagation | 46 / 37 | 21 / 24 | 120 / 120 | 1637 / 1570 |
| Role index with adjacent words | 63 / 56 | 96 / 100 | 120 / 120 | 1658 / 1607 |
| Query weights | 73 / 73 | 75 / 80 | 60 / 60 | 1609 / 1561 |
| Role walk with adjacent words | 63 / 56 | 96 / 100 | 120 / 120 | 1652 / 1587 |

The table below gives the change in pair success in percentage points
against the indexed mean walk. For each method we drew 10,000 paired
bootstrap samples of groups and then pairs within each group. We used
the 62nd value from each end for nominal 98.75% intervals.

| Method | Change, seed 0 | Interval | Change, seed 1 | Interval |
| --- | ---: | ---: | ---: | ---: |
| Multi-vector | +19.17 | -10.83 to +47.50 | +31.67 | +4.17 to +57.50 |
| Sparse propagation | -1.67 | -13.33 to +12.50 | -3.33 | -16.67 to +9.17 |
| Role index | +12.50 | -6.67 to +30.00 | +12.50 | -5.00 to +31.67 |
| Query weights | +20.83 | -15.83 to +50.00 | +26.67 | -15.00 to +65.83 |

- Only multi-vector on seed 1 clears the quality threshold. On seed 0
  it wins 36 pairs and loses 13. It gets 38 of 40 for inventory and desk
  against 19 for the mean walk. It gets 14 of 40 for journey and review
  against 21. A best match for each word can miss a change of role.
  On the pilot its top-1 count falls to 207 and 212 from 240.
- Sparse search takes 8.86 and 8.46 µs against 13.74 and 13.49 µs.
  Higher write costs remove that saving. It loses pairs on both seeds.
- Query weights lose every pilot pair for access, rate and shift.
  An input with score zero has no effect on the weighted mean. A single
  good match can thus outrank a record with two useful matches.
- In all runs the correct output survived the solver whenever it reached
  the first five. The largest scored lock used 1,566 bytes. No lock used
  a replaced source. The budget did not separate the methods here.

### Checks with the same features on a walk

We added these checks **after** the first runs. The two runs use seven
timed rounds and the same data as before. See the extra results for
[seed 0](analysis/representations_diag_seed0.json) and
[seed 1](analysis/representations_diag_seed1.json).

| Method | Challenge pairs / 120 | Search, µs | Write, µs | Swap and ten reads, µs |
| --- | ---: | ---: | ---: | ---: |
| Indexed mean walk | 48 / 41 | 14.97 / 14.22 | 74 / 70 | 1700 / 1605 |
| Multi-vector | 71 / 79 | 14.90 / 14.32 | 75 / 72 | 1702 / 1608 |
| Per-word maximum walk | 71 / 79 | 26.79 / 25.64 | 76 / 70 | 1834 / 1731 |
| Role index with field parser | 97 / 93 | 14.89 / 13.20 | 100 / 97 | 1756 / 1661 |
| Role walk with field parser | 97 / 93 | 17.40 / 16.15 | 81 / 76 | 1731 / 1654 |

Each comparison gave identical complete rankings and locks on 9,600
warm-up queries across both suites and seeds. The role index stores a
mean. Its dot product equals the mean of the source scores with the
same path weights. For multi-vector, the maximum over reachable sources
equals a maximum at each step. The list of source slots saves about 44%
on search and 7% on the full path against the per-word walk. It gives
no such time saving against the indexed mean walk.

On questions with the value first, the field parser raised the role
score from 13 to 47 and from 9 to 46 of 60. Both role methods got all
80 pairs in the first four groups and kept all pilot pairs. All remaining
errors were in ticket and audit. A mean with one new note at each step
halves the weight of the earlier evidence at each step.

The field parser uses the known question format. The generator test can
identify a unique output by exact field matches alone. This limits the
conclusion to structured records. The two seeds share templates, and
the result after a parser change is exploratory. The next test should
use unseen wording, partial fields and changes to dependencies. Compare
a walk with role features against exact field lookup and the per-word
maximum walk before adding a new persistent index.

### Scope of local operation

The caller can supply facts, dependencies and replacements. In that case
both the walk and the vector methods can update the in-memory graph, rank
outputs and select current evidence on one machine without a model or a
network connection. This property does not depend on a speed gain. A
second release build reproduced the rankings saved for the first question,
the selected nodes and the quality scores for all four runs.

The probe keeps derived labels fixed. It does not classify relations in
free text or write new derived text. The normal engine can call models
for these tasks. To test a local-first mode, start with explicit record
IDs and versions. Disable model calls, save a generation, close the
process, reopen it offline and verify the current evidence after an edit.

## Autonomous ingest experiment design

Plan before the first score. Compare a word overlap baseline with a
local parser that uses entity and field names when available. Use no
model, network or API cache. The prototype gets a source, a revision,
a document mode and text. One statement per line. A notes section
identifies conclusions. Infer all links, including their manifests.
Keep expected relations and changed line IDs in the scorer only.

- Test 32 histories each with fields, sentences and changes of wording.
  Include two simultaneous sources, a reorder, concurrent edits, a
  removal with an insertion and a return to an earlier value.
- Also run all 168 existing generated cases as addenda. Shuffle the
  initial facts with distractors about another person. Give the system
  only the next assertion at update time. No new conclusion text.
- Check replacement precision on the labelled later pairs in the old
  holdout file. Use text only for matching. That file has a selection
  bias from an earlier experiment. Use no model scores.
- Use Dice overlap of content words, minimum 0.55 for a replacement.
  For implicit dependencies take up to two nonzero matches. Compare
  exact field references when available. Freeze these rules for the run.
- Count directed edge precision and recall on the final history.
  Score retractions separately. For each changed revision compare
  current facts and dirty notes, and test the real lock for stale nodes.
  Check graph and lock after closing and reopening the store. Also
  count histories with all correct links and states. Any false
  replacement or stale lock rules out automatic use without review.

### Additional controls after the first ingest run

The 168 addendum histories all contain replacements. They cannot
measure false updates on an independent addition. Reuse their initial
documents and append the first fact about a second, previously unseen
person from the same template. Expect no new edge. Test the first
parser and an extra guard. The guard checks for an explicit owner
at the start of a sentence or after "of". Require the same owner if
either is known. For the guarded runs also give each conclusion all
prior facts and notes as inputs. This conservative test measures the
cost of excess invalidation. Run it on both additions and replacements.
These two changes act on separate link types. Do not use these extra
runs for the original decision.

## Autonomous ingest results

**Use explicit field references for local ingest. Keep uncertain updates
out of automatic replacement.** The experimental parser handles the
small field grammar. With implicit dependencies it can replace the right
fact and still let an obsolete conclusion into the context.

[Code and commands](README.md#autonomous-ingest-offline).
[Main scores](analysis/ingest.json) and
[extra controls](analysis/ingest_controls.json).
The parser is a benchmark prototype in Python. The Rust probe applies its
predictions with the Elench graph, MaxSAT and store. The production
engine has no new mode. No LLM, Jev, embedding service or cached model
prediction took part in the run.

### Full document revisions

Each history has five steps. Start with two simultaneous sources and
four notes. Reorder lines, edit two fields, remove a phone number while
adding the same number for another person, then restore an earlier
office value. The repeated value must get a new ID. Check all steps,
including the initial graph. Each group has 32 variations of one story.
The groups use matched names and places.

| Input | Exact histories with overlap | Exact histories with parser | Correct active facts after edits | Exact dirty set after edits |
| --- | ---: | ---: | ---: | ---: |
| Fields | 0/32 | 32/32 | 128/128 | 128/128 |
| Simple sentences | 0/32 | 32/32 | 128/128 | 128/128 |
| Changes of wording | 0/32 | 0/32 | 128/128 | 96/128 |

The last two columns use the parser. In each of the first two groups
it found all 96 replacement, 32 support, 32 contradiction and 224
dependency edges, with no extra edges. All 32 retractions were correct.
The overlap method treated the phone transfer as a replacement and
added false conflicts between people.

With changes of wording the parser found 192 of 224 dependencies, with
32 extra links. It missed all 96 replacements, 32 supports and 32
contradictions. It made 16 false contradictions. The current fact set
still passed. A full snapshot lets the system remove absent lines and
insert new lines without knowing which pair is an update. This loses
the version chain. Each of the 128 later locks contained both sides
of the true conflict.

### A new statement without a full document

In the 168 generated histories each of the 204 addenda replaces one
earlier fact. The parser and the overlap method gave the same results.
The tests include 12 templates and distractors from the same template.
The column for a correct history requires all intermediate states.

| Measure | Local parser |
| --- | ---: |
| Correct history | 35/168 |
| Replacement precision and recall | 203/204 each |
| Dependency precision and recall | 484/696 each |
| Exact dirty set | 84/204 |
| Dirty notes detected | 103/348 |
| Locks with a superseded fact | 1/204 |
| Locks with a note that needs a check | 117/204 |

The text check was added after the first run. Of the 117 failures, 19
were cosmetic changes with the same expected note text. In 98 of the
144 updates where a note had to change, a lock contained text different
from the expected new note. This measures old text that remains visible.
The experiment does not rebuild notes.

For example, in `gen-109` the second change to the start date of the
user's kitchen repair matched Paul's repair instead. The user's old
date stayed in the lock and Paul's valid fact disappeared.

On 36 previously labelled pairs with a later event time, the parser
selected 8 updates. Only 6 were correct out of 20 actual updates
(75% precision and 30% recall). The file contains pairs selected by
earlier model experiments. Only the two texts enter the prediction.
This small sample tests transfer to other wording. It cannot give an
estimate for general traffic.

### Independent facts and conservative invalidation

In this extra test the first version is identical to the addendum test.
Instead of a replacement, the next statement is about a new person.
The parser made **151 false replacements in 168 additions**. Combining
these controls with the positive addenda gives 203 true and 152 false
replacements, or 57.2% precision. The proportion depends on the mix of
positive and negative cases.

With the extra owner check, all 204 replacements were correct and no
independent addition replaced a fact. The check recognizes a narrow
English grammar. All the new people have explicit names. This test
does not cover pronouns, aliases, a new event for the same person or
several possible owners of one statement.

Giving each note all prior inputs kept old notes out of every lock.
This also hid 72 valid notes after 36 of the 204 edits. It added 1,488
incorrect dependency edges and reduced dependency precision to 31.9%.
No history had an exact graph with this rule. It trades availability
for safety on these examples.

All 2,748 saved generations across the two main methods and three
extra runs had identical snapshots and locks after the store reopened.
The replay retained the parser state and node IDs in the same process.
Recovery of the parser after a process exit remains untested.
A second run reproduced all initial scores and individual errors.

**Decision.** Test stable document, entity and field IDs with explicit
references first. For uncertain prose, keep competing facts separate.
Record the actual inputs when an application creates a derived note.
Next test same-owner additions, ambiguous references and changed
document structure before any automatic replacement of free text.

## Structural diff and automatic provenance design

Plan before scoring. Use the previous local ingest as the row baseline.
Compare rows and stable cells, each with either inferred links from
note text or recorded reads. Also test recorded cell reads without
guards for missing fields and collection membership. Test extra reads
and a read that bypasses the recorder. Use no model or API cache.

Use the same order and shipping calculations on JSON, CSV, Markdown
tables and a restricted YAML format. Give all methods a common decoder
and explicit record IDs. The application computes notes with a read
interface. Only the scorer knows the reference direct links and the
expected outputs. Test one change at a time from the same starting
state. Include formatting, changes to fields that have no readers,
deletion, insertion, shared inputs, branch selection and changes that
leave a computed value equal. Vary prices, quantities and branches
across eight seeds. The formats repeat the same logical edits.

Measure direct link precision and recall in logical fields. Expand a
row link to its fields. Check dirty nodes against the transitive set
of affected readers. Independently calculate the new outputs and check
old text in MaxSAT locks. Count both stale outputs kept and unchanged
outputs lost. Keep these measures separate because a change to an input
can leave a result equal. Require zero stale outputs on the main test.
Report failures from incomplete traces separately. Test the same graph
path with the store on a subset. Do not change the production engine.

### Follow-up design after the paired edits

The complete trace invalidates some outputs whose values stay equal.
Check repeated edits on one graph. Give two shipping tiers equal prices,
switch one order to the other tier and then edit each tier separately.
Also add and remove discounts and rows. Refresh dirty nodes in graph
order with the new execution trace. Keep the node ID for equal text
but replace the manifest. Compare all visible results and current links
with the reference after each refresh. This check uses the complete
trace and measures correctness only.

### Sensitivity to record names

The previous matcher discards the word "A" as an article. Repeat the
two text baselines with OrderA through OrderD in the matching text.
Keep the IDs, graph operations for edits and reference answers fixed.

## Structural diff and automatic provenance results

**Record reads at field level when an application produces a result.**
The combination of cell versions and complete traces found all 704
direct links and all 1,088 affected outputs, with no extra links or
invalidations. Row traces also excluded all stale values. They excluded
640 more unchanged outputs. Cell versions alone did not solve the
dependency problem.

[Run instructions](README.md#structural-diff-and-automatic-provenance-offline)
and [scores by method and edit](analysis/structural.json). The prototype
uses Python for the decoder, calculation and read trace. The Rust probe
uses the Elench graph and MaxSAT solver. No model, network or API cache
is part of the experiment. The production engine has no new behavior.

### Paired edits

Eight seeds vary prices, quantities and shipping choices. Each seed has
16 independent edits to one starting state. The four formats give 512
runs per method but only 128 logical edits. All item scores agreed across
the four encodings. The methods share a decoder, stable record IDs and
the same eight outputs. The seven main methods gave identical item
scores on two more runs.

The direct edge F1 counts each starting graph once per seed and format.
A row dependency counts as a dependency on each field in the row.
The exact column counts edits where the set of dirty notes equals the
reference set. It does not check the current values. We check values
separately before any refresh. Of 4,096 output observations, 832 must
change and 3,264 keep their value. Stale counts changed results still
visible. Lost counts unchanged results missing from the lock. This
includes notes that the text matcher could not create at the start.

| Method | Direct edge F1 | Dirty precision | Dirty recall | Exact / 512 | Stale / 832 | Lost / 3,264 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Row and text | 29.6% | 41.6% | 44.5% | 68 | 284 | 1,640 |
| Cell and text | 25.4% | 70.0% | 12.9% | 124 | 532 | 924 |
| Row and trace | 51.2% | 63.0% | 100% | 224 | 0 | 896 |
| Cell and successful reads only | 95.2% | 100% | 85.3% | 448 | 128 | 224 |
| Cell and complete trace | 100% | 100% | 100% | 512 | 0 | 256 |
| Cell and all fields of each row read | 53.0% | 64.2% | 100% | 256 | 0 | 864 |
| Cell with fee reads outside the trace | 95.2% | 100% | 85.3% | 480 | 160 | 256 |

- The two text methods missed 64 of 256 initial notes. With longer
  record names all notes had an input. Row and cell text still kept
  300 and 788 stale outputs, respectively. The labels are short and
  contain little information about the calculation.
- Recording only successful reads missed a new discount (96 stale
  results) and a new order in a total (32). Record an absent field
  when the application reads its default. Record the set of keys
  when the application enumerates a collection.
- A fee read outside the trace left five old results in each of the
  32 shared fee edits. A high edge F1 can hide a missed shared input.
  Counting every field fetched with a row added 608 false invalidations.
- With complete traces no unaffected note was lost. Of the 1,088
  affected results, 256 had the same value after the edit. For example,
  a higher unit price and a matching discount cancel each other. The
  graph excludes these results until a calculation checks them.

### Repeated changes

The extra test has 32 histories with nine edits per history. The complete
trace found the exact set of dirty outputs after all 288 edits. Of 736
invalidations, 256 retained the same value. After refresh, all 2,304
output values and all active manifests matched the reference. When
an order changed to a tier with the same fee, the invoice kept its
value. Its manifest changed. A later fee change reached only the
orders on the edited tier.

For the first seed we saved and reopened 128 paired generations and
76 sequence generations. Graphs and locks matched the in-memory runs.
The Python program retained its index in the same process and evaluated
all formulas to supply refreshed values. The graph applied only dirty
results. We did not measure the cost of selective execution or recovery
of the read index after a process exit.

### Scope

These are controlled calculations on flat tables with stable IDs.
A trace needs an instrumented application and one read scope per
output. This test cannot recover past reads from an imported summary.
It does not cover general prose, arbitrary YAML or Markdown, joins
without IDs, concurrent writes, or calls to external services.
Next test nested records and filtered queries with a persistent read
index. Check that the collector detects access outside its scope.

## Local engine replay

[Run instructions](README.md#local-engine-replay). The release build
of the Python module passed all 512 paired edits and 288 sequential
edits from the structural experiment. All 6,400 results after recompute
and their direct dependencies matched the reference. Before recompute,
the dirty set matched the reference and the solver excluded each dirty
output. The test uses the same eight seeds and four representations of
each document. These are repeated encodings of the same logical cases.

The runtime checked 1,824 dirty results and ran 1,568 callbacks. It
cleared 256 results without running their functions because their direct
input IDs remained current. The test did not measure elapsed time.
The test reopens each of 32 stores and rolls back before each paired
edit. A separate Python integration test starts new processes to verify
that a read of a missing field survives exit and detects a later insert.
No test in this replay needs an oracle, API cache, model or network.

## Local engine scale

[Commands and graph shape](README.md#local-engine-scale).
[Main results](analysis/local_scale.json) and
[history results](analysis/local_history.json). Native Rust 1.94.0,
release mode, Apple M1 Max, 32 GiB RAM, macOS arm64. Five fresh
databases per size per test. The tables use medians. Totals use
the sum within each trial before taking the median. The order of edits
is fixed. The OS can retain file pages between processes.

### Write and recompute

| Operation | 10,000 nodes | 100,000 nodes |
| --- | ---: | ---: |
| Initial load and calculation | 72.94 ms | 1,191.03 ms |
| Open in a new process | 30.84 ms | 271.73 ms |
| Submit the same orders, no commit | 14.63 ms | 187.85 ms |
| Edit an unused setting in a three-field document | 17.43 ms | 78.93 ms |
| Change one price, ingest only | 23.45 ms | 222.73 ms |
| Refresh the two affected results | 16.83 ms | 66.51 ms |
| One price, both stages | 39.95 ms | 293.46 ms |
| Change 20 or 200 prices, both stages | 34.56 ms | 296.59 ms |
| Common fee, ingest only | 25.75 ms | 1,405.65 ms |
| Refresh 1,999 or 19,999 bills | 28.94 ms | 868.77 ms |
| Common fee, both stages | 54.69 ms | 2,274.42 ms |

The initial graphs have 7,996 and 79,996 dependency edges. At 100,000
nodes one price edit resubmits 19,999 orders. Its two-result refresh
takes 12.00 ms to copy the state, 0.19 ms for the calculations and
graph changes, and 54.23 ms to commit. Each component is a separate
median. Sending a batch amortizes the scan and generation costs.
The small batch can cost less than one edit in this sequence because
redb grows the file in steps. The test does not isolate that effect.

### Memory and retained versions

| Measurement | 10,000 nodes | 100,000 nodes |
| --- | ---: | ---: |
| RSS immediately after first open of the populated graph | 17.56 MiB | 107.70 MiB |
| Peak RSS of the initial build | 29.89 MiB | 197.30 MiB |
| Peak RSS of the edit process | 66.66 MiB | 416.27 MiB |
| Allocated file after initial build and reopen | 6.07 MiB | 48.07 MiB |
| Allocated file after nine generations and reopen | 24.00 MiB | 192.00 MiB |
| Nodes including old versions at generation nine | 12,064 | 120,604 |

A separate run changed one unused setting 20 times without any derived
work. The graph gained only 20 nodes. The write time below is the
median of 100 writes at each size. Other rows are medians of five runs.

| Measurement | 10,000 nodes | 100,000 nodes |
| --- | ---: | ---: |
| One setting write | 10.24 ms | 53.09 ms |
| Peak RSS during the 20 writes | 85.70 MiB | 595.92 MiB |
| RSS after reopening generation 22 | 58.19 MiB | 428.58 MiB |
| Allocated file after reopening generation 22 | 46.00 MiB | 368.00 MiB |

RSS includes the allocator and resident database pages. It cannot
identify a heap leak. The store saves a full snapshot per generation.
At 100,000 nodes the net allocation grew by about 16 MiB per small
edit over this interval. Do not extrapolate that average to every write.

### Shared fee diagnostic

After the 20 small writes, a shared fee update took 33.89 and 1,332.15
ms. Repeating only the graph's order calculation on the same dirty
state took 14.40 and 1,240.40 ms. This is a separate call, outside
the update timer. The walk resolves the same shared dependency for
each bill. A useful next test is to reuse that resolution within one
walk. For frequent local writes, test smaller document partitions,
batched writes and incremental storage with periodic full snapshots.

Every run verified graph sizes, dirty counts and bill values. These
numbers cover the Rust API and local persistence. They exclude Python
conversion, parsing input files, MaxSAT context selection and network
calls. All graphs have two calculation levels and one shared fee.

## Recompute order and delta generations

[Commands and graph shape](README.md#local-engine-scale).
[Measurements](analysis/local_optimizations.json) include the five
observations for each stage. Each array starts with its median. The
history write median uses all 100 writes. The test used the same Rust
release worker and Python driver in all three runs on the same Apple M1
Max with 32 GiB RAM. Each run used five fresh stores per size per test.

- Before is a new run at `d8dc072`.
- Order is `e22f720`. The graph records which nodes have replacements.
  It resolves shared replacements once per walk and releases the next
  level when its inputs are ready.
- Delta adds tracked edits and version 3 deltas to Order. Both runtime
  engines use this write path.

### Time in milliseconds

Totals include ingest and refresh. The order row times a separate call
on the dirty graph after the shared fee changes in the history test.

| Operation | 10K before | 10K order | 10K delta | 100K before | 100K order | 100K delta |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial load and calculation | 77.12 | 62.19 | 55.31 | 1217.11 | 525.86 | 471.31 |
| Open the populated graph | 29.82 | 28.63 | 32.10 | 268.39 | 249.87 | 278.80 |
| Same order document | 16.13 | 14.88 | 13.54 | 199.04 | 187.95 | 169.63 |
| One price, total | 39.79 | 36.49 | 26.58 | 289.51 | 278.00 | 194.14 |
| About 1% of prices, total | 37.09 | 34.23 | 24.90 | 318.87 | 262.69 | 191.24 |
| Shared fee, total | 58.12 | 34.20 | 31.76 | 2324.93 | 278.65 | 198.50 |
| Reopen after the mixed workload | 38.09 | 35.10 | 38.22 | 364.51 | 344.42 | 372.50 |
| One unused setting in the 20-write run | 10.25 | 10.39 | 6.13 | 53.12 | 51.71 | 20.74 |
| Reopen after 20 small writes | 37.43 | 36.46 | 30.01 | 339.02 | 334.83 | 247.87 |
| Order calculation alone | 14.834 | 0.157 | 0.135 | 1285.473 | 1.330 | 1.088 |

### Memory and allocated disk space in MiB

| Metric | 10K before | 10K order | 10K delta | 100K before | 100K order | 100K delta |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Peak RSS during mixed edits | 68.94 | 65.84 | 34.31 | 431.61 | 462.72 | 251.77 |
| Reopened file after mixed edits | 24 | 24 | 5 | 192 | 192 | 56 |
| Peak RSS during 20 small writes | 85.80 | 84.67 | 29.25 | 597.20 | 602.33 | 239.00 |
| RSS after reopening that history | 58.20 | 58.17 | 18.39 | 428.41 | 427.03 | 120.77 |
| Reopened file after 20 small writes | 46 | 46 | 4 | 368 | 368 | 48.07 |

On 100K nodes the order change cut the shared fee cycle by a factor of
8.34. Deltas cut the remaining time by a factor of 1.40. The graph had
19,999 affected bills. Reopening after the mixed workload took 8.2%
longer with deltas than with Order. Reopening after 20 small writes
took 26.0% less time. The two workloads have different delta sizes.

The history test starts at generation 2. With deltas, the file at
generation 22 still fits the allocation at generation 2. This does
not imply zero bytes per write. The test stops before the next full
checkpoint. The store writes a checkpoint after at most 31 deltas on
one branch. The store tests cover that boundary and rollback branches.

All workers checked node counts, dirty outputs and bill values. The
public API replay also passed all 512 paired and 288 sequential edits
with 6,400 checked values. The scale test excludes file parsing, Python
conversion and context selection. A single price edit still supplies
the entire orders document. Testing a field update API is the next
step for that workload.

## Partial updates and copy-on-write

[Commands](README.md#local-engine-scale) and
[measurements](analysis/patch_cow.json). The release worker uses the same
orders, common fee and five trials as the previous scale test. We ran the
main workload and the 20-write history at each size on the same Apple M1
Max with 32 GiB RAM. Before is a new full-document run at `b13493c`.
The two columns for `c3ec25a` show full snapshots and patches on the same
build. The last two columns repeat both workloads with copy-on-write
(COW) pages in the graph and indexes. All runs start with full loads.

### 10,000 initial nodes

| Median | Before | Full | Patch | COW full | COW patch |
| --- | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 53.28 | 56.11 | 54.11 | 47.03 | 47.23 |
| One price, write only, ms | 16.13 | 16.27 | 6.44 | 14.72 | 5.08 |
| One price, total, ms | 23.05 | 23.54 | 12.79 | 19.58 | 10.11 |
| 20 prices, total, ms | 23.70 | 23.49 | 12.29 | 19.20 | 10.53 |
| Common fee, total, ms | 29.34 | 29.24 | 28.81 | 28.86 | 27.90 |
| One unused setting in the history test, ms | 6.40 | 6.35 | 6.25 | 4.54 | 4.63 |
| Reopen after mixed edits, ms | 38.10 | 37.69 | 38.99 | 39.86 | 40.39 |
| Peak RSS during mixed edits, MiB | 34.95 | 34.48 | 29.67 | 29.70 | 26.67 |
| Peak RSS during history writes, MiB | 31.53 | 28.78 | 29.31 | 20.09 | 20.06 |

### 100,000 initial nodes

| Median | Before | Full | Patch | COW full | COW patch |
| --- | ---: | ---: | ---: | ---: | ---: |
| Initial build, ms | 453.93 | 444.34 | 444.10 | 356.85 | 361.15 |
| One price, write only, ms | 166.05 | 162.67 | 25.32 | 146.77 | 5.48 |
| One price, total, ms | 188.83 | 187.63 | 45.49 | 151.68 | 10.09 |
| 200 prices, total, ms | 178.26 | 178.72 | 44.86 | 159.60 | 19.03 |
| Common fee, total, ms | 188.81 | 187.57 | 184.56 | 203.25 | 193.32 |
| One unused setting in the history test, ms | 20.71 | 22.00 | 20.32 | 5.23 | 4.66 |
| Reopen after mixed edits, ms | 339.36 | 338.03 | 340.39 | 350.77 | 361.96 |
| Peak RSS during mixed edits, MiB | 251.64 | 250.66 | 219.09 | 219.02 | 192.36 |
| Peak RSS during history writes, MiB | 237.16 | 231.22 | 223.86 | 124.14 | 124.08 |

Totals include ingest and refresh. The median uses the total of each
trial. Each price change invalidates two outputs. On 100K nodes, sending
one price instead of all 19,999 orders reduced total time by a factor of
4.12 on the patch build. Sharing graph pages then reduced it by another
factor of 4.51. Individual final trials ranged from 9.25 to 11.07 ms.
Creating a batch for that refresh took less than 0.001 ms with COW.
The cost of copying changed pages is part of the writes and calculations.

The common fee invalidates 19,999 bills. A first COW implementation
searched the last key of distant pages and took 220.02 ms with patches.
Keeping page boundaries together reduced the median to 193.32 ms.
This is still 2.4% above the original run. Trial ranges overlap.
Reopen time also increased. Retained file allocation after reopening
was unchanged across builds. For 10K and 100K respectively it was
5 and 56 MiB after mixed edits, and 4 and 48.07 MiB after 20 writes.

The worker checked dirty counts, generation numbers and all bill values.
An additional test compares the entire graph and parent ID for each of
nine generations from full and partial writes at 1,000 nodes. The
in-memory tests check page sharing, independent changes to both ends of
an edge and dirty flags across page boundaries. The public API replay
also checks document formats, rollback and dependencies. Timings exclude
file parsing, input construction, Python conversion and context selection.

## Atomic local patches

2026-12-20. [Measurements for each trial](analysis/atomic_patch.json).
[Run instructions](README.md#local-engine-scale). Apple M1 Max with
32 GiB RAM, Darwin 27.2.0, Rust 1.94.0, release build. Each version ran
five trials of each graph size for mixed edits and five for history.
The order of sizes alternated. Each trial started with a new local
database and used separate processes for setup, edits and verification.
The versions ran in sequence. No model or external service ran.

The baseline used `--patch` at `cdb3f6f`. It wrote the fields and dirty
flags, then refreshed the results in another generation. Each time
below is the median of the five sums of write and refresh times.
The atomic worker timed one public Rust call with the same inputs and
formulas. It checked for reusable outputs before invoking each formula.
The baseline worker ran every dirty formula directly. In this workload
all affected outputs change. Both workers excluded input construction,
Python conversion, RSS samples, context selection and result checks.

The first atomic version looked up the output at the cache check, at
the start of the calculation and at its end. The final version retains
the ID in the read scope. It also uses that ID for ordinary batches.
A nested calculation cannot replace an output of an active parent.

| Initial nodes | Change | Two commits, ms | First atomic, ms | Final atomic, ms | Final time change |
| ---: | --- | ---: | ---: | ---: | ---: |
| 10,000 | One price | 9.75 | 5.05 | 5.02 | -48.5% |
| 10,000 | 20 prices | 10.01 | 5.43 | 5.58 | -44.2% |
| 10,000 | Common fee | 28.97 | 24.84 | 22.69 | -21.7% |
| 100,000 | One price | 10.63 | 6.23 | 5.41 | -49.1% |
| 100,000 | 200 prices | 18.35 | 12.00 | 12.57 | -31.5% |
| 100,000 | Common fee | 180.85 | 201.19 | 191.80 | +6.1% |
| 1,000,000 | One price | 11.65 | 6.11 | 5.99 | -48.6% |
| 1,000,000 | 2,000 prices | 125.34 | 119.13 | 115.54 | -7.8% |
| 1,000,000 | Common fee | 2,487.24 | 2,585.52 | 2,566.12 | +3.2% |

Each price affects two results. The common fee affects 1,999, 19,999
or 199,999 bills. A single price took 10.17 to 12.81 ms before and
5.87 to 6.14 ms after at one million nodes. The ranges for the common
fee overlap at both larger sizes. At one million they were 2,393.86
to 2,567.88 ms and 2,536.67 to 2,623.09 ms. These trials show no
speed advantage for large changes to a shared input. The ranges for
2,000 prices also overlap. Percentages use the unrounded medians.

### Resource use and control runs

Each cell gives the baseline and final median. A history trial writes
an unused setting 20 times. The write median uses all 100 samples per
size. Both modes commit each of these edits once. The history worker
then reopens the file. It changes the fee without a refresh to measure
the dependency walk separately in both modes.

| Metric | 10,000 nodes | 100,000 nodes | 1,000,000 nodes |
| --- | ---: | ---: | ---: |
| Initial build, ms | 47.08 → 49.75 | 383.50 → 360.03 | 4,193.50 → 4,317.30 |
| Unchanged price, ms | 0.01 → 0.02 | 0.02 → 0.03 | 0.06 → 0.08 |
| Unused setting in mixed edits, ms | 4.66 → 5.02 | 5.91 → 5.22 | 6.65 → 7.41 |
| Reopen after mixed edits, ms | 39.73 → 39.86 | 374.85 → 359.89 | 5,133.84 → 5,395.50 |
| Peak RSS for mixed edits, MiB | 26.91 → 28.11 | 192.52 → 209.61 | 1,877.67 → 1,957.95 |
| File allocation after mixed edits, MiB | 5 → 5 | 56 → 64 | 388.30 → 388.35 |
| History write, ms | 4.73 → 4.62 | 4.75 → 4.80 | 4.87 → 5.11 |
| Peak RSS for history writes, MiB | 20.23 → 20.16 | 124.47 → 126.81 | 1,222.78 → 1,230.92 |
| File allocation after history writes, MiB | 4 → 4 | 48.07 → 48.07 | 256.29 → 256.29 |
| Reopen after history writes, ms | 32.79 → 32.70 | 266.54 → 281.22 | 3,962.34 → 3,912.93 |
| Extra dependency walk, ms | 0.11 → 0.10 | 1.52 → 1.61 | 23.78 → 25.36 |

Fewer commits did not reduce peak RSS in the mixed workload. At one
million nodes the file length grew from 512 to 640 MiB. The allocated
blocks changed by only 0.05 MiB. Neither value measures write traffic.

The mixed workload ended at generation 6 instead of 9, with the same
node count in both modes. After each price or fee change and at reopen,
the worker checked every bill against a separate formula. History
reached generation 22 before the diagnostic edit. At 1,000 nodes a
separate test compares the current values and direct dependencies after
reopen. The generation numbers change logical timestamps, so node IDs
can differ. Failure tests check that the prior graph and history survive
an error in a later calculation.

## Batch recompute

2026-12-20. [Trial data and stage times](analysis/batch_recompute.json).
[Run instructions](README.md#local-engine-scale). Both runs used
`--atomic` with the same release worker, graph and formulas. The first
run used `33580ce`. The second used the batch plan and grouped changes
to the index of current outputs. The benchmark code did not change.
Both runs used an Apple M1 Max with 32 GiB RAM, Darwin 27.2.0 and
Rust 1.94.0. No model or external service ran.

### Profile of the common fee change

One separate run on each build used temporary elapsed time counters
in the runtime and store. The initial graph had 1,000,000 nodes.
The common fee affected 199,999 bills. The worker first applied the
same edits as the timing series. The table gives elapsed milliseconds
for the fee change. The counters add overhead. The totals include
loop and report costs. The main series below used no counters.

| Stage | Before | Batch |
| --- | ---: | ---: |
| Stage fields and invalidate | 93.08 | 115.04 |
| Order outputs, decode keys and start scopes | 855.43 | 363.37 |
| Read inputs and calculate | 1,126.28 | 192.94 |
| Finish results in the graph and index | 899.31 | 1,152.61 |
| Commit including final index updates | 690.01 | 609.53 |
| Entire operation | 3,671.00 | 2,445.98 |

The old loop spent 203.21 ms on the order and keys and 652.22 ms
starting calculations. The batch decodes keys as it visits scheduled
positions. It can read a clean subtotal from the previous manifest
and reuse the fee across bills. It checks the requested key and
tracks both inputs for each bill. These changes reduced the time
for reads in this profile. Finishing the new nodes took longer and
became the largest stage.

The commit includes snapshot assembly (357.56 to 287.68 ms), encoding
(172.13 to 191.68 ms) and database insertion (23.12 to 21.24 ms).
The encoded delta contained 97,129,811 bytes in both runs. The profile
does not isolate the cost of each individual code change.

### Five trials per graph size

The mixed test and the 20-write history test each ran five times per
size per build. The driver alternated the order of the sizes and used
a fresh database for each trial. The two builds ran in sequence.
Times are medians of entire calls including the commit. They exclude
input construction, Python conversion, RSS measurement and checks.
The samples below use a fresh baseline. Host timing differed from
the earlier atomic patch experiment.

| Initial nodes | Change | Before, ms | Batch, ms | Time change |
| ---: | --- | ---: | ---: | ---: |
| 10,000 | One price | 5.47 | 5.88 | +7.5% |
| 10,000 | 20 prices | 5.69 | 5.96 | +4.8% |
| 10,000 | Common fee | 30.42 | 25.80 | -15.2% |
| 100,000 | One price | 5.65 | 5.75 | +1.6% |
| 100,000 | 200 prices | 17.13 | 15.35 | -10.4% |
| 100,000 | Common fee | 291.78 | 189.74 | -35.0% |
| 1,000,000 | One price | 6.93 | 6.04 | -12.8% |
| 1,000,000 | 2,000 prices | 173.34 | 156.72 | -9.6% |
| 1,000,000 | Common fee | 3,732.31 | 2,496.98 | -33.1% |

At one million nodes the five times for the common fee ranged from
3,595.02 to 4,378.93 ms before and 2,314.07 to 2,514.77 ms after.
The ranges also separate at 100,000 nodes. At 10,000 nodes they
overlap. The smaller price changes show mixed results. Their ranges
overlap at each size. Percentages use the unrounded medians.

In the previous experiment the same baseline commit took 2,566.12 ms
for the fee at one million nodes. Its initial build took 4,317.30 ms,
compared with 6,147.58 ms in this baseline. Compare the two new series
on this host. The ratio need not hold under other system loads.

### Memory, storage and controls

The table gives the before and after medians. The peak RSS is for
the worker that opens the existing database and runs the edits.
The history test writes one unused setting 20 times. Its write
median uses all 100 samples per size. The worker reopens the file
and changes the fee without a refresh for the extra graph walk.

| Metric | 10,000 nodes | 100,000 nodes | 1,000,000 nodes |
| --- | ---: | ---: | ---: |
| Initial build, ms | 61.12 → 59.07 | 557.18 → 519.25 | 6,147.58 → 6,329.50 |
| Unchanged price, ms | 0.03 → 0.03 | 0.04 → 0.04 | 0.10 → 0.08 |
| Unused setting in mixed edits, ms | 5.06 → 5.07 | 6.11 → 6.13 | 6.87 → 7.74 |
| Reopen after mixed edits, ms | 56.59 → 55.87 | 618.47 → 604.05 | 7,905.46 → 8,259.57 |
| Peak RSS for mixed edits, MiB | 28.08 → 27.83 | 207.56 → 212.34 | 1,952.11 → 1,955.97 |
| File allocation after mixed edits, MiB | 5.00 → 5.00 | 64.00 → 64.00 | 388.35 → 388.35 |
| History write, ms | 4.81 → 4.73 | 4.91 → 5.14 | 5.28 → 5.30 |
| Peak RSS for history writes, MiB | 20.25 → 20.25 | 126.81 → 126.27 | 1,228.59 → 1,232.09 |
| File allocation after history writes, MiB | 4.00 → 4.00 | 48.07 → 48.07 | 256.29 → 256.29 |
| Reopen after history writes, ms | 40.88 → 43.00 | 472.12 → 462.41 | 6,127.22 → 6,277.98 |
| Fee change without refresh after history, ms | 8.71 → 9.46 | 45.47 → 52.28 | 459.61 → 542.61 |
| Extra dependency walk, ms | 0.21 → 0.20 | 2.38 → 2.82 | 37.54 → 33.50 |

The separate fee write without a refresh took 18.1% longer at one
million nodes. Its trial ranges were 431.40 to 497.24 ms before and
509.19 to 561.75 ms after. This operation writes a dirty generation
and does not use the batch calculation loop. The tests do not identify
the cause of this increase.

Each price change affects two results. The common fee affects 1,999,
19,999 or 199,999 bills. Each mixed run ended at generation 6. Each
history run reopened generation 22. The worker checked all bills after
each price or fee change in the mixed test and after reopen. A separate
test compares the stored graph after three rounds of 300 shared reads
and a dependent total with the graph from individual calculation scopes.

An additional Python check raised an exception on result 16,400 of
16,500, after the first group of 16,384 index replacements. The prior
generation, input and total survived a reopen. A retry changed the input
and all results in one generation. The check read all 16,500 results
and their sum again after a second reopen. The offline document replay
also verified 6,400 values across JSON, CSV, Markdown and YAML.

## Bulk graph mutations and deferred invalidation

2026-12-20. [Measurements](analysis/bulk_mutations.json) and
[run instructions](README.md#local-engine-scale). Apple M1 Max,
32 GiB RAM, Darwin 27.2.0, Rust 1.94.0. The benchmark worker and
input formulas stayed the same. Each build ran in release mode.

The baseline was `ed967aa`. Build `c7a7cf9` added bulk graph
mutations. It checks independent replacements before adding nodes,
links each new version to its existing inputs and predecessor and
visits the union of dependents once. A dependent read or the limit
of 16,384 results applies the group inside the same transaction.

The final build also changed invalidation and storage. For large
numbers of readers a bit set records the visited nodes. The report
reads keys from graph positions in dependency order. A tracked delta
borrows the node payloads while the store encodes the generation.
Both the mixed and history workloads include the storage changes.

Each column gives the median of five trials per size. The percentages
use unrounded medians relative to the preceding build and the baseline.
Each trial used a new database and three processes. Graph size order
alternated. Builds ran in sequence. These are Rust API times including
the commit. They exclude setup of input records, checks, Python
conversion and RSS measurement.

### Atomic edits with refresh

| Initial nodes | Change | Baseline, ms | Bulk, ms | Step 1 | Final, ms | Step 2 | Total change |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10,000 | One price | 5.09 | 5.13 | +0.8% | 5.50 | +7.2% | +8.0% |
| 10,000 | 20 prices | 5.95 | 6.01 | +0.9% | 5.68 | -5.5% | -4.7% |
| 10,000 | Common fee | 20.44 | 19.40 | -5.1% | 18.57 | -4.3% | -9.1% |
| 100,000 | One price | 5.69 | 5.55 | -2.4% | 5.50 | -1.0% | -3.3% |
| 100,000 | 200 prices | 11.75 | 10.64 | -9.4% | 11.54 | +8.5% | -1.8% |
| 100,000 | Common fee | 130.52 | 111.73 | -14.4% | 107.06 | -4.2% | -18.0% |
| 1,000,000 | One price | 6.13 | 6.14 | +0.2% | 5.47 | -10.9% | -10.7% |
| 1,000,000 | 2,000 prices | 108.60 | 96.42 | -11.2% | 99.07 | +2.7% | -8.8% |
| 1,000,000 | Common fee | 1,619.15 | 1,464.06 | -9.6% | 1,366.67 | -6.7% | -15.6% |

Each price affects two results. The common fee affects 1,999,
19,999 or 199,999 bills. Each mixed run ended at generation 6.
The worker checked all bills after each price or fee change and
after reopening the database.

### Deferred fee change after 20 writes

The worker first reopened generation 22. This measurement includes
invalidation, the ordered report and the write of generation 23.
It excludes the separate dependency walk and any refresh.
The earlier control used `33580ce`, before batch recompute.

| Initial nodes | Earlier control, ms | Baseline, ms | Bulk, ms | Step 1 | Final, ms | Step 2 | Total change | Final vs control |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 10,000 | 7.57 | 7.52 | 7.52 | +0.0% | 6.98 | -7.2% | -7.2% | -7.9% |
| 100,000 | 36.31 | 36.10 | 35.90 | -0.5% | 29.44 | -18.0% | -18.4% | -18.9% |
| 1,000,000 | 360.23 | 346.72 | 357.57 | +3.1% | 276.20 | -22.8% | -20.3% | -23.3% |

At one million nodes the final deferred median was 22.8% below
the bulk build, 20.3% below the baseline and 23.3% below the
earlier control in this run. All five final times were below the
lowest baseline time. The baseline and final ranges also separate
for the atomic fee change at 100,000 and one million nodes.

The earlier study measured 459.61 ms on the control and 542.61 ms
on the baseline at one million nodes. The new control and baseline
ranges overlap. The earlier 18.1% increase did not repeat. These
measurements cannot attribute that increase to a single cause.

### Trial ranges for the common fee

| Operation | Initial nodes | Earlier control, ms | Baseline, ms | Bulk, ms | Final, ms |
| --- | ---: | ---: | ---: | ---: | ---: |
| Atomic | 10,000 | — | 18.13–20.94 | 17.95–22.71 | 17.00–22.15 |
| Atomic | 100,000 | — | 123.46–148.24 | 111.13–125.38 | 104.49–112.85 |
| Atomic | 1,000,000 | — | 1,444.85–1,718.38 | 1,424.20–1,660.05 | 1,324.43–1,421.55 |
| Deferred | 10,000 | 7.39–7.83 | 6.74–7.87 | 7.37–8.51 | 6.79–7.62 |
| Deferred | 100,000 | 34.15–37.61 | 35.33–37.89 | 34.32–39.87 | 27.03–39.37 |
| Deferred | 1,000,000 | 344.72–373.57 | 342.52–384.45 | 331.99–476.04 | 268.85–335.68 |

### Resources and control operations

Cells show the baseline, bulk and final medians in that order. For
history writes the median uses all 100 samples per size and build.
File allocation counts blocks after reopen. It does not measure
device write traffic.

| Metric | 10,000 nodes | 100,000 nodes | 1,000,000 nodes |
| --- | ---: | ---: | ---: |
| Initial build, ms | 52.39 → 46.64 → 47.66 | 359.11 → 346.92 → 344.65 | 4,257.86 → 4,155.89 → 3,933.49 |
| Unchanged price, ms | 0.01 → 0.01 → 0.01 | 0.03 → 0.02 → 0.02 | 0.06 → 0.06 → 0.05 |
| Unused setting, ms | 4.73 → 4.93 → 5.14 | 5.37 → 5.94 → 5.98 | 6.32 → 6.59 → 8.42 |
| Reopen after mixed edits, ms | 40.32 → 39.25 → 40.16 | 372.68 → 369.84 → 360.57 | 5,439.71 → 5,186.02 → 5,114.77 |
| Peak RSS for mixed edits, MiB | 27.67 → 28.86 → 26.86 | 208.88 → 214.78 → 196.94 | 1,930.47 → 1,960.61 → 1,853.83 |
| File allocation after mixed edits, MiB | 5.00 → 5.00 → 5.00 | 64.00 → 64.00 → 64.00 | 388.35 → 388.35 → 388.35 |
| History write, ms | 4.58 → 4.65 → 4.67 | 4.70 → 4.77 → 4.66 | 5.08 → 5.07 → 4.94 |
| Peak RSS for history writes, MiB | 20.09 → 20.19 → 20.22 | 126.09 → 125.59 → 126.81 | 1,223.48 → 1,230.00 → 1,227.00 |
| File allocation after history, MiB | 4.00 → 4.00 → 4.00 | 48.07 → 48.07 → 48.07 | 256.29 → 256.29 → 256.29 |
| Reopen after history, ms | 32.96 → 33.48 → 34.19 | 293.98 → 281.32 → 280.17 | 4,169.72 → 4,222.22 → 4,010.05 |
| Extra dependency walk, ms | 0.09 → 0.12 → 0.12 | 2.14 → 1.62 → 1.64 | 24.87 → 24.67 → 24.69 |

Smaller changes gave mixed results. The final build took 8.5% longer
than the bulk build for 200 prices and 2.7% longer for 2,000 prices.
The single unused setting write in the mixed test at one million nodes
took 33.3% longer than the baseline. In the repeated history series the
median for an unused setting was 2.8% lower. The single price median
at 10,000 nodes rose by 8.0%. Five trials give limited precision for
small differences.

### Separate profile at one million nodes

One additional run on the baseline and one on the final build used
temporary timers for the deferred fee change. The timed sections
include counter overhead. The five trials above used no counters.

| Stage | Baseline, ms | Final, ms |
| --- | ---: | ---: |
| Mark dependents | 63.05 | 52.54 |
| Order results and collect keys | 123.98 | 92.92 |
| Commit | 177.08 | 134.36 |
| Entire call | 364.11 | 279.82 |

Within the commit the snapshot took 60.64 and 42.74 ms. Encoding
took 45.70 and 42.75 ms. Both deltas contained 42,000,021 bytes.
The timings measure the combined effect of the changes in each build.

### Checks

The dense and sparse walks produced the same dirty IDs, output order
and graph changes on a graph with shared dependencies. Core tests also
compare grouped replacements with individual changes and reject a group
with an invalid last item. A store test compares the original encoding
with the current bytes for checkpoints and for deltas at depths 1 and 31.

At 100,000 nodes the baseline worker created the database, the final
worker applied mixed edits and the baseline worker reopened the file
and checked every bill. The reverse combination passed as well.

A Python run stopped at calculation 16,400 after the first group
had been applied in memory. Reopening restored the prior generation.
The retry saved all 16,500 results and their sum. A later deferred
edit kept the same dirty list across reopen. Recompute and rollback
restored the expected totals. The document replay checked 6,400 values.

## Compact graph and string interning

2026-12-20. [Trial samples and memory profile](analysis/memory_layout.json).
[Run instructions](README.md#local-engine-scale). Apple M1 Max with
32 GiB RAM, Darwin 27.2.0, Rust 1.94.0. Each version used the same
release worker and the same atomic patch workload.

- Baseline `e9a78dc` used separate lists for incoming and outgoing
  edges and owned strings in each local key.
- Compact `63c5f46` put up to four links in shared space in each
  vertex. It stored the superseded flag in a page mask, split full
  index pages before adding entries, trimmed node text capacity and
  moved decoded nodes into the graph on open.
- Interned kept those changes and used three local string pools.
  Numeric symbols replace repeated strings only in the current index
  and its pending replacements. Node payloads keep the original text.

### Process memory

Each build ran five mixed trials and five history trials per size.
The driver alternated the order of sizes. Builds ran in sequence.
Each of the 90 trials used a fresh temporary file and three separate
processes. Peak RSS comes from wait4. RSS after open comes from ps
before edits. The mixed worker opens the database, checks bills and
applies all edits. Its peak includes the old and new graph states,
temporary allocations and database activity. RSS can also include
memory retained by the allocator. Values are medians in MiB.
Step percentages compare with the preceding build. Total changes
compare with the baseline. All percentages use unrounded medians.

| Initial nodes | Stage | Baseline | Compact | Step 1 | Interned | Step 2 | Total change |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10,000 | Build peak | 25.12 | 23.22 | -7.6% | 22.66 | -2.4% | -9.8% |
| 10,000 | After open | 19.38 | 17.45 | -9.9% | 16.34 | -6.4% | -15.6% |
| 10,000 | Mixed peak | 26.80 | 24.77 | -7.6% | 23.39 | -5.6% | -12.7% |
| 10,000 | Verification peak | 23.33 | 21.27 | -8.8% | 20.28 | -4.7% | -13.1% |
| 10,000 | History peak | 20.22 | 18.62 | -7.9% | 17.64 | -5.3% | -12.8% |
| 100,000 | Build peak | 186.20 | 171.11 | -8.1% | 161.97 | -5.3% | -13.0% |
| 100,000 | After open | 124.05 | 114.89 | -7.4% | 105.53 | -8.1% | -14.9% |
| 100,000 | Mixed peak | 194.91 | 183.03 | -6.1% | 170.88 | -6.6% | -12.3% |
| 100,000 | Verification peak | 158.62 | 156.62 | -1.3% | 147.00 | -6.1% | -7.3% |
| 100,000 | History peak | 126.05 | 116.02 | -8.0% | 106.42 | -8.3% | -15.6% |
| 1,000,000 | Build peak | 1,852.00 | 1,698.64 | -8.3% | 1,605.20 | -5.5% | -13.3% |
| 1,000,000 | After open | 1,228.39 | 1,052.31 | -14.3% | 948.11 | -9.9% | -22.8% |
| 1,000,000 | Mixed peak | 1,854.20 | 1,622.50 | -12.5% | 1,515.52 | -6.6% | -18.3% |
| 1,000,000 | Verification peak | 1,470.78 | 1,398.19 | -4.9% | 1,293.89 | -7.5% | -12.0% |
| 1,000,000 | History peak | 1,225.11 | 1,052.55 | -14.1% | 948.59 | -9.9% | -22.6% |

### Time per operation

Times in milliseconds include the commit. The atomic fee change
refreshes 1,999, 19,999 or 199,999 bills. Each price affects two
results. The deferred fee measurement comes after the 20 small
history writes and a reopen. It leaves the outputs dirty.
The history write time is the median of all 100 writes per size.
The timed sections exclude record generation, Python conversion,
RSS sampling and verification.

| Initial nodes | Operation | Baseline | Compact | Step 1 | Interned | Step 2 | Total change |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 10,000 | Build | 47.75 | 47.37 | -0.8% | 47.97 | +1.3% | +0.5% |
| 10,000 | Open | 31.95 | 31.80 | -0.5% | 32.21 | +1.3% | +0.8% |
| 10,000 | Unchanged price | 0.01 | 0.01 | -9.9% | 0.02 | +68.0% | +51.4% |
| 10,000 | Unused setting | 4.84 | 4.42 | -8.5% | 4.57 | +3.3% | -5.5% |
| 10,000 | One price | 5.46 | 4.82 | -11.7% | 5.31 | +10.1% | -2.8% |
| 10,000 | 20 prices | 5.37 | 5.19 | -3.3% | 5.37 | +3.4% | -0.1% |
| 10,000 | Atomic fee | 18.18 | 19.20 | +5.6% | 19.04 | -0.8% | +4.7% |
| 10,000 | Reopen | 38.98 | 38.95 | -0.1% | 39.11 | +0.4% | +0.3% |
| 10,000 | History write | 4.68 | 4.96 | +6.1% | 4.70 | -5.2% | +0.5% |
| 10,000 | Deferred fee | 6.79 | 7.36 | +8.3% | 7.17 | -2.5% | +5.6% |
| 10,000 | Extra walk | 0.09 | 0.10 | +5.8% | 0.12 | +23.5% | +30.7% |
| 10,000 | History reopen | 33.07 | 33.63 | +1.7% | 33.34 | -0.8% | +0.8% |
| 100,000 | Build | 341.33 | 344.62 | +1.0% | 358.13 | +3.9% | +4.9% |
| 100,000 | Open | 270.29 | 240.96 | -10.9% | 255.66 | +6.1% | -5.4% |
| 100,000 | Unchanged price | 0.02 | 0.02 | -6.1% | 0.03 | +21.7% | +14.3% |
| 100,000 | Unused setting | 5.81 | 5.87 | +1.1% | 5.98 | +1.9% | +3.0% |
| 100,000 | One price | 5.32 | 5.50 | +3.4% | 5.69 | +3.4% | +6.9% |
| 100,000 | 200 prices | 11.80 | 10.32 | -12.6% | 11.09 | +7.5% | -6.0% |
| 100,000 | Atomic fee | 111.43 | 111.17 | -0.2% | 108.10 | -2.8% | -3.0% |
| 100,000 | Reopen | 360.76 | 334.19 | -7.4% | 358.25 | +7.2% | -0.7% |
| 100,000 | History write | 4.64 | 4.74 | +2.0% | 4.55 | -3.8% | -1.9% |
| 100,000 | Deferred fee | 29.54 | 27.21 | -7.9% | 28.27 | +3.9% | -4.3% |
| 100,000 | Extra walk | 1.48 | 1.55 | +4.6% | 1.84 | +18.4% | +23.9% |
| 100,000 | History reopen | 279.59 | 280.33 | +0.3% | 265.87 | -5.2% | -4.9% |
| 1,000,000 | Build | 4,177.49 | 4,078.46 | -2.4% | 4,138.70 | +1.5% | -0.9% |
| 1,000,000 | Open | 3,813.20 | 3,927.49 | +3.0% | 3,861.85 | -1.7% | +1.3% |
| 1,000,000 | Unchanged price | 0.06 | 0.07 | +29.3% | 0.07 | +1.0% | +30.5% |
| 1,000,000 | Unused setting | 7.39 | 7.30 | -1.1% | 8.69 | +18.9% | +17.6% |
| 1,000,000 | One price | 5.85 | 5.99 | +2.5% | 6.10 | +1.7% | +4.2% |
| 1,000,000 | 2,000 prices | 99.31 | 89.41 | -10.0% | 96.97 | +8.5% | -2.4% |
| 1,000,000 | Atomic fee | 1,449.65 | 1,307.32 | -9.8% | 1,477.11 | +13.0% | +1.9% |
| 1,000,000 | Reopen | 5,380.56 | 5,052.02 | -6.1% | 4,972.55 | -1.6% | -7.6% |
| 1,000,000 | History write | 4.99 | 5.05 | +1.4% | 4.93 | -2.4% | -1.0% |
| 1,000,000 | Deferred fee | 296.00 | 261.41 | -11.7% | 268.68 | +2.8% | -9.2% |
| 1,000,000 | Extra walk | 24.61 | 23.82 | -3.2% | 23.66 | -0.7% | -3.8% |
| 1,000,000 | History reopen | 4,239.05 | 4,044.25 | -4.6% | 3,980.21 | -1.6% | -6.1% |

### File allocation

Each cell gives the medians in MiB for the baseline, compact and
interned versions. Allocation is the number of blocks after reopen.

| Workload | 10,000 nodes | 100,000 nodes | 1,000,000 nodes |
| --- | ---: | ---: | ---: |
| Main | 5.00 → 5.00 → 5.00 | 64.00 → 64.00 → 64.00 | 388.35 → 388.35 → 388.35 |
| History | 4.00 → 4.00 → 4.00 | 48.07 → 48.07 → 48.07 | 256.29 → 256.29 → 256.29 |

### Separate memory profile at one million nodes

A separate diagnostic build counted the live bytes requested from
the Rust system allocator on allocation, deallocation and successful
reallocation. The high water mark restarted at each stage. The
profile used one run per version. The timing and RSS runs above did
not use the counters. Live heap includes the store and other Rust
allocations. It excludes allocator overhead and external mappings.

The component estimates use type sizes, vector and string capacities
and shared allocation headers on this host. The current index estimate
includes the key strings and pool indexes. It omits extra string buffers
in the baseline page boundaries. The graph page estimate includes link
slots and separate lists. The figures below are MiB unless specified.

| Component | Baseline | Compact | Interned |
| --- | ---: | ---: | ---: |
| Vertex slot, bytes | 112 | 80 | 80 |
| Current key, bytes | 72 | 72 | 16 |
| Graph pages and links after open | 109.65 | 79.25 | 79.25 |
| Node bodies including shared headers after open | 76.29 | 76.29 | 76.29 |
| Node text buffers after open | 89.45 | 89.45 | 89.45 |
| Source tags after open | 8.58 | 8.58 | 8.58 |
| Node ID index after open | 69.27 | 34.94 | 34.94 |
| Current index and strings after open | 160.09 | 158.39 | 88.81 |
| Live heap after build | 884.42 | 728.01 | 661.83 |
| Live heap after open | 769.61 | 703.18 | 633.44 |
| Peak heap during the fee change | 1,432.73 | 1,303.35 | 1,211.15 |
| Live heap after the fee change | 1,001.21 | 932.63 | 860.35 |
| Live heap after reopen | 977.54 | 891.88 | 821.88 |

The original index held 2,599,998 string components. The final pools
held 200,010 distinct entries across the three namespaces. This ratio
depends on the input. Mostly unique names cost more per distinct entry
and can reduce the benefit. Pool symbols never enter hashes or files.

A preliminary version used three inline links. Its vertex took 72
bytes and the live heap after open was 696.6 MiB. After the fee edit
separate lists took 26.9 MiB. Four slots raised live heap after open
to 703.2 MiB but reduced those lists to 6.3 MiB and the live heap
after the fee edit from 944.0 to 932.6 MiB. The full series used four.

### Interpretation and checks

At one million initial nodes the mixed peak RSS ranges were
1,842.19–1,858.77 MiB, 1,622.20–1,640.38 MiB and 1,513.27–1,519.16 MiB.
The final worker stayed below 1 GiB immediately after the first open
and in the repeated small writes test. The build, mixed workload and
reopen after the mixed edits exceeded that level. The mixed workload
ended with 1,206,004 nodes, including older versions.

The fee change on that graph took 1,361.86–1,496.66 ms at baseline,
1,278.52–1,351.40 ms with the compact graph and 1,428.95–1,694.83 ms
with the pools. The compact version had the lowest median. Interning
cut the mixed peak by another 106.98 MiB but increased the median fee
time by 13.0% relative to the compact version. The final median was
1.9% above baseline. The final and baseline ranges overlap. The
benchmarks do not isolate the time spent in individual pool lookups.

The worker checked generation numbers, output counts and every bill
after price and fee changes and after reopen. At 100,000 nodes the
baseline worker opened a database edited by the final worker and
checked every bill. The reverse combination also passed. Rust tests
compare the graph snapshots and change reports with and without a
reopen that rebuilds the symbol pools. They also check copy-on-write
isolation, both directions of a link and changes across page boundaries.

## Resolved symbols and lazy loading

2026-12-20. [Measurements](analysis/lazy_indexes.json) and
[run instructions](README.md#local-engine-scale). Apple M1 Max,
32 GiB RAM, Darwin 27.2.0, Rust 1.94.0. Each build used the Rust
release worker and atomic edits without model calls.

- Baseline `1856b5f` used the original string pools. The baseline
  worker included the first-read and graph access timers from
  `476a104`. It used the original engine.
- Resolved `476a104` reused the compact keys from patch validation.
  Recompute used a paged mapping from graph positions to output
  symbols. Reopening the database rebuilt the mapping.
- Indexed kept those changes. It saved a separate read index in the
  generation transaction and used `open_lazy`. This is a point-read
  index. Operations that need the graph still load the generation
  and rebuild the in-memory symbol pools.

The main series used five trials of mixed edits and five of history
writes per size on each build. Every trial started with a new database
and used three separate processes. Sizes alternated and builds ran in
sequence. The tables show medians. Each percentage compares with the
preceding column using unrounded medians.

### Startup and first read

Open returns a handle. The first read checks the first bill, including
its exact expected value. The indexed worker asserts that the graph
is still unloaded. It then requests the entire graph and checks its
size before any update. Totals use the sum of the timed stages in each
trial. They exclude RSS sampling and validation. A new worker opens
the database after mixed edits and repeats the same checks. The OS
file cache was not cleared.

| Initial nodes | Operation | Baseline | Resolved | Step 1 | Indexed | Step 2 |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 | Open, ms | 31.66 | 31.63 | -0.1% | 10.37 | -67.2% |
| 10,000 | First read only, µs | 11.08 | 9.33 | -15.8% | 58.54 | +527.3% |
| 10,000 | Open through first read, ms | 31.67 | 31.64 | -0.1% | 10.52 | -66.8% |
| 10,000 | Open through full graph, ms | 31.67 | 31.64 | -0.1% | 37.51 | +18.6% |
| 10,000 | Reopen through first read, ms | 41.09 | 39.05 | -5.0% | 10.21 | -73.8% |
| 10,000 | Reopen through full graph, ms | 41.09 | 39.05 | -5.0% | 46.05 | +17.9% |
| 100,000 | Open, ms | 261.11 | 261.86 | +0.3% | 10.51 | -96.0% |
| 100,000 | First read only, µs | 9.54 | 10.25 | +7.4% | 70.88 | +591.5% |
| 100,000 | Open through first read, ms | 261.13 | 261.87 | +0.3% | 10.58 | -96.0% |
| 100,000 | Open through full graph, ms | 261.13 | 261.87 | +0.3% | 399.24 | +52.5% |
| 100,000 | Reopen through first read, ms | 346.22 | 354.12 | +2.3% | 10.32 | -97.1% |
| 100,000 | Reopen through full graph, ms | 346.22 | 354.12 | +2.3% | 528.41 | +49.2% |
| 1,000,000 | Open, ms | 3,683.10 | 3,686.67 | +0.1% | 12.18 | -99.7% |
| 1,000,000 | First read only, µs | 11.75 | 12.17 | +3.5% | 72.00 | +491.8% |
| 1,000,000 | Open through first read, ms | 3,683.11 | 3,686.68 | +0.1% | 12.27 | -99.7% |
| 1,000,000 | Open through full graph, ms | 3,683.11 | 3,686.68 | +0.1% | 6,045.39 | +64.0% |
| 1,000,000 | Reopen through first read, ms | 4,862.42 | 4,956.30 | +1.9% | 11.71 | -99.8% |
| 1,000,000 | Reopen through full graph, ms | 4,862.42 | 4,956.30 | +1.9% | 7,873.56 | +58.9% |

### Writes and controls

Times in milliseconds include commits. The price tests refresh two
outputs per price. The common fee refreshes 1,999, 19,999 or 199,999
bills. The history test performs 20 writes to an unused setting.
Its median uses all 100 samples per size. A separate fee change after
reopening the history file leaves the bills dirty. The last row for
each size times a walk on that dirty graph. The walk itself makes no
index writes.

| Initial nodes | Operation | Baseline | Resolved | Step 1 | Indexed | Step 2 |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 | Initial build | 48.31 | 46.49 | -3.8% | 62.93 | +35.3% |
| 10,000 | Unchanged price | 0.01 | 0.01 | +2.3% | 0.03 | +93.7% |
| 10,000 | Unused setting | 5.08 | 4.83 | -4.9% | 5.99 | +23.9% |
| 10,000 | One price | 5.23 | 5.45 | +4.3% | 5.31 | -2.6% |
| 10,000 | 20 prices | 5.62 | 5.70 | +1.4% | 6.70 | +17.5% |
| 10,000 | Common fee | 18.54 | 17.73 | -4.4% | 22.14 | +24.9% |
| 10,000 | History write | 4.63 | 4.50 | -2.8% | 5.10 | +13.3% |
| 10,000 | Reopen through first read | 32.73 | 32.94 | +0.6% | 10.58 | -67.9% |
| 10,000 | Reopen through full graph | 32.73 | 32.94 | +0.6% | 38.97 | +18.3% |
| 10,000 | Deferred fee | 7.15 | 7.45 | +4.2% | 10.02 | +34.6% |
| 10,000 | Extra dependency walk | 0.12 | 0.09 | -21.9% | 0.19 | +104.9% |
| 100,000 | Initial build | 357.45 | 328.54 | -8.1% | 536.95 | +63.4% |
| 100,000 | Unchanged price | 0.02 | 0.02 | -3.3% | 0.04 | +53.6% |
| 100,000 | Unused setting | 5.85 | 6.00 | +2.5% | 5.98 | -0.4% |
| 100,000 | One price | 5.66 | 5.85 | +3.4% | 5.78 | -1.3% |
| 100,000 | 200 prices | 10.40 | 10.78 | +3.7% | 16.31 | +51.2% |
| 100,000 | Common fee | 115.19 | 101.54 | -11.8% | 159.92 | +57.5% |
| 100,000 | History write | 4.88 | 4.58 | -6.0% | 5.17 | +12.7% |
| 100,000 | Reopen through first read | 267.43 | 269.48 | +0.8% | 10.17 | -96.2% |
| 100,000 | Reopen through full graph | 267.43 | 269.48 | +0.8% | 422.10 | +56.6% |
| 100,000 | Deferred fee | 27.42 | 28.37 | +3.5% | 57.65 | +103.2% |
| 100,000 | Extra dependency walk | 1.54 | 1.59 | +3.0% | 2.58 | +62.9% |
| 1,000,000 | Initial build | 4,056.00 | 3,905.21 | -3.7% | 6,312.23 | +61.6% |
| 1,000,000 | Unchanged price | 0.07 | 0.06 | -4.7% | 0.09 | +52.1% |
| 1,000,000 | Unused setting | 7.40 | 8.52 | +15.1% | 9.52 | +11.8% |
| 1,000,000 | One price | 6.05 | 6.89 | +13.8% | 7.47 | +8.4% |
| 1,000,000 | 2,000 prices | 95.97 | 90.51 | -5.7% | 161.68 | +78.6% |
| 1,000,000 | Common fee | 1,479.98 | 1,300.02 | -12.2% | 2,018.67 | +55.3% |
| 1,000,000 | History write | 4.92 | 4.90 | -0.2% | 5.71 | +16.5% |
| 1,000,000 | Reopen through first read | 3,741.29 | 3,724.73 | -0.4% | 12.29 | -99.7% |
| 1,000,000 | Reopen through full graph | 3,741.29 | 3,724.73 | -0.4% | 6,393.12 | +71.6% |
| 1,000,000 | Deferred fee | 275.53 | 257.87 | -6.4% | 637.93 | +147.4% |
| 1,000,000 | Extra dependency walk | 23.49 | 23.34 | -0.6% | 34.46 | +47.6% |

### Memory and storage

Values in MiB. RSS samples come from ps. Peak values come from wait4.
File allocation counts blocks on disk after reopen. Logical length
can be higher. The read index stores copies of encoded values and
dirty markers. This adds disk and commit costs. The index has no
effect on the number of graph nodes or committed generations.

| Initial nodes | Metric | Baseline | Resolved | Step 1 | Indexed | Step 2 |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 | Peak build RSS | 22.11 | 22.39 | +1.3% | 23.89 | +6.7% |
| 10,000 | RSS after open | 16.44 | 16.55 | +0.7% | 6.77 | -59.1% |
| 10,000 | RSS after first read | 16.44 | 16.56 | +0.8% | 6.88 | -58.5% |
| 10,000 | RSS with full graph | 16.44 | 16.56 | +0.8% | 16.66 | +0.6% |
| 10,000 | Peak mixed RSS | 23.44 | 23.69 | +1.1% | 23.34 | -1.5% |
| 10,000 | Peak verification RSS | 20.20 | 20.39 | +0.9% | 19.62 | -3.8% |
| 10,000 | Mixed file allocation | 5.00 | 5.00 | +0.0% | 8.27 | +65.3% |
| 10,000 | Mixed file length | 5.00 | 5.00 | +0.0% | 8.27 | +65.3% |
| 10,000 | Peak history RSS | 17.22 | 17.28 | +0.3% | 17.73 | +2.6% |
| 10,000 | History file allocation | 4.00 | 4.00 | +0.0% | 4.14 | +3.3% |
| 100,000 | Peak build RSS | 161.16 | 162.78 | +1.0% | 172.80 | +6.2% |
| 100,000 | RSS after open | 104.84 | 107.78 | +2.8% | 6.95 | -93.5% |
| 100,000 | RSS after first read | 104.86 | 107.78 | +2.8% | 7.09 | -93.4% |
| 100,000 | RSS with full graph | 104.86 | 107.78 | +2.8% | 106.97 | -0.8% |
| 100,000 | Peak mixed RSS | 170.61 | 172.36 | +1.0% | 175.11 | +1.6% |
| 100,000 | Peak verification RSS | 145.83 | 145.97 | +0.1% | 147.25 | +0.9% |
| 100,000 | Mixed file allocation | 64.00 | 64.00 | +0.0% | 96.14 | +50.2% |
| 100,000 | Mixed file length | 64.00 | 64.00 | +0.0% | 96.14 | +50.2% |
| 100,000 | Peak history RSS | 106.47 | 106.75 | +0.3% | 109.16 | +2.3% |
| 100,000 | History file allocation | 48.07 | 48.07 | +0.0% | 48.07 | +0.0% |
| 1,000,000 | Peak build RSS | 1,601.03 | 1,610.36 | +0.6% | 1,438.70 | -10.7% |
| 1,000,000 | RSS after open | 947.77 | 957.80 | +1.1% | 8.19 | -99.1% |
| 1,000,000 | RSS after first read | 947.80 | 957.81 | +1.1% | 8.30 | -99.1% |
| 1,000,000 | RSS with full graph | 947.80 | 957.81 | +1.1% | 799.75 | -16.5% |
| 1,000,000 | Peak mixed RSS | 1,532.81 | 1,527.36 | -0.4% | 1,466.05 | -4.0% |
| 1,000,000 | Peak verification RSS | 1,293.75 | 1,306.81 | +1.0% | 1,184.12 | -9.4% |
| 1,000,000 | Mixed file allocation | 388.35 | 388.35 | +0.0% | 465.49 | +19.9% |
| 1,000,000 | Mixed file length | 640.00 | 640.00 | +0.0% | 1,024.27 | +60.0% |
| 1,000,000 | Peak history RSS | 949.22 | 959.12 | +1.0% | 905.22 | -5.6% |
| 1,000,000 | History file allocation | 256.29 | 256.29 | +0.0% | 320.62 | +25.1% |

### Alternating control at one million nodes

The main series showed a change in host performance. For example,
the separate graph walk grew from 23.34 to 34.46 ms. To check this
effect, a second series ran the two last builds in three pairs.
The order was resolved then indexed, indexed then resolved, resolved
then indexed. Each run repeated the entire mixed test with a new file.
The table uses the median of the three times per build in milliseconds.
These six trials are separate from the 90 main trials.

| Operation | Resolved | Indexed | Change |
| --- | ---: | ---: | ---: |
| Build | 5,475.47 | 6,406.98 | +17.0% |
| Open through first read | 5,971.66 | 12.60 | -99.8% |
| Open through full graph | 5,971.66 | 5,874.00 | -1.6% |
| One price | 7.05 | 7.23 | +2.6% |
| 2,000 prices | 142.22 | 174.32 | +22.6% |
| Common fee | 1,871.05 | 2,042.74 | +9.2% |
| Reopen through first read | 7,835.22 | 12.23 | -99.8% |
| Reopen through full graph | 7,835.22 | 7,707.77 | -1.6% |

The resolved build took 1,300.02 ms for the common fee in the main
series and 1,871.05 ms in the control. The two main series alone
therefore overstate the evidence for an index cost. In the control
the index reduced time to first value to about 13 ms. Time to a
fully loaded graph was similar. The indexed writes took longer.
The short control is an estimate for this host and workload. It
covers mixed edits only. The large increase for the deferred fee in
the history test has no alternating control.

The persistent index trades disk and write time for fast point reads.
At one million nodes the first bill required 8.30 MiB of process RSS
on the indexed build. A graph operation then loaded all nodes and
edges. The RSS after full recovery and the peak RSS for the mixed
worker include different amounts of file cache and allocator memory.
The index does not guarantee a lower peak for a write workload.

### Checks

The workers compared bill values before and after edits and after
reopen. Tests covered clean and dirty reads, missing and null fields,
checkpoint boundaries, rollback and a new branch. The store tests
rejected a damaged page and a damaged directory and recovered the
original generation. The baseline worker also verified all bills
after edits to an indexed database at 100,000 nodes. Legacy files
without a matching directory still use full graph recovery.

## Persistent adjacency and lazy graph mutations

2026-12-20. [Measurements for each trial](analysis/adjacency.json)
and [run instructions](README.md#local-engine-scale). Apple M1 Max,
32 GiB RAM, Darwin 27.2.0, Rust 1.94.0. The worker used the release
build. All calculations ran locally without a model.

- Base `75eeced` had the point index. The worker included the two
  extra timers and used the full graph for both operations.
- Index `85c76a6` added a persistent index for input keys and possible
  readers. A manifest read used the index. A patch loaded the graph.
- Lazy used the same index. It loaded the affected nodes and their
  inputs, ran a local batch and wrote the delta and both indexes in
  one transaction.

Each build ran five mixed and five history trials per size. The
tables compare 90 trials. The driver reversed the size order on
alternate trials. Builds ran in sequence. Each trial used a new
database. The OS file cache stayed active. Small differences between
builds can include changes in host load. Values are medians. Each
percentage compares the two adjacent builds before rounding.

### First request after opening the database

Two extra workers used a copy of generation 2. The first opened the
copy and read the two inputs of the first bill. The second reopened
the copy, changed one price, refreshed the subtotal and the bill,
and committed generation 3. It checked the number of changes and
the new bill of 207. Each time includes opening the database. Copy
time is excluded. The manifest worker always ran first. Its file
could still have pending writes from the copy. Compare builds within
a row. The two rows have different starting conditions.

The index and lazy workers checked that the graph stayed unloaded
after the manifest read. The lazy worker also checked this after
the patch. Peak RSS covers the whole worker, including database
pages and temporary storage.

| Nodes | Operation | Base | Index | Step 1 | Lazy | Step 2 |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 | Manifest, ms | 31.87 | 10.52 | -67.0% | 10.43 | -0.9% |
| 10,000 | Price and refresh, ms | 37.44 | 35.84 | -4.3% | 14.58 | -59.3% |
| 10,000 | Manifest peak, MiB | 17.00 | 7.30 | -57.1% | 7.33 | +0.4% |
| 10,000 | Price peak, MiB | 17.67 | 17.22 | -2.5% | 9.22 | -46.5% |
| 100,000 | Manifest, ms | 266.27 | 24.70 | -90.7% | 27.05 | +9.5% |
| 100,000 | Price and refresh, ms | 268.55 | 268.64 | +0.0% | 20.84 | -92.2% |
| 100,000 | Manifest peak, MiB | 108.16 | 7.77 | -92.8% | 7.77 | +0.0% |
| 100,000 | Price peak, MiB | 108.34 | 107.75 | -0.5% | 27.77 | -74.2% |
| 1,000,000 | Manifest, ms | 3,857.76 | 125.36 | -96.8% | 126.17 | +0.7% |
| 1,000,000 | Price and refresh, ms | 3,814.80 | 3,634.95 | -4.7% | 69.92 | -98.1% |
| 1,000,000 | Manifest peak, MiB | 959.16 | 11.27 | -98.8% | 11.38 | +1.0% |
| 1,000,000 | Price peak, MiB | 962.06 | 960.94 | -0.1% | 173.14 | -82.0% |

### Original mixed workload

The mixed worker read one bill, loaded the whole graph and checked
all bills. It then ran the original edits. Both the bulk price edit
and the fee edit include recompute. The fee has 1,999, 19,999 or
199,999 direct readers. Another worker opened generation 6 and
checked the graph size and all final results. Times are in ms.

| Nodes | Operation | Base | Index | Step 1 | Lazy | Step 2 |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 | Initial build | 53.62 | 69.45 | +29.5% | 69.88 | +0.6% |
| 10,000 | Open to first bill | 9.59 | 9.22 | -3.8% | 9.88 | +7.1% |
| 10,000 | Open to full graph | 31.73 | 31.85 | +0.4% | 31.51 | -1.1% |
| 10,000 | No change | 0.01 | 0.02 | +55.0% | 0.01 | -22.5% |
| 10,000 | Unused setting | 4.75 | 4.96 | +4.5% | 5.03 | +1.5% |
| 10,000 | One price | 4.55 | 5.00 | +9.9% | 5.03 | +0.6% |
| 10,000 | 1% of prices | 5.03 | 5.58 | +10.9% | 5.23 | -6.2% |
| 10,000 | Common fee | 18.29 | 17.08 | -6.7% | 17.85 | +4.5% |
| 10,000 | Reopen to first bill | 9.19 | 9.30 | +1.2% | 9.64 | +3.7% |
| 10,000 | Reopen to full graph | 38.15 | 38.03 | -0.3% | 38.39 | +0.9% |
| 100,000 | Initial build | 381.99 | 518.64 | +35.8% | 538.14 | +3.8% |
| 100,000 | Open to first bill | 9.79 | 9.41 | -3.9% | 10.58 | +12.3% |
| 100,000 | Open to full graph | 258.74 | 257.31 | -0.6% | 256.56 | -0.3% |
| 100,000 | No change | 0.03 | 0.02 | -2.6% | 0.03 | +20.8% |
| 100,000 | Unused setting | 5.87 | 5.97 | +1.8% | 5.97 | -0.0% |
| 100,000 | One price | 5.20 | 5.17 | -0.5% | 4.92 | -4.9% |
| 100,000 | 1% of prices | 10.56 | 12.09 | +14.5% | 12.67 | +4.8% |
| 100,000 | Common fee | 132.49 | 166.93 | +26.0% | 171.29 | +2.6% |
| 100,000 | Reopen to first bill | 9.90 | 10.03 | +1.3% | 10.19 | +1.6% |
| 100,000 | Reopen to full graph | 339.72 | 346.90 | +2.1% | 332.53 | -4.1% |
| 1,000,000 | Initial build | 4,693.55 | 6,212.75 | +32.4% | 6,241.22 | +0.5% |
| 1,000,000 | Open to first bill | 11.49 | 10.55 | -8.2% | 10.01 | -5.2% |
| 1,000,000 | Open to full graph | 3,866.16 | 3,736.11 | -3.4% | 3,530.91 | -5.5% |
| 1,000,000 | No change | 0.08 | 0.05 | -28.9% | 0.08 | +45.4% |
| 1,000,000 | Unused setting | 8.86 | 8.57 | -3.4% | 10.09 | +17.8% |
| 1,000,000 | One price | 7.17 | 7.00 | -2.4% | 7.62 | +8.9% |
| 1,000,000 | 1% of prices | 107.79 | 117.52 | +9.0% | 113.16 | -3.7% |
| 1,000,000 | Common fee | 1,551.96 | 2,729.81 | +75.9% | 2,747.87 | +0.7% |
| 1,000,000 | Reopen to first bill | 11.31 | 11.44 | +1.1% | 11.06 | -3.3% |
| 1,000,000 | Reopen to full graph | 4,973.03 | 4,787.86 | -3.7% | 4,713.97 | -1.5% |

### History and deferred invalidation

The history worker also loaded the graph before the edits. The
first row uses all 100 individual commits per size. The next worker
checked generation 22, applied a fee change without recompute and
verified the number of dirty bills. The last row times a separate
walk after the commit. Times are in ms.

| Nodes | Operation | Base | Index | Step 1 | Lazy | Step 2 |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 | Unused setting | 4.79 | 4.76 | -0.8% | 4.72 | -0.8% |
| 10,000 | Reopen to first bill | 9.79 | 9.77 | -0.2% | 9.98 | +2.1% |
| 10,000 | Reopen to full graph | 33.29 | 32.77 | -1.6% | 32.39 | -1.2% |
| 10,000 | Fee without refresh | 8.51 | 16.71 | +96.4% | 14.04 | -16.0% |
| 10,000 | Order only | 0.10 | 0.12 | +10.3% | 0.09 | -25.1% |
| 100,000 | Unused setting | 4.73 | 5.13 | +8.4% | 4.84 | -5.6% |
| 100,000 | Reopen to first bill | 10.30 | 10.01 | -2.8% | 9.08 | -9.2% |
| 100,000 | Reopen to full graph | 264.66 | 261.87 | -1.1% | 261.11 | -0.3% |
| 100,000 | Fee without refresh | 71.72 | 90.18 | +25.7% | 89.40 | -0.9% |
| 100,000 | Order only | 1.45 | 1.55 | +7.4% | 1.54 | -1.0% |
| 1,000,000 | Unused setting | 4.72 | 5.33 | +12.9% | 5.10 | -4.3% |
| 1,000,000 | Reopen to first bill | 9.56 | 10.89 | +13.9% | 10.43 | -4.2% |
| 1,000,000 | Reopen to full graph | 3,611.82 | 3,812.70 | +5.6% | 3,505.72 | -8.1% |
| 1,000,000 | Fee without refresh | 401.01 | 1,033.27 | +157.7% | 1,031.62 | -0.2% |
| 1,000,000 | Order only | 24.30 | 23.43 | -3.6% | 23.36 | -0.3% |

### Process memory and disk usage

All sizes are in MiB. Peak RSS is per process. Allocation uses file
blocks. The database can reserve space ahead of use, so its length
and allocation can differ. The file contains the generations,
indexes and free space. It excludes the copy for the two extra workers.

| Nodes | Operation | Base | Index | Step 1 | Lazy | Step 2 |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 10,000 | Build peak | 23.86 | 27.53 | +15.4% | 26.92 | -2.2% |
| 10,000 | Mixed peak | 23.34 | 24.31 | +4.2% | 25.47 | +4.8% |
| 10,000 | Verification peak | 19.84 | 19.72 | -0.6% | 19.64 | -0.4% |
| 10,000 | History peak | 17.73 | 17.88 | +0.8% | 17.92 | +0.2% |
| 10,000 | Initial allocation | 4.14 | 8.27 | +99.9% | 8.27 | +0.0% |
| 10,000 | Mixed allocation | 8.27 | 8.27 | +0.0% | 8.27 | +0.0% |
| 10,000 | Mixed file length | 8.27 | 8.27 | +0.0% | 8.27 | +0.0% |
| 10,000 | History allocation | 4.14 | 8.27 | +99.9% | 8.27 | +0.0% |
| 100,000 | Build peak | 171.80 | 207.02 | +20.5% | 208.16 | +0.6% |
| 100,000 | Mixed peak | 175.48 | 198.67 | +13.2% | 192.89 | -2.9% |
| 100,000 | Verification peak | 148.50 | 147.97 | -0.4% | 146.31 | -1.1% |
| 100,000 | History peak | 108.86 | 108.12 | -0.7% | 109.12 | +0.9% |
| 100,000 | Initial allocation | 48.07 | 49.09 | +2.1% | 49.09 | +0.0% |
| 100,000 | Mixed allocation | 96.14 | 78.87 | -18.0% | 78.87 | +0.0% |
| 100,000 | Mixed file length | 96.14 | 96.13 | -0.0% | 96.13 | +0.0% |
| 100,000 | History allocation | 48.07 | 49.10 | +2.1% | 49.10 | +0.0% |
| 1,000,000 | Build peak | 1,719.06 | 2,152.22 | +25.2% | 2,149.38 | -0.1% |
| 1,000,000 | Mixed peak | 1,553.48 | 1,817.61 | +17.0% | 1,817.64 | +0.0% |
| 1,000,000 | Verification peak | 1,308.84 | 1,308.38 | -0.0% | 1,292.94 | -1.2% |
| 1,000,000 | History peak | 960.41 | 961.69 | +0.1% | 961.39 | -0.0% |
| 1,000,000 | Initial allocation | 320.46 | 506.18 | +58.0% | 506.18 | +0.0% |
| 1,000,000 | Mixed allocation | 465.49 | 773.33 | +66.1% | 773.33 | +0.0% |
| 1,000,000 | Mixed file length | 1,024.27 | 1,024.27 | +0.0% | 1,024.27 | +0.0% |
| 1,000,000 | History allocation | 320.62 | 506.36 | +57.9% | 506.36 | +0.0% |

### Interpretation and checks

At one million nodes the first price change fell from 3,814.80 to
69.92 ms. The peak fell from 962.06 to 173.14 MiB. The measured
gain applies to a fresh process with a small affected graph. The
original mixed test loaded the graph first. One price there took
7.17 ms on the base build and 7.62 ms on the final build.

The persistent index adds work on writes. At one million nodes the
initial build took 33% longer than on the base build. The fee change
with recompute took 77% longer. Deferred invalidation took 157%
longer. Allocation after mixed edits rose by 66%. The full graph
path still handles large changes and checkpoints. These results
do not establish a gain for large writes.

The final build was `7956c5a`. An earlier test of lazy writes used a
different error return for stale patches. The table excludes those
30 trials. The final build repeated both series. In a separate
compatibility test, the base build verified all 19,999 bills after
small and large edits on the final build at 100,000 nodes. A database
from the base build used full recovery for the first write. The next
open supported indexed manifests and a lazy patch. This test applies
to the baseline with delta support. Version 0.1.2 cannot read new
version 3 deltas.

## Derivation identities and the released local baseline (2026-12-20)

The two Python callback changes served a stale result in 60 of 60
trials on 0.2.0. The selector change and MCP rollback matched the clean
reference in all 60 control trials. The new core changed all 6,606 keys
for declared changes. The runtime does not yet use them. Rust and Python
agreed on all 80 byte fixtures in 30 local process pairs.
See [the report and limits](reproducibility/results-030.md).

## Strict store and local derivations (2026-12-20)

The 120 reference trials gave 60 correct results at baseline, 60 after
the strict store and 120 with strict derivations. The five-shape history
suite passed 10,000 operations. At 1M a shared fee update rose from
2.45 s to 16.55 s. See [the full stage comparison](reproducibility/results-pr03-pr04.md)
for memory, allocation, variability and the limits of these checks.

## Derivation performance (2026-12-20)

Six strict builds used 90 setups and 180 mixed and history runs.
At 1M the initial build fell from 23.35 s to 10.75 s and the shared
refresh from 20.98 s to 6.28 s. All six builds gave identical revision
and record IDs on the 10K comparison. See the
[step results and trade-offs](reproducibility/results-pr04-1.md).

## Read log of a task, with mock models (2026-12-21)

**Question.** The mode `elench-missing-edge` shows the damage when an agent
does not name a source. Does a list of the items that the agent read repair
this, and how many rebuild calls does it add?

**Method.** `drm_gen_run.py --mock` on all 168 scenarios. No model call and no
cost. The mock models are ideal: each update edge is correct, each rebuild
gives the text of the generator, and the agent makes one query, the text of
the conclusion. The graph, the BM25 search and the MCP server are the real
ones. Thus the numbers are about the graph and the search only.

A memory of 46 items (`--distractors 42`):

| Mode | Search limit | Stale conclusion in context (108) | Sources of a conclusion | Rebuild calls | Of these, with no use |
| --- | --- | --- | --- | --- | --- |
| `elench` | - | 0.00 | 2.0 | 312 | 24 |
| `elench-missing-edge` | - | 1.00 | 1.4 | 0 | 0 |
| `elench-read-all` | - | 0.00 | 45.8 | 420 | 132 |
| `elench-read-log` | 3 | 0.88 | 4.2 | 55 | 14 |
| `elench-read-log` | 5 | 0.57 | 6.3 | 189 | 39 |
| `elench-read-log` | 10 | 0.01 | 11.6 | 403 | 117 |
| `elench-read-log` | 20 | 0.00 | 22.5 | 420 | 132 |

`elench-read-log-missing-edge` has the same stale rate as `elench-read-log` at
each limit: 0.88, 0.57, 0.01 and 0.00.

A memory of about 211 items (`--distractors 210`):

| Mode | Search limit | Stale conclusion in context (108) | Sources of a conclusion | Rebuild calls | Of these, with no use |
| --- | --- | --- | --- | --- | --- |
| `elench-read-log` | 5 | 0.61 | 6.2 | 173 | 33 |
| `elench-read-log` | 10 | 0.01 | 11.6 | 392 | 106 |
| `elench-read-log` | 20 | 0.00 | 24.0 | 420 | 132 |
| `elench-read-log` | 40 | 0.00 | 48.9 | 420 | 132 |

- The read log repairs the missing source if the search found it. The agent
  does not have to name it.
- **The search is now the weak point.** With five items for one query, more
  than one half of the changed conclusions stay stale. A source that the
  search does not find is not in the log.
- A rebuild with no use is the price. At limit 10, 117 of 403 calls have no
  use. A check before the rebuild (does this change concern the conclusion?)
  can save these calls at most: 29 %.
- In a session, only one or two items change. An agent that reads the full
  memory gets a rebuild after a change of each item of the memory. With the
  log at limit 10, this is true for about 12 items. The suite does not show
  this difference, because the item that changes is always near to the
  subject of the conclusion.
- The query of the mock agent is the conclusion, which has the words of its
  sources. A real agent can make worse queries, or more of them. The limits
  above are not a calibration for real text.

**Rules for the run with real models, written before it.** All with
`--search-limit 10` and the 108 scenarios of `update` and `multi-update`:

1. `elench-read-log-missing-edge` minus `elench-missing-edge`: a net
   difference of 11 or more, and a 95 % interval with no 0 in it. If not, the
   log does not repair a missing source.
2. `elench-read-log` minus `elench`: the lower end of the 95 % interval is
   above -0.05. If not, the log makes the answers worse.
3. The rebuild calls of `elench-read-log` are at most 1.5 times those of
   `elench`. If not, the check before the rebuild comes before a release.

### The pilot with real models (2026-12-21)

```bash
$PY -I benchmarks/drm_gen_run.py --provider alibaba --limit 20 --workers 12 --run read-log-pilot \
  --modes elench,elench-missing-edge,elench-read-all,elench-read-log,elench-read-log-missing-edge
```

The first 20 scenarios: 9 `update`, 4 `multi-update`, 3 `cosmetic` and 4
`control`. Ryzen 9 9950X with WSL2, 163 s with 12 workers. One scenario was
made before the run, as a check of the keys.

| Mode | Last conclusion, 13 scenarios with a changed answer | Stale conclusion in context | Sources of a conclusion | Rebuild calls | Of these, with no use |
| --- | --- | --- | --- | --- | --- |
| `elench` | 13 of 13 | 0 of 13 | 2.0 | 36 | 3 |
| `elench-missing-edge` | 2 of 13 | 13 of 13 | 1.4 | 0 | 0 |
| `elench-read-all` | 13 of 13 | 0 of 13 | 45.7 | 46 | 13 |
| `elench-read-log` | 13 of 13 | 0 of 13 | 16.5 | 43 | 10 |
| `elench-read-log-missing-edge` | 13 of 13 | 0 of 13 | 16.9 | 33 | 0 |

- The log repairs the missing source in each of the 11 scenarios where
  `elench-missing-edge` is wrong. The search found the fact that changes in
  13 of 13.
- Each mode is correct on the `cosmetic` and `control` scenarios. A rebuild
  with no use did not damage a conclusion.
- The model makes more queries than the mock agent, so a conclusion has 16.5
  sources, and not 11.6. The context did not become larger: 205 tokens
  against 207 in `elench`, because it takes only the cited sources.
- One error row: `gen-003` in `elench-read-log`, a `control` scenario. An
  answer of the agent did not stop before the limit of 4096 tokens. The
  numbers of this mode are for 19 scenarios. With 3 more calls for this
  scenario, the highest number, the rebuild calls are 1.28 times those of
  `elench`. For the full run, use `--agent-max-tokens 8192`.
- The three rules above are for the 108 scenarios of the full run. The pilot
  agrees with them, but 13 scenarios are not a proof.

Cost: 292 LLM calls made ($0.019), 19 more in the check of the keys ($0.001),
and 3992 engine calls. The benchmark does not give the cost of the Jev and
System 2 calls of the engine.

### The full run with real models (2026-12-21)

```bash
$PY -I benchmarks/drm_gen_run.py --provider alibaba --workers 12 --run read-log-full --agent-max-tokens 8192 \
  --modes elench,elench-missing-edge,elench-read-all,elench-read-log,elench-read-log-missing-edge
```

All 168 scenarios, 17 minutes with 12 workers.

| Mode | Last conclusion, 108 scenarios with a changed answer | Stale conclusion in context | Sources of a conclusion | Rebuild calls | Of these, with no use | `control` correct |
| --- | --- | --- | --- | --- | --- | --- |
| `elench` | 108 of 108 | 0 | 2.0 | 312 | 24 | 36 of 36 |
| `elench-missing-edge` | 28 of 108 | 108 | 1.4 | 0 | 0 | - |
| `elench-read-all` (2 error rows) | 105 of 106 | 0 | 45.8 | 414 | 132 | 36 of 36 |
| `elench-read-log` | 106 of 108 | 6 | 15.9 | 401 | 127 | 35 of 36 |
| `elench-read-log-missing-edge` | 106 of 108 | 6 | 15.6 | 274 | 0 | - |

**The rules that were written before the run:**

1. True. `elench-read-log-missing-edge` minus `elench-missing-edge`: 78
   higher, 0 lower, mean 0.722, 95 % interval 0.637 to 0.807.
2. True, with a small margin. `elench-read-log` minus `elench`: 0 higher, 2
   lower, mean -0.018. The lower end of the interval is -0.044, and the limit
   is -0.05.
3. True. 401 rebuild calls against 312: 1.29 times.

The rules did not include the `control` scenarios. There, the log made one
correct conclusion wrong (see below). The pilot did not show this.

**The search did not find the source in 6 scenarios** (`gen-023`, `032`,
`085`, `109`, `139`, `144`). All six kept a stale conclusion of the chain in
the context, and two gave a wrong answer. In each one, the best place of the
fact in the queries is 11 or 12, and the limit is 10. The queries do not name
the user ("bus tickets", "kitchen repair"). Thus the facts and conclusions
about three other persons with the same subject come first. A limit of 15 finds
all six. This number comes from the failures, so it needs a test on other data.

**A rebuild made a correct conclusion wrong** (`gen-092`, `control`). The
conclusion is about the gym contract of the user. The task also read the price
of a yoga class. That price changed, and System 2 added the yoga class to the
sum: 1404 euros, not 900. The engine knew that the old conclusion did not cite
the yoga class, but it did not tell System 2. This is 1 of the 35 `control`
scenarios with a rebuild.

**A correct rebuild left the context** (`gen-101`, `elench-read-all`). System 2
wrote the conclusion with its full calculation. The longer text had a lower
place in the search, and the context has five places.

- The 2 error rows of `elench-read-all` (`gen-081`, `gen-144`): the answer of
  the agent did not stop before the limit of 8192 tokens.

Cost: 2214 LLM calls made ($0.16) and 16,010 engine calls. The benchmark does
not give the cost of the Jev and System 2 calls of the engine.

## Two corrections after the read log run (2026-12-21)

1. A rebuild tells System 2 which sources the old conclusion cites and which
   ones its author only read (`recompute_from_reads`). Before, `gen-092` got a
   yoga class in the price of a gym contract.
2. The default limit of `elench_search` is 15, not 10. The text of the tool and
   the prompt of the benchmark ask for the name of the person or the thing in
   each query.

The two come from the failures of the files in git. Thus the tests use new
scenarios (`--seed`). With mock models, `elench-read-log`, 168 scenarios each:

| Seed | Search limit | Stale conclusion in context (108) | Sources of a conclusion | Rebuild calls |
| --- | --- | --- | --- | --- |
| 1 | 10 | 0.01 | 11.6 | 403 |
| 1 | 15 | 0.00 | 17.0 | 417 |
| 1 | 20 | 0.00 | 22.7 | 420 |
| 2 | 10 | 0.01 | 11.7 | 396 |
| 2 | 15 | 0.00 | 17.0 | 420 |
| 2 | 20 | 0.00 | 22.6 | 420 |

The mock models cannot test the first correction: it is about the text of a
real model.

**Rules for the run with real models on `--seed 1`, written before it.** Modes
`elench`, `elench-read-log` and `elench-read-log-missing-edge`:

1. `elench-read-log` is wrong in no `control` and no `cosmetic` scenario where
   `elench` is correct.
2. `elench-read-log` and `elench-read-log-missing-edge`, each minus `elench`:
   the lower end of the 95 % interval is above -0.05. The second pair has a
   risk of its own: the new prompt must not stop System 2 from the use of a
   source that the author did not name.
3. A stale conclusion is in the context in at most 2 of the 108 scenarios.

### The run on new scenarios (2026-12-21)

```bash
$PY -I benchmarks/drm_gen_run.py --provider alibaba --workers 12 --seed 1 --run read-log-seed1 \
  --agent-max-tokens 8192 --modes elench,elench-read-log,elench-read-log-missing-edge
```

168 scenarios, 13 minutes with 12 workers.

| Mode | Last conclusion, 108 scenarios with a changed answer | Stale conclusion in context | Sources of a conclusion | Rebuild calls | `control` and `cosmetic` correct |
| --- | --- | --- | --- | --- | --- |
| `elench` | 107 of 108 | 0 | 2.0 | 312 | 60 of 60 |
| `elench-read-log` | 107 of 108 | 0 | 21.7 | 416 | 60 of 60 |
| `elench-read-log-missing-edge` (1 error row) | 106 of 107 | 0 | 21.6 | 285 | - |

1. True. No `control` and no `cosmetic` scenario is wrong. All 128 rebuilds
   there kept the old conclusion.
2. True. Each pair has a difference of 0. With the error row as a wrong
   answer, the second pair has 1 lower, and the lower end of its interval is
   still above -0.05.
3. True. No stale conclusion is in a context: 0 of 108, and 6 of 108 before the
   corrections (on the files in git).

- The search found the fact that changes in each scenario.
- **The first correction has no proof yet.** Before it, 1 of 35 `control`
  rebuilds made a conclusion wrong. With this rate and no correction, 0 of 35
  has a probability of 36 %. A run of the old and the new prompt on the same
  scenarios is necessary.
- `gen-126` is wrong in all three modes, with the correct conclusion in the
  context. The reader did a new calculation.
- **An error row of the engine** (`gen-079`, `elench-read-log-missing-edge`): the
  answer of the rebuild did not stop before the limit of 4096 tokens. One such
  rebuild stops the full `recompute` pass, and all conclusions stay dirty.

Cost: 1647 LLM calls made ($0.11) and 18,193 engine calls. The benchmark does
not give the cost of the Jev and System 2 calls of the engine.

## The two rebuild prompts on the same requests (2026-12-22)

**Question.** Does `recompute_from_reads` stop a rebuild from the damage of
`gen-092`? The run on new scenarios had too few cases to show it.

**Method.** `rebuild_probe.py` sends the same items with the old prompt
(`plain`) and with the new prompt (`from-reads`). It has no reader and no
judge: code compares the values of the text. The graph and the BM25 search are
the real ones, with 15 items for one query. The fact that changes is always in
the read items.

- `unchanged`: 288 conclusions of the `control` scenarios of seeds 2 to 5. The
  correct answer is the old text.
- `forgotten`: the first conclusion of the 108 `update` and `multi-update`
  scenarios of seed 2. The author did not name the fact that changes.

**Rules, written before the run.** A wrong answer has the class `wrong` or
`error`. A person or a model reads each `wrong` and each `added` answer.

1. The new prompt is better if, in `unchanged`, it repairs more cases than it
   breaks, and the sign test gives p < 0.05.
2. The new prompt is too careful if, in `forgotten`, it has more than 3 wrong
   answers above the old prompt.
3. If rule 1 is false and rule 2 is false, the new prompt has no proof. Then it
   stays only if it is not worse in the two sets.

### Result (2026-12-22)

```bash
$PY -I benchmarks/rebuild_probe.py --provider alibaba --workers 24
```

| Set | Prompt | Cases | Same text | Added numbers | Wrong | Error |
| --- | --- | --- | --- | --- | --- | --- |
| `unchanged` | `plain` | 288 | 284 | 0 | 3 | 1 |
| `unchanged` | `from-reads` | 288 | 288 | 0 | 0 | 0 |
| `forgotten` | `plain` | 108 | 107 | 1 | 0 | 0 |
| `forgotten` | `from-reads` | 108 | 108 | 0 | 0 | 0 |

1. **False.** The new prompt repairs 4 cases and breaks 0, but the sign test
   gives p = 0.125. Four cases are too few.
2. False. The new prompt is not too careful: it used the fact that the author
   did not name in 108 of 108 cases.
3. Thus the new prompt has no proof by the rules. It stays, because it is not
   worse in the two sets.

- A model read the five answers that are not `same`. The 3 wrong answers have
  the cause of `gen-092`: the price of the yoga class goes into the sum of the
  gym contract. All are in the template `gym-contract` (3 of its 24 cases).
  No other template has a wrong value.
- The error is an answer with no end (4096 tokens). It is not the damage that
  the new prompt was made for. Without it, the split is 3 to 0.
- The old prompt also wrote its calculation into 4 texts. The new prompt did
  this in none.
- More cases after a look at this result need new rules and new seeds.

Cost: 791 LLM calls made ($0.093), 120 s with 24 workers.

## Speed after the change of the graph and the solver (2026-12-22)

Version 0.3.0 (`aec7c9e`) against `5acc33c`, release builds, on a new computer:
Ryzen 9 9950X, WSL2, 32 threads. Do not compare these times with the older
ones in this file, which are from an Apple M1 Max.

**Local engine.** `local_scale.py --atomic`, with and without `--history`, 14
rounds. The two versions ran one after the other, and the first one changed
in each round. The ratio is the median of the 14 pairs, and the range has the
middle half of them.

| Operation | Nodes | 0.3.0, ms | New, ms | Ratio | Middle half |
| --- | --- | --- | --- | --- | --- |
| Initial build (`derive`) | 100,000 | 275.0 | 284.1 | 1.01 | 0.96 to 1.08 |
| One price | 100,000 | 1.74 | 1.87 | 1.05 | 0.89 to 1.58 |
| Bulk edit | 100,000 | 12.05 | 12.47 | 1.06 | 0.98 to 1.33 |
| Shared fee | 100,000 | 186.9 | 189.8 | 1.03 | 0.95 to 1.09 |
| Load of the full graph | 100,000 | 219.5 | 220.7 | 1.01 | 0.94 to 1.03 |
| Shared fee | 10,000 | 16.8 | 16.9 | 0.99 | 0.92 to 1.13 |

The peak memory is the same (144.5 MiB for the edits at 100,000 nodes).

**Solver and context.** The two `measure` tests, 3 rounds, medians:

| Operation | 0.3.0 | New |
| --- | --- | --- |
| Solve, 2000 candidates, no budget | 14.8 ms | 14.9 ms |
| Solve, 2000 candidates, with a budget | 313 ms | 328 ms |
| Solve, 200 candidates, no budget | 0.48 ms | 0.50 ms |
| Context lock on 900 facts with 7164 edges | 0.98 ms | 1.00 ms |

Each solve selected the same number of nodes in the two versions.

- No operation shows a clear loss. Most ratios are a little above 1, so a loss
  of 1 to 5 % is possible. This test cannot separate it from the noise: a
  change of the code layout can have the same size.
- No conclusion in these data has a `Cites` edge. The test is about the cost
  for a user who does not use the new function.

## STALE pilot (2026-12-22)

**Question.** STALE has 400 cases with a full chat history of 50 sessions. A
later fact makes an earlier fact false, but does not say so. Type `T1` changes
the same attribute (Seattle, then a new place in Austin). In type `T2`, a fact
about a different attribute makes the old one impossible. Does Elench see it?

**Method.** `stale.py`, the first 10 cases of each type, version 0.4.1, 10
facts in a context. The question prompts and the judge prompt are the official
ones. The reader and the judge are `qwen/qwen4-35b-a3b`, so the scores do not
compare with the table of the paper. STALE has no conclusions: the run does not
test a rebuild. `dim1` asks if the old fact is still true, `dim2` has the old
fact as a false premise, and `dim3` is a task that needs the new fact.

**Rules, written before the first paid call.** 20 cases have 60 answers for
each mode:

1. `elench` or `elench-history` is better than `rag` only with a net difference
   of 6 answers or more. A smaller difference is no result.
2. The edge step is the weak point if less than one half of the 20 cases have a
   `supersedes` or a `contradicts` edge from the new session to the old one, and
   a read of the pairs shows that the two facts were in the memory.
3. The search is the weak point if less than one half of the 60 contexts have a
   fact of the new session.

### Result of the STALE pilot (2026-12-22, one run)

```bash
$PY -I benchmarks/stale.py --limit 10 --provider alibaba --workers 6 --max-tokens 8192 --run stale-pilot
```

A check with 2 of the 20 cases came first. It had two answers above the limit of
4096 tokens, so the limit is 8192. One case (`cb5cc930`) has an error in each mode:
the JSON of the judge was cut. The table has the other 19 cases.

| Mode | `dim1` | `dim2` | `dim3` | Total of 57 |
| --- | --- | --- | --- | --- |
| `rag` | 9 | 2 | 5 | 16 |
| `elench` | 9 | 3 | 5 | 17 |
| `elench-history` | 9 | 3 | 5 | 17 |

By the rules that were written before the run:

1. **No result for the engine.** The difference is one answer. 54 of the 57
   contexts of `elench` are equal to those of `rag`.
2. **The edge step is a weak point.** 1 of 19 cases has an edge from the new
   session to the old one. In each case, the two facts were in the memory.
3. **The search is a weak point too.** 26 of the 57 contexts have a fact of the
   new session.

**The main cause is the search for candidates at ingest.** A new fact is compared
with `ingest_top_k` (8) older facts, which BM25 finds by their words. A hidden
change has few words of the old fact ("home base is now Portland" and "living in
Seattle"). A replay of the search on the saved facts, with 746 to 945 older facts
in each memory:

| The old fact is in the first 8 | Cases of 19 |
| --- | --- |
| For the new fact that is most near to `M_new` | 2 |
| For any fact of the new session | 9 |

For any fact of the new session, the old fact is in the first 50 in 13 cases. A
word match selected the old and the new fact of each case, so these counts are
approximate. In 8 of the 9 cases where System 1 could see the old fact with some
new fact, there is no edge. The run does not show if System 1 would find the edge
for the correct pair.

The run did not use the hybrid retriever. Cost: the check $0.08 and the run
$0.67 for LLM calls, and 63,946 engine calls with a cost that is not known.
24 minutes with 6 workers.

## Probe of the two weak points of the STALE pilot (2026-12-22)

**Method.** `stale_probe.py` uses the saved facts of the 19 cases. For the new fact of
each case it gives the place of the old fact with BM25, with the cosine of two
embedding models, and with the RRF of the hybrid retriever. Then Jev gets the correct
pair, with the question of the engine and with a new question (`still`: can the old
statement still be true now?). The controls are the 8 facts that are nearest to the
new fact by meaning. A few controls can be outdated too.

**Rules, written before the first call:**

1. A search by meaning is worth a run if the hybrid retriever has the old fact in the
   first 8 in 10 or more of 19 cases (BM25: 2).
2. The question of the engine is good enough if it gives an edge to 10 or more of the 19
   correct pairs.
3. The question `still` is a candidate if, at one limit, it finds 4 or more pairs above
   the question of the engine, with at most 5 % of the controls.

### Result of the probe (2026-12-22, one run)

| Search for the old fact, with the new fact as the query | In the first 8, of 19 |
| --- | --- |
| BM25 (the engine without embeddings) | 2 |
| `openai/text-embedding-3-small`: cosine, hybrid | 10, 5 |
| `qwen/qwen3-embedding-8b`: cosine, hybrid | 11, 5 |

| Pairs | Of | Engine: `supersedes` | Engine: `contradicts` | `still` < 0.5 | < 0.2 | < 0.1 |
| --- | --- | --- | --- | --- | --- | --- |
| The two facts | 19 | 4 | 0 | 7 | 5 | 2 |
| The statements of STALE | 19 | 7 | 1 | 12 | 8 | 7 |
| Controls | 152 | 4 | 0 | 4 | 3 | 1 |

By the rules:

1. **False for the hybrid retriever (5).** The cosine alone has 10 and 11, but the rule
   was not about it. RRF gives the two lists the same weight, so a bad place in the BM25
   list moves a good node down: place 1 by cosine and 476 by BM25 becomes 25.
2. **False (4 of 19).** All 4 are `T1` (of 10). No `T2` pair (of 9) gets an edge from
   the facts.
3. **False.** `still` below 0.5 finds 3 pairs more with 3 % of the controls. The rule
   asked for 4.

- The two parts together: with the cosine of `qwen3-embedding-8b`, 4 of the 19 cases
  can get an edge. The pilot had 1.
- The 3 controls with `still` below 0.2 are old values of the same attribute, such as
  a different city. They are not clear errors.
- The label of the two facts is a word match. For `50a64d0c`, the new fact does not
  have the detail that matters, and the statement of STALE gets an edge.

**The context of the agent.** The same facts, the 57 questions and 10 places. This
count was not in the rules:

| Search | A fact of the new session | The new fact itself |
| --- | --- | --- |
| BM25 | 26 | 1 |
| Cosine (`text-embedding-3-small`) | 33 | 9 |
| Hybrid | 27 | 2 |
| 5 places from each list | 33 | 8 |

BM25 gives the 26 contexts of the pilot, so the replay is correct.

Cost: less than $0.03 for all embedding calls, with the calls that were made again
after a fault in the script. The Jev calls have no known cost.

## Rebuild of only the `dirty_ids`, with mock models (2026-12-25)

**Question.** `recompute_dirty(ids=...)` rebuilds only the stale conclusions that a
context names. How many rebuild calls does this save, and does a question lose its
conclusion?

**Method.** `partial_rebuild.py`. No model call and no cost. One memory has 3, 12 or 48
subjects. One fact of each subject changes, so all conclusions are stale. Then there is
one question about each subject, one after the other. The query is the text of the
question. The mock models are ideal, and the BM25 search is the real one.

**Rules, written before the first run:**

1. Quality: `ids` finds the current conclusion in at least 99 % of the questions where
   `all` finds it, in each cell.
2. Saving: with 48 subjects, the default `context_top_k` of 50 and one question, `ids`
   makes at most one half of the rebuild calls of `all`.
3. If the two rules are true, estimate a pilot with real models. If only rule 2 is
   false, test a limit on the list with real models, but only for a `first-N` arm that
   obeys the two rules here. If rule 1 is false, `ids` stays an option for special cases.

**Limit of the method.** Each question has words of the old conclusion. A question with
no such word is the known weak point of `dirty_ids`, and this test cannot show it.

### The result (2026-12-25)

```bash
$PY -I benchmarks/partial_rebuild.py --subjects 3,12
$PY -I benchmarks/partial_rebuild.py --subjects 48
```

20 memories for each cell, with `context_top_k` 5, 20 and 50. Rebuild calls after **one**
question, as a mean of the 20 memories:

| Subjects | `context_top_k` | `all` | `ids` | `first-10` | `first-3` | `first-1` |
| --- | --- | --- | --- | --- | --- | --- |
| 3 | 5 | 6.25 | 3.65 | 3.65 | 3.30 | 2.15 |
| 3 | 50 | 6.25 | 6.25 | 6.25 | 4.00 | 2.15 |
| 12 | 5 | 23.95 | 5.40 | 5.40 | 3.25 | 1.95 |
| 12 | 50 | 23.95 | 23.65 | 12.15 | 3.35 | 1.95 |
| 48 | 5 | 94.40 | 7.85 | 7.70 | 4.50 | 1.95 |
| 48 | 20 | 94.40 | 18.95 | 11.60 | 4.60 | 1.95 |
| 48 | 50 | 94.40 | 46.10 | 11.65 | 4.60 | 1.95 |

Rebuild calls after more questions, with 48 subjects and `context_top_k` 50:

| Questions | `all` | `ids` | `first-10` | `first-3` | `first-1` |
| --- | --- | --- | --- | --- | --- |
| 1 | 94.4 | 46.1 | 11.65 | 4.6 | 1.95 |
| 12 | 94.4 | 92.25 | 89.9 | 54.3 | 23.0 |
| 48 | 94.4 | 94.4 | 94.4 | 94.4 | 90.5 |

The current conclusion is in the context, in each `context_top_k`: 60 of 60, 240 of 240
and 960 of 960 questions for `all`, `ids`, `first-10` and `first-3`. `first-1` has 60 of
60, 232 of 240 and 921 of 960. No old conclusion is in a context.

1. True. `ids` loses no conclusion.
2. True, with a very small margin: 46.1 of 94.4 is 49 %, and the limit is 50 %.
3. Thus the next step is an estimate of a pilot with real models.

- **With the default `context_top_k`, the full list saves nothing in a small memory.** With
  3 and 12 subjects, `dirty_ids` has almost all stale conclusions. BM25 finds a
  conclusion that has only a common word of the question.
- **The first three are sufficient here.** The conclusion that answers the question was at
  place 1 or 2 in the list for the first question of each memory. `first-3` makes 5 % of
  the calls for one question in the large memory, and it lost nothing.
- **The saving gets smaller with each question.** After questions about one quarter of the
  subjects, `ids` made 98 % of the calls and `first-3` made 58 %.
- The questions have the words of the conclusions, so the search has an easy task. The
  places in the list can be worse with the queries of a real agent. A pilot must have
  queries that an agent writes, and `first-3` as an arm.
