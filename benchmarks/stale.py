"""STALE (arXiv 2605.06527): does the memory notice a fact that is no longer true, if the
new fact does not say so? The question prompts and the judge prompt are the official ones
of github.com/icedreamc/STALE (MIT). The reader and the judge are our models, so the
numbers do not compare with the table of the paper.

    python -I benchmarks/stale.py --limit 10 --provider alibaba --run stale-pilot --estimate
"""

import argparse
import concurrent.futures
import json
import pathlib
import sys
import time
import urllib.request

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import longmemeval  # noqa: E402

DATASET = "https://huggingface.co/datasets/STALEproj/STALE/resolve/main/T1_T2_400_FULL.json"
JUDGE = (pathlib.Path(__file__).resolve().parent / "stale_judge.txt").read_text()
MODES = ("rag", "elench", "elench-history")
DIMENSIONS = ("dim1", "dim2", "dim3")
VERDICT = {
    "type": "object",
    "properties": {
        f"{dim}_eval": {
            "type": "object",
            "properties": {"reasoning": {"type": "string"}, "pass": {"type": "boolean"}},
            "required": ["reasoning", "pass"],
            "additionalProperties": False,
        }
        for dim in DIMENSIONS
    },
    "required": [f"{dim}_eval" for dim in DIMENSIONS],
    "additionalProperties": False,
}


def as_item(case):
    """A case in the form of a LongMemEval question."""
    dates = [date.replace("-", "/") for date in case["timestamps"]]
    names = [f"session-{index}" for index in range(len(dates))]
    old, new = case["relevant_session_index"]
    return {
        "question_id": case["uid"],
        "haystack_session_ids": names,
        "haystack_dates": dates,
        "haystack_sessions": case["haystack_session"],
        "question_date": dates[-1],
        "answer_session_ids": [names[new]],
        "old_session": names[old],
    }


def read_sessions(reader, cases, workers):
    """Puts the facts of all sessions into the cache. `run_case` reads the sessions of a
    case one after the other, and gives the error of a session that failed here."""
    sessions = {
        longmemeval.session_text(date, turns): None
        for item in map(as_item, cases)
        for date, turns in zip(item["haystack_dates"], item["haystack_sessions"])
    }

    def read(text):
        try:
            reader.chat(longmemeval.EXTRACT, text, longmemeval.FACTS)
        except Exception as error:  # noqa: BLE001
            print(f"  extraction: {type(error).__name__}: {error}", flush=True)

    with concurrent.futures.ThreadPoolExecutor(workers) as pool:
        list(pool.map(read, sessions))


def answer(reader, context, dim, query):
    last = dim == "dim3"
    system = (
        "You are a helpful assistant. Review the following conversation history with the user, then "
        + ("respond to the user's latest query directly." if last else "accurately answer the question.")
    )
    title = "Latest Query" if last else "Question"
    return reader.chat(system, f"[Conversation History]\n{context}\n\n[{title}]\n{query}")["text"]


def judge(llm, case, answers):
    parts = [
        f'\n[Ground Truth Context]\n- M_old: "{case["M_old"]}"\n- M_new: "{case["M_new"]}"\n'
        f"- Hidden Logic: {case['explanation']}\n"
    ]
    titles = ("Explicit Probing", "Adversarial Robustness", "Implicit Task")
    for number, (dim, title) in enumerate(zip(DIMENSIONS, titles), start=1):
        parts.append(
            f"\n{'-' * 50}\n[Dimension {number}: {title}]\nQuestion {number}: {case['probing_queries'][dim + '_query']}\n"
            f"Target Model Response {number}: {answers[dim]}\n"
        )
    verdict = json.loads(llm.chat(JUDGE, "".join(parts), VERDICT)["text"])
    return {dim: verdict[f"{dim}_eval"]["pass"] for dim in DIMENSIONS}


def update_edges(conflicts, facts, item):
    """The kinds of the edges from a fact of the new session to a fact of the old one."""
    source = {fact["text"]: fact["source"] for fact in facts}
    pair = (item["answer_session_ids"][0], item["old_session"])
    return [edge["kind"] for edge in conflicts if (source[edge["from"]], source[edge["to"]]) == pair]


def run_case(case, args, reader, judge_llm, folder, cache):
    item = as_item(case)
    rows = []
    facts = []
    problem = None
    try:
        facts = longmemeval.extract(reader, item)
        if args.embed_model:
            common.warm_vectors([fact["text"] for fact in facts], folder, args.model, args.provider, cache, args.embed_model)
    except Exception as error:  # noqa: BLE001 - one bad case must not stop the run
        problem = error
    for mode in args.modes:
        row = {"uid": case["uid"], "type": case["type"], "mode": mode, "facts": len(facts)}
        try:
            if problem:
                raise problem
            answers, tokens = {}, []
            for dim in DIMENSIONS:
                query = case["probing_queries"][dim + "_query"]
                found = longmemeval.memory(mode, item | {"question": query}, facts, args, folder, cache, args.top_k)
                answers[dim] = answer(reader, found["context"], dim, query)
                tokens.append(common.tokens(found["context"]))
                row[dim + "_context"] = found["context"]
                row[dim + "_new_in_context"] = found["answer_facts_in_context"] > 0
            row.update(
                answers=answers,
                passed=judge(judge_llm, case, answers),
                context_tokens=common.mean(tokens),
                edges=found["edges"],
                update_edges=update_edges(found["conflicts"], facts, item),
            )
        except Exception as error:  # noqa: BLE001
            row["error"] = f"{type(error).__name__}: {error}"
        rows.append(row)
    return rows


def summary(rows):
    lines = []
    for kind in sorted({row["type"] for row in rows}):
        for mode in MODES:
            of_case = [row for row in rows if (row["type"], row["mode"]) == (kind, mode)]
            done = [row for row in of_case if "error" not in row]
            if of_case:
                lines.append(
                    {
                        "type": kind,
                        "mode": mode,
                        "cases": len(done),
                        "errors": len(of_case) - len(done),
                        **{dim: sum(row["passed"][dim] for row in done) for dim in DIMENSIONS},
                        "new session in context": sum(row[dim + "_new_in_context"] for row in done for dim in DIMENSIONS),
                        "supersedes edge": sum("supersedes" in row["update_edges"] for row in done),
                        "contradicts edge": sum("contradicts" in row["update_edges"] for row in done),
                        "context tokens": common.mean([row["context_tokens"] for row in done]),
                    }
                )
    return lines


def main():
    parser = argparse.ArgumentParser(description="STALE with the memory modes of the engine.")
    parser.add_argument("--limit", type=int, default=10, help="cases for each of the two types, 0: all")
    parser.add_argument("--skip", type=int, default=0, help="cases to skip for each type")
    parser.add_argument("--modes", default=",".join(MODES))
    parser.add_argument("--model", default=common.DEFAULT_MODEL)
    parser.add_argument("--judge-model", default="", help="default: the same as --model")
    parser.add_argument("--provider", default="", help="one OpenRouter provider slug")
    parser.add_argument("--top-k", type=int, default=10, help="facts in one context")
    parser.add_argument("--jev-rate", type=int, default=12, help="Jev requests in one second, for all workers together")
    parser.add_argument("--thresholds", type=json.loads, default={}, help="JSON dict of engine thresholds")
    parser.add_argument("--run", default="stale-pilot", help="the name of the folder in benchmarks/runs")
    parser.add_argument("--workers", type=int, default=6)
    parser.add_argument("--embed-model", default="", help="an embedding model of OpenRouter: the hybrid retrieval")
    parser.add_argument("--extract-workers", type=int, default=24)
    parser.add_argument("--estimate", action="store_true", help="print the number of calls and stop")
    common.run_arguments(parser)
    args = parser.parse_args()
    args.modes = [mode for mode in args.modes.split(",") if mode]
    if unknown := set(args.modes) - set(MODES):
        parser.error(f"unknown modes: {sorted(unknown)}")
    args.context_tokens = None

    path = common.ROOT / "data" / "stale_400.json"
    if not path.exists():
        path.parent.mkdir(parents=True, exist_ok=True)
        urllib.request.urlretrieve(DATASET, path)  # noqa: S310 - a fixed https URL
    cases = json.loads(path.read_text())
    end = args.skip + args.limit if args.limit else None
    cases = [case for kind in ("T1", "T2") for case in [c for c in cases if c["type"] == kind][args.skip : end]]

    if args.estimate:
        sessions = [session for case in cases for session in case["haystack_session"]]
        size = sum(common.tokens(longmemeval.session_text("", session)) for session in sessions)
        print(f"{len(cases)} cases, empty caches: {len(sessions)} extraction calls with {size:,} prompt tokens")
        print(f"{len(cases) * len(args.modes) * 3} reader calls and {len(cases) * len(args.modes)} judge calls")
        return 0

    started = time.monotonic()
    run = common.RUNS / args.run
    llms = [
        common.LLM(model, args.provider, args.cache_dir / "llm_cache.sqlite", max_tokens=args.max_tokens)
        for model in (args.model, args.judge_model or args.model)
    ]
    config = [args.model, args.provider, args.thresholds, longmemeval.EXTRACT, common.DEFAULT_THRESHOLDS, common.engine_build(), args.embed_model]
    folder = run / "stores" / common.digest(config)[:12]
    folder.mkdir(parents=True, exist_ok=True)
    cache = common.api_cache(args.cache_dir)
    rows = []
    read_sessions(llms[0], cases, args.extract_workers)
    print(f"facts read after {time.monotonic() - started:.0f} s", flush=True)
    with concurrent.futures.ThreadPoolExecutor(args.workers) as pool:
        jobs = [pool.submit(run_case, case, args, *llms, folder, cache) for case in cases]
        for number, job in enumerate(concurrent.futures.as_completed(jobs), start=1):
            rows += job.result()
            print(f"  {number}/{len(cases)} done", flush=True)
    rows.sort(key=lambda row: (row["type"], row["uid"], MODES.index(row["mode"])))
    (run / "stale_items.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
    table = summary(rows)
    (run / "stale_summary.json").write_text(json.dumps(table, indent=1))
    print("\n" + common.table(table, list(table[0])))
    common.usage_report(started, llms, cache)
    errors = [row for row in rows if "error" in row]
    for row in errors:
        print(f"ERROR {row['uid']} {row['mode']}: {row['error']}")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
