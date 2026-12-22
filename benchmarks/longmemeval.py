"""LongMemEval with four memory modes that share one reader and one judge.

    full            all sessions as text (no memory system)
    rag             the engine with no edges: the retriever and the solver only
    elench          the engine with Jev edges: a superseded fact is not in the context
    elench-history  the same store and the same lock as `elench`, and each fact shows
                    the facts that it replaced

Run it from the repository root with the Python of `crates/py-bridge/.venv`:

    python -I benchmarks/longmemeval.py --question-types knowledge-update --limit 10
"""

import argparse
import calendar
import concurrent.futures
import json
import pathlib
import sys
import time
import urllib.request

# `-I` keeps the folder of the script out of the import path, so add it here.
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402

DATASET = "https://huggingface.co/datasets/xiaowu0162/longmemeval-cleaned/resolve/main/"
MODES = ("full", "rag", "elench", "elench-history")

# A change to this text changes the facts: it is part of the name of the store folder.
EXTRACT = (
    "You read one chat session between a user and an assistant. Write the facts that a "
    "memory must keep to answer later questions of the user: events, numbers, names, "
    "plans, preferences of the user, and the things that the assistant recommended or "
    "told the user. Each fact is one short sentence that is true without the other "
    "facts: write each name in full and use no pronoun without its noun. Keep each "
    "number and each name exactly. If the session gives a date, or a relative date such "
    "as 'last week' can be calculated from the session date, write the full date in the "
    "fact. Do not write that the assistant cannot do something. Give 5 to 40 facts."
)
FACTS = {
    "type": "object",
    "properties": {"facts": {"type": "array", "items": {"type": "string"}}},
    "required": ["facts"],
    "additionalProperties": False,
}


def epoch(date):
    """Seconds for a date such as `2023/05/25 (Thu) 20:21`."""
    parsed = time.strptime(date[:10] + date[-6:], "%Y/%m/%d %H:%M")
    return calendar.timegm(parsed)


def session_text(date, turns):
    lines = [f"Session date: {date}"]
    lines += [f"{turn['role']}: {turn['content']}" for turn in turns]
    return "\n".join(lines)


def extract(llm, item):
    """The facts of all sessions in time order, with no fact two times in one session."""
    facts = []
    sessions = zip(item["haystack_session_ids"], item["haystack_dates"], item["haystack_sessions"])
    for source, date, turns in sorted(sessions, key=lambda session: epoch(session[1])):
        answer = llm.chat(EXTRACT, session_text(date, turns), FACTS)
        texts = [text.strip() for text in json.loads(answer["text"])["facts"]]
        for text in dict.fromkeys(text for text in texts if text):
            facts.append({"text": text, "source": source, "date": date, "time": epoch(date)})
    return facts


def sessions(facts):
    """The facts in groups of one session each, in the order of the facts."""
    groups = []
    for fact in facts:
        if not groups or groups[-1][0]["source"] != fact["source"]:
            groups.append([])
        groups[-1].append(fact)
    return groups


def memory(mode, item, facts, args, folder, cache, top_k):
    """Builds the store of one question (or opens a completed one) and solves its lock
    for `top_k` facts. The store does not change with `top_k`."""
    thresholds = dict(common.DEFAULT_THRESHOLDS, context_top_k=top_k, **args.thresholds)
    if mode == "rag":
        # No candidate for a new fact, so no Jev request and no edge.
        thresholds["ingest_top_k"] = 0
    history = mode.endswith("-history")
    store = folder / f"{item['question_id']}-{mode.removesuffix('-history')}.redb"
    done = store.with_suffix(".json")
    if not done.exists():
        store.unlink(missing_ok=True)
    # The workers share the Jev rate of the run: each engine has its own limit.
    jev_rate = max(1, args.jev_rate // args.workers)
    # Two modes and all budgets use one store, one after the other.
    with common.make_engine(store, args.model, args.provider, thresholds, cache, jev_rate, max_tokens=args.max_tokens, embed_model=getattr(args, "embed_model", "")) as engine:
        return solve(engine, mode, item, facts, args, store, done, history)


def solve(engine, mode, item, facts, args, store, done, history):
    if done.exists():
        build = json.loads(done.read_text())
    else:
        started = time.monotonic()
        edges, labels, texts, times, sources, conflicts = {}, {}, {}, {}, {}, []
        # One generation for each session: a generation holds the full graph.
        for number, session in enumerate(sessions(facts), start=1):
            batch = [
                {
                    "text": fact["text"],
                    "source": fact["source"],
                    "event_time": fact["time"],
                    # Advice of the assistant is not a state of the user or the world.
                    "relate": not common.about_assistant(fact["text"]),
                }
                for fact in session
            ]
            for fact, report in zip(session, engine.ingest_batch(batch, number)["facts"]):
                labels[report["id"]] = fact["date"][:10]
                texts[report["id"]] = fact["text"]
                times[report["id"]] = fact["time"]
                sources[report["id"]] = fact["source"]
                for edge in report["edges"]:
                    edges[edge["kind"]] = edges.get(edge["kind"], 0) + 1
                    if edge["kind"] != "supports":
                        # The pairs to read by hand: a wrong edge of these kinds hides a fact.
                        pair = {"kind": edge["kind"], "from": texts[edge["from"]], "to": texts[edge["to"]]}
                        conflicts.append(pair)
        build = {
            "edges": edges,
            "labels": labels,
            "texts": texts,
            "times": times,
            "sources": sources,
            "conflicts": conflicts,
            "build_seconds": time.monotonic() - started,
        }
        done.write_text(json.dumps(build))

    started = time.monotonic()
    lock = engine.build_context_lock(
        item["question"], item["question"], args.context_tokens, epoch(item["question_date"])
    )
    stats = engine.graph_stats()
    # A fact of a session with the answer: with no such fact, the retriever missed, and
    # no edge can repair the answer.
    shown = [node["id"] for node in lock["active_nodes"]]
    if history:
        shown += [old["id"] for node in lock["active_nodes"] for old in node["replaces"]]
    answer_sessions = set(item.get("answer_session_ids", []))
    return {
        "context": common.render(lock, build["labels"], history),
        "answer_facts_in_context": sum(build.get("sources", {}).get(node) in answer_sessions for node in shown),
        "edges": build["edges"],
        "conflicts": build["conflicts"],
        # `(kept, dropped)`: the solver kept one fact of a `Contradicts` pair.
        "dropped": [
            {name: build["texts"][pair[name]] for name in ("kept", "dropped")}
            for pair in lock["dropped_conflicts"]
        ],
        "superseded": stats["superseded"],
        "build_seconds": build["build_seconds"],
        "lock_seconds": time.monotonic() - started,
        "store_bytes": store.stat().st_size,
    }


def run_item(item, args, reader, judge, folder, cache):
    try:
        facts, problem = extract(reader, item), None
    except Exception as error:  # noqa: BLE001 - one bad item must not stop the run
        facts, problem = [], f"{type(error).__name__}: {error}"
    rows = []
    # `full` has no budget: one row. Each other mode has one row for each budget.
    cases = [(mode, top_k) for top_k in args.top_ks for mode in args.modes if mode != "full"]
    for mode, top_k in [("full", None)] * ("full" in args.modes) + cases:
        row = {
            "question_id": item["question_id"],
            "question_type": item["question_type"],
            "mode": mode,
            "top_k": top_k,
            "question": item["question"],
            "gold": item["answer"],
            "facts": len(facts),
        }
        try:
            if problem:
                raise RuntimeError("fact extraction: " + problem)
            if mode == "full":
                sessions = zip(item["haystack_dates"], item["haystack_sessions"])
                row["context"] = "\n\n".join(session_text(date, turns) for date, turns in sessions)
            else:
                row.update(memory(mode, item, facts, args, folder, cache, top_k))
            answer = common.read(reader, row["context"], item["question"], item["question_date"])
            row.update(
                answer=answer["text"],
                provider=answer["provider"],
                answer_cached=answer["cached"],
                prompt_tokens=answer["prompt_tokens"],
                answer_seconds=answer["seconds"],
                context_tokens=common.tokens(row["context"]),
                correct=common.judge(
                    judge,
                    item["question_type"],
                    item["question"],
                    item["answer"],
                    answer["text"],
                    abstention="_abs" in item["question_id"],
                ),
            )
        except Exception as error:  # noqa: BLE001 - one bad item must not stop the run
            row["error"] = f"{type(error).__name__}: {error}"
        rows.append(row)
    return rows


def cases(rows):
    """Each `(mode, top_k)` of the rows, in the order of the modes."""
    found = {(row["mode"], row["top_k"]) for row in rows}
    return sorted(found, key=lambda case: (MODES.index(case[0]), case[1] or 0))


def summary(rows):
    lines = []
    for mode, top_k in cases(rows):
        of_case = [row for row in rows if (row["mode"], row["top_k"]) == (mode, top_k)]
        done = [row for row in of_case if "error" not in row]
        lines.append(
            {
                "mode": mode,
                "top-k": top_k,
                "items": len(done),
                "errors": len(of_case) - len(done),
                "accuracy": common.mean([float(row["correct"]) for row in done]),
                # Questions with a fact of an answer session in the context.
                "answer fact in context": sum(row["answer_facts_in_context"] > 0 for row in done if "answer_facts_in_context" in row)
                if mode != "full"
                else None,
                "context tokens": common.mean([row["context_tokens"] for row in done]),
                "prompt tokens": common.mean([row["prompt_tokens"] for row in done]),
                "answer s": common.mean([row["answer_seconds"] for row in done]),
                "build s": common.mean([row.get("build_seconds") for row in done]),
                "lock s": common.mean([row.get("lock_seconds") for row in done]),
                "superseded": common.mean([row.get("superseded") for row in done]),
                "store MB": common.mean([row["store_bytes"] / 1e6 for row in done if "store_bytes" in row]),
            }
        )
    return lines


def load(path, question_types, limit, skip=0):
    if not path.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
        print(f"download {path.name}")
        urllib.request.urlretrieve(DATASET + path.name, path)  # noqa: S310 - a fixed https URL
    items = json.loads(path.read_text())
    selected = []
    for question_type in question_types or sorted({item["question_type"] for item in items}):
        of_type = [item for item in items if item["question_type"] == question_type]
        selected += of_type[skip : skip + limit] if limit else of_type[skip:]
    return selected


def main():
    parser = argparse.ArgumentParser(description="LongMemEval with four memory modes.")
    parser.add_argument("--file", default="longmemeval_oracle.json", help="a file name in benchmarks/data")
    parser.add_argument("--question-types", default="", help="comma list, default: all types")
    parser.add_argument("--limit", type=int, default=0, help="items for each question type, 0: all")
    parser.add_argument("--skip", type=int, default=0, help="items to skip for each question type")
    parser.add_argument("--modes", default=",".join(MODES))
    parser.add_argument("--model", default=common.DEFAULT_MODEL)
    parser.add_argument("--judge-model", default="", help="default: the same as --model")
    parser.add_argument("--provider", default="", help="one OpenRouter provider slug, such as alibaba")
    parser.add_argument("--top-k", default="10", help="facts in one context: a comma list gives one result for each")
    parser.add_argument("--jev-rate", type=int, default=12, help="Jev requests in one second, for all workers together")
    parser.add_argument("--context-tokens", type=int, default=None, help="token budget of one context")
    parser.add_argument("--thresholds", type=json.loads, default={}, help="JSON dict of engine thresholds")
    parser.add_argument("--run", default="pilot", help="the name of the folder in benchmarks/runs")
    parser.add_argument("--workers", type=int, default=4)
    common.run_arguments(parser)
    args = parser.parse_args()
    started = time.monotonic()
    args.modes = [mode for mode in args.modes.split(",") if mode]
    unknown = set(args.modes) - set(MODES)
    if unknown:
        parser.error(f"unknown modes: {sorted(unknown)}")
    args.top_ks = [int(top_k) for top_k in args.top_k.split(",")]
    question_types = [name for name in args.question_types.split(",") if name]

    run = common.RUNS / args.run
    limit = {"max_tokens": args.max_tokens}
    reader = common.LLM(args.model, args.provider, args.cache_dir / "llm_cache.sqlite", **limit)
    judge = common.LLM(args.judge_model or args.model, args.provider, args.cache_dir / "llm_cache.sqlite", **limit)
    # A store is used again only for the same facts, models and thresholds. The number
    # of facts in a context changes the lock only, so it is not in the name.
    config = [args.model, args.provider, args.thresholds, EXTRACT, common.DEFAULT_THRESHOLDS, common.engine_build()]
    # Increase this number when the way the script builds a store changes.
    config.append("store-build-2: assistant statements have no edge step")
    folder = run / "stores" / common.digest(config)[:12]
    folder.mkdir(parents=True, exist_ok=True)

    cache = common.api_cache(args.cache_dir)
    items = load(common.ROOT / "data" / args.file, question_types, args.limit, args.skip)
    print(f"{len(items)} questions, modes {args.modes}, model {args.model}, provider {args.provider or 'any'}")
    rows, completed = [], 0
    with concurrent.futures.ThreadPoolExecutor(args.workers) as pool:
        jobs = [pool.submit(run_item, item, args, reader, judge, folder, cache) for item in items]
        for job in concurrent.futures.as_completed(jobs):
            rows += job.result()
            completed += 1
            print(f"  {completed}/{len(items)} done", flush=True)

    rows.sort(key=lambda row: (row["question_id"], row["top_k"] or 0, MODES.index(row["mode"])))
    (run / "longmemeval_items.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
    for mode, top_k in cases(rows):
        # The input format of the official `evaluate_qa.py`.
        lines = [
            json.dumps({"question_id": row["question_id"], "hypothesis": row["answer"]}) + "\n"
            for row in rows
            if (row["mode"], row["top_k"]) == (mode, top_k) and "error" not in row
        ]
        budget = f"_k{top_k}" if len(args.top_ks) > 1 and top_k else ""
        (run / f"longmemeval_hypotheses_{mode}{budget}.jsonl").write_text("".join(lines))

    total = summary(rows)
    by_type = []
    for question_type in sorted({row["question_type"] for row in rows}):
        of_type = [row for row in rows if row["question_type"] == question_type]
        by_type += [{"type": question_type, **line} for line in summary(of_type)]
    report = {
        "llm_cache_hits": common.rate(reader.hits + judge.hits, reader.misses + judge.misses),
        # The Jev and System 2 calls of the engines of this run: read and made.
        "engine_cache": cache.stats(),
        "providers": sorted({row["provider"] for row in rows if row.get("provider")}),
        "facts_per_question": common.mean([row["facts"] for row in rows]),
        "total": total,
        "by_type": by_type,
    }
    (run / "longmemeval_summary.json").write_text(json.dumps(report, indent=1))

    print("\n" + common.table(total, list(total[0])))
    print("\n" + common.table(by_type, ["type", "mode", "top-k", "items", "accuracy", "context tokens"]))
    print(f"\nfacts for each question: {report['facts_per_question']:.1f}")
    print(f"providers: {report['providers']}")
    common.usage_report(started, [reader, judge], cache)
    for row in rows:
        if "error" in row:
            print(f"ERROR {row['question_id']} {row['mode']}: {row['error']}")
    print(f"results: {run}")
    return 1 if any("error" in row for row in rows) else 0


if __name__ == "__main__":
    sys.exit(main())
