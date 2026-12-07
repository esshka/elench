"""A small suite for derived memories, in the manner of DRM-Bench. It is our own data.

Each scenario has two sessions. Session 1 gives facts and a conclusion that is made
from them. Session 2 gives a new value of the first fact. Then two questions:

    SourceUpdate   the new value of the fact
    DerivedUpdate  the conclusion, which must agree with the new value

In a `cosmetic` scenario the new value does not change the conclusion, and a second
conclusion depends on the first one. Early cutoff must then stop the rebuild cascade.

    python -I benchmarks/drm_mini.py --provider alibaba

With `--distractors N`, each scenario also gets N facts and conclusions about other
persons and things, and `--top-k` makes the context small. Then the question can get
the old conclusion without the new fact, which is the failure that a rebuild prevents.

    python -I benchmarks/drm_mini.py --provider alibaba --distractors 42 --top-k 5

In the mode `elench-missing-edge`, no conclusion declares the fact that changes. It
shows the result when an agent does not give one of its sources.
"""

import argparse
import concurrent.futures
import json
import pathlib
import random
import sys
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import results  # noqa: E402

# full: all text. rag-facts-only: the engine with no edges and no stored conclusion.
# rag: the engine with no edges. elench: the engine with edges and rebuilds.
# elench-missing-edge: as elench, but no conclusion declares the fact that changes.
MODES = ("full", "rag-facts-only", "rag", "elench", "elench-missing-edge")
QUESTIONS = (("source", "source_question"), ("derived", "derived_question"))


def load(path, kinds):
    scenarios = [json.loads(line) for line in path.read_text().splitlines() if line.strip()]
    return [scenario for scenario in scenarios if not kinds or scenario["kind"] in kinds]


def distractors(scenario, count, pool):
    """Groups of two facts and one conclusion: the group of the scenario, then groups of
    other scenarios. The selection is the same in each run."""
    if count <= 0:
        return []
    others = [group for group in pool if group["id"] != scenario["id"]]
    random.Random(scenario["id"]).shuffle(others)
    own = [group for group in pool if group["id"] == scenario["id"]]
    return (own + others)[: -(-count // 3)]


def missing_edge(scenario):
    """The scenario with no edge from a conclusion to the fact that changes. `None` if a
    manifest becomes empty: the engine refuses a conclusion with no manifest."""
    derived = [dict(one, depends_on=[name for name in one["depends_on"] if name != "f0"]) for one in scenario["derived"]]
    return dict(scenario, derived=derived) if all(one["depends_on"] for one in derived) else None


def full_context(scenario, groups=()):
    lines = ["Session 1:"]
    lines += [f"- {fact}" for fact in scenario["facts"]]
    lines += [f"- {fact}" for group in groups for fact in group["facts"]]
    lines += [f"- Conclusion: {derived['text']}" for derived in scenario["derived"]]
    lines += [f"- Conclusion: {group['conclusion']['text']}" for group in groups]
    lines += ["", "Session 2:", f"- {scenario['update']}"]
    return "\n".join(lines)


def build(engine, scenario, groups, conclusions=True):
    """Session 1, session 2 and the rebuild. The result says what the engine found.
    Without `conclusions`, the memory has the facts only."""
    ids, labels, other = {}, {}, set()
    time_now = 0
    for number, fact in enumerate(scenario["facts"]):
        time_now += 1
        ids[f"f{number}"] = engine.ingest_fact(fact, "session-1", time_now, time_now)["id"]
    for number, derived in enumerate(scenario["derived"] if conclusions else []):
        time_now += 1
        manifest = [ids[name] for name in derived["depends_on"]]
        ids[f"d{number}"] = engine.add_derived(derived["text"], manifest, time_now, time_now)["id"]
    for group in groups:
        time_now += 1
        batch = [{"text": fact, "source": "session-1", "event_time": time_now} for fact in group["facts"]]
        facts = [fact["id"] for fact in engine.ingest_batch(batch, time_now)["facts"]]
        other.update(facts)
        if conclusions:
            manifest = [facts[int(name[1:])] for name in group["conclusion"]["depends_on"]]
            other.add(engine.add_derived(group["conclusion"]["text"], manifest, time_now, time_now)["id"])
    labels.update({node: "session 1" for node in [*ids.values(), *other]})

    update = engine.ingest_fact(scenario["update"], "session-2", time_now + 1, time_now + 1)
    labels[update["id"]] = "session 2"
    rebuilt = engine.recompute_dirty(time_now + 2)
    return {
        "labels": labels,
        "edges": [edge["kind"] for edge in update["edges"]],
        # The update must supersede the first fact. If not, nothing becomes dirty.
        "supersedes_found": any(
            edge["kind"] == "supersedes" and edge["to"] == ids["f0"] for edge in update["edges"]
        ),
        # A wrong edge: the new fact supersedes a fact about a different person or thing.
        "supersedes_to_distractor": sum(
            edge["kind"] == "supersedes" and edge["to"] in other for edge in update["edges"]
        ),
        # This edge keeps one of the two out of a context. It makes no conclusion dirty.
        "contradicts_conclusion": any(
            edge["kind"] == "contradicts" and edge["to"] == ids.get("d0") for edge in update["edges"]
        ),
        "dirtied": len(update["dirtied"]),
        "replaced": len(rebuilt["replaced"]),
        "kept": len(rebuilt["kept"]),
        "unchanged": len(rebuilt["unchanged"]),
    }


def memory(mode, scenario, groups, args, folder, cache):
    thresholds = dict(common.DEFAULT_THRESHOLDS, **args.thresholds)
    if args.top_k:
        thresholds["context_top_k"] = args.top_k
    if not mode.startswith("elench"):
        thresholds["ingest_top_k"] = 0
    store = folder / f"{scenario['id']}-{mode}.redb"
    done = store.with_suffix(".json")
    if not done.exists():
        store.unlink(missing_ok=True)
    engine = common.make_engine(store, args.model, args.provider, thresholds, cache, max_tokens=args.max_tokens)
    if done.exists():
        result = json.loads(done.read_text())
    else:
        started = time.monotonic()
        result = build(engine, scenario, groups, conclusions=mode != "rag-facts-only")
        result["build_seconds"] = time.monotonic() - started
        done.write_text(json.dumps(result))
    return engine, result


def run_scenario(scenario, args, reader, judge, folder, cache):
    rows = []
    groups = distractors(scenario, args.distractors, args.pool)
    for mode in args.modes:
        stored = missing_edge(scenario) if mode == "elench-missing-edge" else scenario
        if stored is None:
            continue
        row = {"id": scenario["id"], "kind": scenario["kind"], "mode": mode}
        try:
            engine, labels = None, {}
            if mode != "full":
                engine, result = memory(mode, stored, groups, args, folder, cache)
                labels = result.pop("labels")
                row.update(result)
            for name, key in QUESTIONS:
                question = scenario[key]["question"]
                if engine:
                    lock = engine.build_context_lock(question, question, None, 1000)
                    context = common.render(lock, labels)
                else:
                    context = full_context(scenario, groups)
                answer = common.read(reader, context, question)
                row[name] = {
                    "question": question,
                    "gold": scenario[key]["answer"],
                    "context": context,
                    "answer": answer["text"],
                    "provider": answer["provider"],
                    "context_tokens": common.tokens(context),
                    # Is the new fact in the context, and is the first conclusion of
                    # session 1 in it with its old text?
                    "update_in_context": scenario["update"] in context,
                    "old_conclusion_in_context": scenario["derived"][0]["text"] in context,
                    "context_lines": context.count("\n- ") + context.startswith("- "),
                    "correct": common.judge(
                        judge, "knowledge-update", question, scenario[key]["answer"], answer["text"]
                    ),
                }
        except Exception as error:  # noqa: BLE001 - one bad scenario must not stop the run
            row["error"] = f"{type(error).__name__}: {error}"
        rows.append(row)
    return rows


def summary(rows, modes):
    lines = []
    for mode in modes:
        done = [row for row in rows if row["mode"] == mode and "error" not in row]
        updates = [row for row in done if row["kind"] == "update"]
        cosmetic = [row for row in done if row["kind"] == "cosmetic"]
        correct = lambda group, name: common.mean([float(row[name]["correct"]) for row in group])  # noqa: E731
        lines.append(
            {
                "mode": mode,
                "scenarios": len(done),
                "errors": sum(1 for row in rows if row["mode"] == mode and "error" in row),
                "SourceUpdate": correct(done, "source"),
                "DerivedUpdate": correct(updates, "derived"),
                "derived, cosmetic": correct(cosmetic, "derived"),
                # For the question about the conclusion in the update scenarios.
                "new fact in context": common.mean([float(row["derived"]["update_in_context"]) for row in updates]),
                "old conclusion in context": common.mean(
                    [float(row["derived"]["old_conclusion_in_context"]) for row in updates]
                ),
                "supersedes found": common.mean([float(row["supersedes_found"]) for row in done if "supersedes_found" in row]),
                "supersedes to distractor": sum(row.get("supersedes_to_distractor", 0) for row in done),
                "contradicts to conclusion": sum(row.get("contradicts_conclusion", False) for row in done),
                "rebuild calls": sum(row.get("replaced", 0) + row.get("kept", 0) for row in done),
                "calls saved": sum(row.get("unchanged", 0) for row in done),
                "context tokens": common.mean([row[name]["context_tokens"] for row in done for name, _ in QUESTIONS]),
                "build s": common.mean([row.get("build_seconds") for row in done]),
            }
        )
    return lines


def main():
    parser = argparse.ArgumentParser(description="The DRM-style suite for derived memories.")
    parser.add_argument("--file", default=str(common.ROOT / "drm_mini.jsonl"))
    parser.add_argument("--kinds", default="", help="update, cosmetic or the two (default)")
    parser.add_argument("--modes", default=",".join(MODES))
    parser.add_argument("--model", default=common.DEFAULT_MODEL)
    parser.add_argument("--judge-model", default="", help="default: the same as --model")
    parser.add_argument("--provider", default="", help="one OpenRouter provider slug, such as alibaba")
    parser.add_argument("--distractors", type=int, default=0, help="extra facts and conclusions for each scenario")
    parser.add_argument("--top-k", type=int, default=0, help="facts and conclusions in one context, 0: the engine default")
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

    run = common.RUNS / args.run
    limit = {"max_tokens": args.max_tokens}
    reader = common.LLM(args.model, args.provider, args.cache_dir / "llm_cache.sqlite", **limit)
    judge = common.LLM(args.judge_model or args.model, args.provider, args.cache_dir / "llm_cache.sqlite", **limit)
    scenarios = load(pathlib.Path(args.file), [kind for kind in args.kinds.split(",") if kind])
    # A store is used again only for the same scenarios, models and thresholds.
    args.pool = load(common.ROOT / "drm_distractors.jsonl", [])
    config = [args.model, args.provider, args.thresholds, common.DEFAULT_THRESHOLDS, scenarios, common.engine_build()]
    config += [args.distractors, args.top_k, args.pool]
    folder = run / "drm_stores" / common.digest(config)[:12]
    folder.mkdir(parents=True, exist_ok=True)

    cache = common.api_cache(args.cache_dir)
    print(f"{len(scenarios)} scenarios, modes {args.modes}, model {args.model}, provider {args.provider or 'any'}")
    rows = []
    with concurrent.futures.ThreadPoolExecutor(args.workers) as pool:
        jobs = [pool.submit(run_scenario, scenario, args, reader, judge, folder, cache) for scenario in scenarios]
        for job in concurrent.futures.as_completed(jobs):
            rows += job.result()
    rows.sort(key=lambda row: (row["id"], MODES.index(row["mode"])))
    (run / "drm_mini_items.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))

    total = summary(rows, args.modes)
    (run / "drm_mini_summary.json").write_text(json.dumps(total, indent=1))
    print("\n" + common.table(total, list(total[0])))
    common.usage_report(started, [reader, judge], cache)
    for row in rows:
        if "error" in row:
            print(f"ERROR {row['id']} {row['mode']}: {row['error']}")
    print(f"results: {run}")
    data = results.export_drm(args.run)
    data["meta"] = results.meta(
        suite="drm-mini",
        run=args.run,
        model=args.model,
        provider=args.provider or None,
        jev_model=results.JEV_MODEL,
        thresholds=common.DEFAULT_THRESHOLDS | args.thresholds | ({"context_top_k": args.top_k} if args.top_k else {}),
        command=results.command(),
        notes=results.DRM_NOTES,
    )
    print(f"result: {results.write(data)}")
    return 1 if any("error" in row for row in rows) else 0


if __name__ == "__main__":
    sys.exit(main())
