"""PaperSearchQA questions for an agent with a search tool: the setting of the RACE
paper (arXiv:2612.03366), on a smaller corpus.

The corpus is one file of `PaperSearchQA/pubmed_abstract_corpus` (about 675,000
abstracts) in a SQLite FTS5 index. Each question is about a paper of that file, so its
gold abstract is in the corpus in the same form as each other row. The agent is a port
of the agent of the official RACE code: up to 10 turns, 3 abstracts for each search, the
answer in `<answer>` tags, scored by exact match.

    uv run --with pyarrow python -I benchmarks/search_qa.py index
    python -I benchmarks/search_qa.py split
    python -I benchmarks/search_qa.py recall --split pilot
    python -I benchmarks/search_qa.py eval --split pilot --limit 20 --provider alibaba \\
        --reasoning none --run search-pilot-qwen-none
"""

import argparse
import concurrent.futures
import json
import pathlib
import random
import re
import sqlite3
import statistics
import sys
import time
import urllib.request

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import race_qa  # noqa: E402
import results  # noqa: E402

QUESTIONS = "PaperSearchQA/PaperSearchQA"
CORPUS = "PaperSearchQA/pubmed_abstract_corpus"
# The corpus is sorted from new papers to old, in 24 files. This one is in the middle.
SHARD = "train-00012-of-00024.parquet"
DATA = common.ROOT / "data" / "race"
INDEX = DATA / "corpus" / "index.sqlite"
SPLIT = common.ROOT / "search_split.json"
SIZES = {"pilot": 40, "train": 40, "val": 100, "test": 100}
# The value of the official RACE code for this task.
TOP_K = 3
# The RACE code has 10. A pilot run has 2.35 turns as a mean, so 5 keeps a run small:
# give `--max-turns 10` for a run to publish.
MAX_TURNS = 5
# The judge of the failure classes is the same for each agent model.
JUDGE = (common.DEFAULT_MODEL, "alibaba")
STOP = ["</search>", "</answer>"]
# The English stop words of Lucene. Without them, one search reads most of the corpus
# (2.6 s and not 0.75 s), and the rank of the gold abstract is the same.
STOP_WORDS = frozenset(
    "a an and are as at be but by for if in into is it no not of on or such that the "
    "their then there these they this to was will with".split()
)

# The words of the agent prompts of the RACE code, without its second tool format.
SYSTEM = (
    "You are an intelligent biomedical literature QA agent.\n"
    "Answer the question with a short biomedical answer span.\n\n"
    "You must reason inside <think> and </think>.\n"
    "If you need outside knowledge, call the literature search tool: <search>query</search>\n"
    "The search result will be returned inside <information> and </information>.\n"
    "You can search multiple times. When you have enough evidence, provide only the short "
    "final answer span inside <answer> and </answer>.\n"
    "Do not include explanations inside <answer>.\n" + race_qa.FORMAT
)
FINAL_TURN = (
    "\n## Final Turn\nYou must provide the final answer now inside <answer> and </answer> "
    "without any further <search>.\n"
)
# The judge reads only a wrong answer of a run that retrieved the gold abstract.
SAME_ENTITY = (
    "I will give you a question, a list of correct answers, and a response from a model. "
    "Answer yes if the response names the same thing as one of the correct answers, in a "
    "different form: a synonym, an abbreviation, a longer name or a shorter name. "
    "Answer no if the response names a different thing.\n\nQuestion: {}\n\n"
    "Correct answers: {}\n\nModel response: {}\n\nAnswer yes or no only."
)
# The classes of a wrong answer, in the order of the checks.
NOT_RETRIEVED = "gold abstract not retrieved"
NO_ANSWER = "retrieved, no answer"
WRONG_FORM = "retrieved, wrong form"
WRONG_ENTITY = "retrieved, wrong entity"


def download(dataset, path):
    target = DATA / "corpus" / pathlib.Path(path).name
    if not target.exists():
        target.parent.mkdir(parents=True, exist_ok=True)
        print(f"download {path}")
        url = f"https://huggingface.co/datasets/{dataset}/resolve/main/{path}"
        urllib.request.urlretrieve(url, target)  # noqa: S310 - a fixed https URL
    return target


def questions():
    """Each question of the two dataset files. The id is the file and the line number:
    the dataset has no id."""
    rows = {}
    for name in ("train", "test"):
        # Not `splitlines`: a question can have a Unicode line separator in it.
        with open(DATA / f"papersearchqa_{name}.jsonl", encoding="utf-8") as lines:
            rows.update({f"{name}-{number}": json.loads(line) for number, line in enumerate(lines)})
    return rows


def title(contents):
    """A corpus row is `TITLE: <title>. ABSTRACT: <abstract>`."""
    return contents.removeprefix("TITLE: ").split(". ABSTRACT: ", 1)[0]


def index():
    """The question files, and the corpus file as an FTS5 table. The table `papers`
    has the row of each paper that a question is about."""
    import pyarrow.parquet as pq  # only this command needs it

    for name in ("train", "test"):
        target = DATA / f"papersearchqa_{name}.jsonl"
        if not target.exists():
            rows = pq.read_table(download(QUESTIONS, f"data/{name}-00000-of-00001.parquet")).to_pylist()
            target.write_text("".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows))
    wanted = {row["paper_title"] for row in questions().values()}
    shard = download(CORPUS, "data/" + SHARD)
    INDEX.unlink(missing_ok=True)
    db = sqlite3.connect(INDEX)
    db.execute("create virtual table docs using fts5(contents)")
    db.execute("create table papers (title text, doc integer)")
    for batch in pq.ParquetFile(shard).iter_batches(batch_size=20_000):
        rows = batch.to_pylist()
        db.executemany("insert into docs (rowid, contents) values (?, ?)", [(row["id"], row["contents"]) for row in rows])
        found = [(title(row["contents"]), row["id"]) for row in rows if title(row["contents"]) in wanted]
        db.executemany("insert into papers values (?, ?)", found)
    db.commit()
    print(f"{db.execute('select count(*) from docs').fetchone()[0]} abstracts in {INDEX}")


def papers(db):
    """The corpus row for each paper title that has exactly one row."""
    rows = db.execute("select title, min(doc) from papers group by title having count(*) = 1")
    return dict(rows.fetchall())


def make_split(rows, gold, seed=42):
    """One question for each paper of the corpus file, so no paper is in two sets."""
    by_paper = {}
    for qid in sorted(rows):
        if rows[qid]["paper_title"] in gold:
            by_paper.setdefault(rows[qid]["pmid"], []).append(qid)
    rng = random.Random(seed)
    chosen = [rng.choice(ids) for _, ids in sorted(by_paper.items())]
    rng.shuffle(chosen)
    # The corpus is in the order of the PMID. A paper with a PMID far from the others
    # of the file is a different paper with the same title.
    middle = statistics.median(int(pmid) for pmid in by_paper)
    chosen = [qid for qid in chosen if abs(int(rows[qid]["pmid"]) - middle) < 1_000_000]
    split, start = {}, 0
    for name, size in SIZES.items():
        split[name] = sorted(chosen[start : start + size])
        start += size
    return split


def match_query(text):
    """An FTS5 query from free text: each word in quotes, joined with `OR`. The text
    of a model has quotes and operators that are an error in `MATCH`, and the default
    `AND` finds nothing for a long question."""
    words = dict.fromkeys(re.findall(r"\w+", text.lower()))
    return " OR ".join(f'"{word}"' for word in words if word not in STOP_WORDS)


def search(db, query, k=TOP_K):
    """The `k` best rows for the query by BM25: `(row id, contents)`."""
    match = match_query(query)
    if not match:
        return []
    sql = "select rowid, contents from docs where docs match ? order by bm25(docs) limit ?"
    return db.execute(sql, (match, k)).fetchall()


def information(query, found):
    """The search result in the form of the RACE code."""
    if not found:
        return f"<information>\nNo results found for query: {query}\n</information>"
    lines = []
    for number, (_, contents) in enumerate(found, start=1):
        abstract = contents.split(". ABSTRACT: ", 1)[-1]
        lines.append(f"Doc {number}(Title: {title(contents)}) {abstract}")
    return "<information>\n" + "\n".join(lines) + "\n</information>"


def tag(reply, name):
    """The text of the last `<name>` tag. The stop sequences cut the closing tag."""
    found = re.findall(rf"<{name}>(.*?)(?:</{name}>|$)", reply, re.DOTALL | re.IGNORECASE)
    return found[-1].strip() if found else None


def agent(llm, db, context, task, decoding=(0, 0), prefix=(), max_turns=MAX_TURNS, top_k=TOP_K):
    """One run of the search agent, in the shape of a task runner for the engine.

    `context` is the playbook text (empty: no rules), `decoding` is the temperature and
    the seed, and `prefix` is the first steps of an earlier run: this run continues
    after them. A step has `text` (short, for a curator), `state` (what the next turn
    reads) and `docs` (the corpus rows of a search). `seconds` and `completion_tokens`
    are the sums of the model calls of this run."""
    steps = list(prefix)
    user = f"{context}\n\nQuestion: {task}" if context else f"Question: {task}"
    answer, calls = None, []
    for turn in range(len(steps), max_turns):
        prompt = user + "".join(step["state"] for step in steps)
        if turn == max_turns - 1:
            prompt += FINAL_TURN
        calls.append(llm.chat(SYSTEM, prompt, stop=STOP, temperature=decoding[0], seed=decoding[1]))
        reply = calls[-1]["text"]
        answer = tag(reply, "answer")
        query = tag(reply, "search")
        if answer is not None or not query:
            break
        found = search(db, query, top_k)
        think = tag(reply, "think")
        kept = [f"[Turn {turn}]"] + ([f"<think>\n{think}\n</think>"] if think else [])
        kept.append(f"<search>\n{query}\n</search>")
        steps.append(
            {
                "text": f"search: {query} -> " + "; ".join(title(contents) for _, contents in found),
                "state": "\n" + "\n".join(kept) + "\n\n" + information(query, found) + "\n",
                "docs": [doc for doc, _ in found],
            }
        )
    sums = {name: sum(call[name] or 0 for call in calls) for name in ("seconds", "completion_tokens")}
    return {"steps": steps, "answer": answer, **sums}


def failure(line, same_entity):
    """The class of a wrong answer. `same_entity` asks the judge, only when it is necessary."""
    if not line["gold_retrieved"]:
        return NOT_RETRIEVED
    if line["answer"] is None:
        return NO_ANSWER
    return WRONG_FORM if same_entity() else WRONG_ENTITY


def evaluate(llm, judge, connect, rows, ids, gold, max_turns=MAX_TURNS, workers=8, top_k=TOP_K):
    """One deterministic run with no rules for each question, `workers` at a time. A
    call with an error is a wrong answer. `connect` opens the index: a SQLite
    connection is for one thread only."""

    def one(qid):
        row = rows[qid]
        line = {"id": qid, "question": row["question"], "golden": row["golden_answers"]}
        try:
            db = connect()
            run = agent(llm, db, "", row["question"], max_turns=max_turns, top_k=top_k)
            db.close()
            docs = [doc for step in run["steps"] for doc in step["docs"]]
            line.update(
                answer=run["answer"],
                correct=run["answer"] is not None and race_qa.exact_match(run["answer"], row["golden_answers"]),
                turns=len(run["steps"]) + 1,
                searches=[step["text"] for step in run["steps"]],
                gold_retrieved=gold[row["paper_title"]] in docs,
                gold_first_search=gold[row["paper_title"]] in docs[:top_k],
                tokens=common.tokens("".join(step["state"] for step in run["steps"])),
                seconds=round(run["seconds"], 2),
                completion_tokens=run["completion_tokens"],
            )
            if not line["correct"]:
                prompt = SAME_ENTITY.format(row["question"], "; ".join(row["golden_answers"]), line["answer"])
                line["failure"] = failure(line, lambda: "yes" in judge.chat(None, prompt)["text"].lower())
        except RuntimeError as error:
            line.update(answer=None, correct=False, error=str(error))
        return line

    out = []
    with concurrent.futures.ThreadPoolExecutor(workers) as pool:
        # `map` gives the lines in the order of the ids.
        for line in pool.map(one, ids):
            out.append(line)
            print(f"  {len(out)}/{len(ids)} {'correct' if line['correct'] else line.get('failure', 'error')}", flush=True)
    return out


def recall(db, rows, ids, gold):
    """No model: one search with the question as the query. In how many questions is
    the gold abstract in the first 1, 3 and 10 rows?"""
    ranks = []
    for qid in ids:
        docs = [doc for doc, _ in search(db, rows[qid]["question"], 10)]
        doc = gold[rows[qid]["paper_title"]]
        ranks.append(docs.index(doc) + 1 if doc in docs else None)
    line = {"questions": len(ids)}
    line.update({f"gold in top {k}": sum(rank is not None and rank <= k for rank in ranks) for k in (1, 3, 10)})
    return line


def result(args, split, lines, usage):
    """The run as the dict of a tracked result file."""
    done = [line for line in lines if "error" not in line]
    classes = [line["failure"] for line in done if not line["correct"]]
    arm = results.arm(
        correct=sum(line["correct"] for line in lines),
        total=len(lines),
        context_tokens=common.mean([line["tokens"] for line in done]),
        playbook_tokens=0,
        rules=0,
        turns_mean=common.mean([line["turns"] for line in done]),
        gold_retrieved=sum(line["gold_retrieved"] for line in done),
        store_bytes=INDEX.stat().st_size,
        llm_calls=usage["llm"]["calls"],
        jev_calls=0,
        errors=len(lines) - len(done),
        extra={
            "failures": {name: classes.count(name) for name in (NOT_RETRIEVED, NO_ANSWER, WRONG_FORM, WRONG_ENTITY)},
            "gold_in_first_search": sum(line["gold_first_search"] for line in done),
            "answers_with_no_search": sum(line["turns"] == 1 for line in done),
            "runs_at_the_turn_limit": sum(line["turns"] == args.max_turns for line in done),
            "corpus_file": SHARD,
            # The answer time and the completion tokens (with reasoning) of the agent
            # for one question, and the sums of all calls of the run, with the judge.
            "seconds_mean": common.mean([line["seconds"] for line in done]),
            "completion_tokens_mean": common.mean([line["completion_tokens"] for line in done]),
            "usage": usage["llm"],
        },
    )
    columns = {
        "correct": [line["correct"] for line in lines],
        "gold_retrieved": [line.get("gold_retrieved") for line in lines],
        "tokens": [line.get("tokens") for line in lines],
        "turns": [line.get("turns") for line in lines],
        "failure": [line.get("failure") for line in lines],
        "seconds": [line.get("seconds") for line in lines],
        "completion_tokens": [line.get("completion_tokens") for line in lines],
    }
    meta = results.meta(
        suite="search-qa",
        run=args.run,
        split=split,
        model=args.model,
        provider=args.provider or None,
        jev_model=None,
        thresholds={
            "max_turns": args.max_turns,
            "search_top_k": args.top_k,
            "reasoning": args.reasoning or None,
            "max_tokens": args.max_tokens,
        },
        command=results.command(),
    )
    return {
        "meta": meta,
        "arms": {"no-rules": arm},
        "per_question": {"ids": [line["id"] for line in lines], "arms": {"no-rules": columns}},
    }


def main():
    parser = argparse.ArgumentParser(description="PaperSearchQA with a search agent.")
    parser.add_argument("command", choices=["index", "split", "recall", "eval"])
    parser.add_argument("--split", default="pilot", choices=sorted(SIZES))
    parser.add_argument("--model", default=common.DEFAULT_MODEL)
    parser.add_argument("--provider", default="", help="one OpenRouter provider slug, such as alibaba")
    parser.add_argument("--reasoning", default="", help="the reasoning effort of the agent model: `none` is no reasoning")
    parser.add_argument("--max-turns", type=int, default=MAX_TURNS)
    parser.add_argument("--top-k", type=int, default=TOP_K, help="the number of abstracts that one search gives")
    parser.add_argument("--limit", type=int, default=0, help="only the first questions of the set, 0: all")
    parser.add_argument("--workers", type=int, default=8)
    parser.add_argument("--run", default="search-pilot", help="the name of the folder in benchmarks/runs")
    common.run_arguments(parser)
    args = parser.parse_args()
    started = time.monotonic()

    if args.command == "index":
        index()
        return 0
    rows = questions()

    def connect():
        return sqlite3.connect(f"file:{INDEX}?mode=ro", uri=True)

    db = connect()
    gold = papers(db)
    if args.command == "split":
        split = make_split(rows, gold)
        SPLIT.write_text(json.dumps(split, indent=1) + "\n")
        print(f"{len(gold)} papers of the questions are in the corpus file, split: {SIZES}")
        return 0
    ids = json.loads(SPLIT.read_text())[args.split]
    ids = ids[: args.limit] if args.limit else ids
    if args.command == "recall":
        line = recall(db, rows, ids, gold)
        print(common.table([line], list(line)))
        return 0

    run = common.RUNS / args.run
    run.mkdir(parents=True, exist_ok=True)
    cache = args.cache_dir / "llm_cache.sqlite"
    llm = common.LLM(args.model, args.provider, cache, reasoning=args.reasoning, max_tokens=args.max_tokens)
    judge = common.LLM(*JUDGE, cache, max_tokens=args.max_tokens)
    lines = evaluate(llm, judge, connect, rows, ids, gold, args.max_turns, args.workers, args.top_k)
    (run / f"eval_no-rules_{args.split}.jsonl").write_text("".join(json.dumps(line) + "\n" for line in lines))
    data = result(args, args.split, lines, common.usage_report(started, [llm, judge]))
    path = results.write(data)
    arm = data["arms"]["no-rules"]
    line = {name: arm[name] for name in ("correct", "total", "accuracy", "turns_mean", "gold_retrieved", "errors")}
    line.update(arm["extra"]["failures"], **{name: arm["extra"][name] for name in ("seconds_mean", "completion_tokens_mean")})
    print(common.table([line], list(line)))
    print(f"result: {path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
