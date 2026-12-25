"""Compares a rebuild of all stale conclusions with a rebuild of only the `dirty_ids` of a
context. It uses mock models: it makes no network call and has no cost.

One memory has many subjects. A subject is a template of `drm_gen.py` with a person: some
facts and a chain of one to three conclusions. Then one fact of each subject changes, so
all conclusions are stale. The questions come one after the other, each about the last
conclusion of one subject.

    none     no rebuild
    all      one rebuild of all stale conclusions before the first question
    ids      for each question: a context, a rebuild of its `dirty_ids`, a new context
    first-N  the same, with only the first N of the `dirty_ids`

    crates/py-bridge/.venv/bin/python -I benchmarks/partial_rebuild.py

The mock models are ideal: each update supersedes the correct fact, and each rebuild gives
the correct text. The graph and the BM25 search are the real ones. Thus the numbers are
about the search and the number of rebuilds, not about the quality of a model.
"""

import argparse
import concurrent.futures
import functools
import itertools
import json
import pathlib
import random
import sys
import tempfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import drm_gen  # noqa: E402
import drm_mock  # noqa: E402
from drm_templates import TEMPLATES, USER  # noqa: E402

FIRST = (1, 3, 10)
ARMS = ("none", "all", "ids", *(f"first-{count}" for count in FIRST))


def subjects(seed, count):
    """`count` different pairs of a template and a person, each with one update."""
    rng = random.Random(f"partial/{seed}/{count}")
    pairs = rng.sample([(kind, person) for kind in TEMPLATES for person in (USER, *drm_gen.PERSONS)], count)
    return [drm_gen.scenario(rng, kind, "update", rng.choice((1, 2, 3)), person) for kind, person in pairs]


def open_memory(path, rows, top_k):
    """An engine where each conclusion of each subject is stale."""
    import elench

    made = [drm_mock.tables(row) for row in rows]
    tables = {name: [line for one in made for line in one[name]] for name in ("edges", "rewrites")}
    engine = elench.Engine.with_mocks(str(path), tables, {"context_top_k": top_k})
    clock = itertools.count(1)
    batch = [{"text": text, "source": "session-1", "event_time": 1} for row in rows for text in row["facts"]]
    nodes = iter(engine.ingest_batch(batch, next(clock))["facts"])
    for row in rows:
        ids = {f"f{number}": next(nodes)["id"] for number in range(len(row["facts"]))}
        for level, derived in enumerate(row["derived"]):
            ids[f"d{level}"] = engine.add_derived(derived["text"], [ids[name] for name in derived["depends_on"]], 1, next(clock))["id"]
    engine.ingest_batch([{"text": row["updates"][0]["text"], "source": "session-2", "event_time": 2} for row in rows], next(clock))
    stale, expected = engine.graph_stats()["dirty"], sum(row["depth"] for row in rows)
    if stale != expected:
        raise ValueError(f"{stale} stale conclusions, not {expected}")
    return engine, clock


def rebuild(engine, clock, ids=None):
    """The number of rebuilds, each one a call of System 2."""
    report = engine.recompute_dirty(next(clock), ids)
    if report["failed"] or report["blocked"]:
        raise ValueError(f"a mock rebuild did not work: {report}")
    return len(report["replaced"]) + len(report["kept"])


def run_arm(path, rows, order, arm, top_k):
    """One row for each question, in the order of the questions."""
    engine, clock = open_memory(path, rows, top_k)
    calls = rebuild(engine, clock) if arm == "all" else 0
    out = []
    for number in order:
        row = rows[number]
        question = row["derived_question"]["question"]
        ask = functools.partial(engine.build_context_lock, question, question)
        lock = ask()
        stale = lock["dirty_ids"]
        texts = [engine.get_node(node)["text"] for node in stale]
        old = row["derived"][-1]["text"]
        place = texts.index(old) + 1 if old in texts else None
        if arm not in ("none", "all"):
            named = stale if arm == "ids" else stale[: int(arm.split("-")[1])]
            if named:
                calls += rebuild(engine, clock, named)
                lock = ask()
        active = {node["text"] for node in lock["active_nodes"]}
        out.append({"found": row["updates"][0]["derived"][-1] in active, "old": old in active, "calls": calls, "listed": len(stale), "place": place})
    return out


def run_memory(folder, count, top_k, seed):
    rows = subjects(seed, count)
    order = list(range(count))
    random.Random(f"order/{seed}").shuffle(order)
    return {arm: run_arm(folder / f"{count}-{top_k}-{seed}-{arm}.redb", rows, order, arm, top_k) for arm in ARMS}


def percentile(values, share):
    return sorted(values)[min(len(values) - 1, int(share * len(values)))] if values else None


def summary(memories, count, top_k):
    lines = []
    for arm in ARMS:
        runs = [memory[arm] for memory in memories]
        rows = [row for run in runs for row in run]
        after = lambda questions: common.mean([run[questions - 1]["calls"] for run in runs])  # noqa: E731
        firsts = [run[0] for run in runs]
        lines.append(
            {
                "subjects": count,
                "top_k": top_k,
                "arm": arm,
                "questions": len(rows),
                "current conclusion found": sum(row["found"] for row in rows),
                "old conclusion in context": sum(row["old"] for row in rows),
                "calls, 1 question": after(1),
                "calls, 1/4 of the subjects": after(max(1, count // 4)),
                "calls, all subjects": after(count),
                "stale listed, first question": common.mean([row["listed"] for row in firsts]),
                # Only the first question: a later one can find a conclusion that is current.
                "place in the list, median": percentile([row["place"] for row in firsts if row["place"]], 0.5),
                "place, highest": max((row["place"] for row in firsts if row["place"]), default=None),
                "not in the list": sum(row["place"] is None for row in firsts),
            }
        )
    return lines


def numbers(text):
    return [int(part) for part in text.split(",")]


def main():
    parser = argparse.ArgumentParser(description="A rebuild of all stale conclusions against a rebuild of `dirty_ids`.")
    parser.add_argument("--subjects", type=numbers, default=[3, 12, 48])
    parser.add_argument("--top-k", type=numbers, default=[5, 20, 50], help="50 is the default of the engine")
    parser.add_argument("--memories", type=int, default=20, help="memories for each cell, each with its own seed")
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--out", type=pathlib.Path, help="a JSON file for the table")
    args = parser.parse_args()
    lines = []
    with tempfile.TemporaryDirectory() as folder, concurrent.futures.ThreadPoolExecutor(args.workers) as workers:
        for count, top_k in itertools.product(args.subjects, args.top_k):
            run = functools.partial(run_memory, pathlib.Path(folder), count, top_k)
            lines += summary(list(workers.map(run, range(args.memories))), count, top_k)
    print(common.table(lines, list(lines[0])))
    if args.out:
        args.out.write_text(json.dumps({"command": sys.argv[1:], "lines": lines}, indent=1) + "\n")


if __name__ == "__main__":
    main()
