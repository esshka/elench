"""Runs the generated suite for derived memories. `drm_gen.py` makes the scenarios.

Session 1 gives facts and a chain of conclusions. Each later session gives one new value
of a fact, and the engine rebuilds its dirty conclusions after it. Then two questions:

    source   the new value of the fact that changed
    derived  the last conclusion of the chain

With distractors, a third question (`other`) is about the conclusion of a different
person, which no update changes. It shows the damage of a wrong edge from a new value of
the user to a fact of that person.

    python -I benchmarks/drm_gen_run.py --provider alibaba --limit 20 --run gen-pilot

The modes `full`, `rag`, `elench` and `elench-missing-edge` are the modes of
`drm_mini.py`. In `elench-agent-manifest`, the System 2 model selects the sources of each
conclusion of the chain from all items of session 1. The distractor conclusions keep the
sources of the generator.

`--estimate` prints an estimate of the calls of a run with empty caches, and makes no call.
"""

import argparse
import concurrent.futures
import functools
import itertools
import json
import pathlib
import random
import sys
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import drm_gen  # noqa: E402
import gdv_arms  # noqa: E402
import results  # noqa: E402

MODES = ("full", "rag", "elench", "elench-missing-edge", "elench-agent-manifest")
QUESTIONS = (("source", "source_question"), ("derived", "derived_question"))
# The kinds where the new value changes the answer about the last conclusion.
GAP_KINDS = ("update", "multi-update")
# The pairs of modes that a result file compares.
PAIRS = (("elench", "rag"), ("elench-agent-manifest", "rag"), ("elench", "elench-agent-manifest"))
# The numbers of one update that a row adds for all updates of its scenario.
COUNTS = ("supersedes_to_distractor", "supersedes_to_other_fact", "dirtied", "replaced", "kept", "unchanged", "rebuilds_distractors")
# The question about the conclusion of the first distractor group: a different person
# with the template of the scenario.
OTHER = "other"
# The numbers of the question about the last conclusion that have a table for each kind
# and depth, with the title of the table.
DEPTH_TABLES = {"correct": "correct", "stale_in_context": "stale conclusion in context", "update_in_context": "new value in context"}
NOTES = (
    "Each scenario has two questions, and with distractors a third one about a different person. "
    "`gold_retrieved`: the newest value is in the context. `stale`: an old conclusion of the chain is in the context."
)
AGENT = (
    "You keep the memory of an assistant. The memory stores each conclusion with the list "
    "of the items that the conclusion uses. When one of these items changes, the memory "
    "makes the conclusion again. You get the items of the memory and one new conclusion. "
    "Select each item that the conclusion uses directly. Do not select an item that the "
    "conclusion does not use."
)
SCHEMA = {
    "type": "object",
    "properties": {"depends_on": {"type": "array", "items": {"type": "integer"}}},
    "required": ["depends_on"],
    "additionalProperties": False,
}


def missing_edge(scenario):
    """The scenario with no edge from a conclusion to the fact that changes. `None` for a
    kind where the result is the result of `elench`."""
    if scenario["kind"] not in GAP_KINDS:
        return None
    derived = [dict(one, depends_on=[name for name in one["depends_on"] if name != scenario["changes"]]) for one in scenario["derived"]]
    return dict(scenario, derived=derived)


def session_one(scenario, groups):
    """The name and the text of each fact, and of each distractor conclusion."""
    facts = [(f"f{number}", text) for number, text in enumerate(scenario["facts"])]
    facts += [(f"g{group}f{number}", text) for group, one in enumerate(groups) for number, text in enumerate(one["facts"])]
    return facts, [(f"g{group}c", one["conclusion"]["text"]) for group, one in enumerate(groups)]


def full_context(scenario, groups):
    facts, conclusions = session_one(scenario, groups)
    lines = ["Session 1:"] + [f"- {text}" for _, text in facts]
    lines += [f"- Conclusion: {one['text']}" for one in scenario["derived"]]
    lines += [f"- Conclusion: {text}" for _, text in conclusions]
    for number, update in enumerate(scenario["updates"]):
        lines += ["", f"Session {number + 2}:", f"- {update['text']}"]
    return "\n".join(lines)


def agent_manifests(llm, scenario, groups):
    """The sources of each conclusion of the chain as the model selects them, as names.
    An empty selection is an error: the engine refuses a conclusion with no source."""
    facts, conclusions = session_one(scenario, groups)
    out = []
    for level, derived in enumerate(scenario["derived"]):
        items = facts + conclusions + [(f"d{number}", one["text"]) for number, one in enumerate(scenario["derived"][:level])]
        random.Random(f"{scenario['id']}/{level}").shuffle(items)
        listed = "\n".join(f"{number + 1}. {text}" for number, (_, text) in enumerate(items))
        reply = llm.chat(AGENT, f"Items:\n{listed}\n\nConclusion: {derived['text']}", schema=SCHEMA)
        numbers = list(dict.fromkeys(json.loads(reply["text"])["depends_on"]))
        if not numbers or not all(1 <= number <= len(items) for number in numbers):
            raise ValueError(f"the model selected {numbers} of {len(items)} items for conclusion {level}")
        out.append([items[number - 1][0] for number in numbers])
    return out


def manifest_scores(scenario, chosen):
    """The selection of the model against the sources of the generator. A source of a
    source is not a hit. `reaches_change`: the fact that changes is a source of the last
    conclusion, directly or through the conclusions before it."""
    gold = [set(one["depends_on"]) for one in scenario["derived"]]
    hits = sum(len(sources & set(names)) for sources, names in zip(gold, chosen))
    seen, pending = set(), [len(chosen) - 1]
    while pending:
        for name in chosen[pending.pop()]:
            if name not in seen and name[0] == "d":
                pending.append(int(name[1:]))
            seen.add(name)
    return {
        "manifest_recall": hits / sum(map(len, gold)),
        "manifest_precision": hits / sum(map(len, chosen)),
        "reaches_change": scenario["changes"] in seen,
    }


def build(engine, scenario, groups, manifests):
    """Session 1, then each update with its rebuild. `manifests` has the sources of each
    conclusion of the chain, as names. The result says what the engine did."""
    facts, _ = session_one(scenario, groups)
    clock = itertools.count(1)
    # One event time for a session: a fact supersedes only a fact of a different time.
    batch = [{"text": text, "source": "session-1", "event_time": 1} for _, text in facts]
    added = engine.ingest_batch(batch, next(clock))["facts"]
    ids = {name: fact["id"] for (name, _), fact in zip(facts, added)}
    for number, group in enumerate(groups):
        sources = [ids[f"g{number}{name}"] for name in group["conclusion"]["depends_on"]]
        ids[f"g{number}c"] = engine.add_derived(group["conclusion"]["text"], sources, 1, next(clock))["id"]
    for level, derived in enumerate(scenario["derived"]):
        ids[f"d{level}"] = engine.add_derived(derived["text"], [ids[name] for name in manifests[level]], 1, next(clock))["id"]
    labels = dict.fromkeys(ids.values(), "session 1")

    chain = {ids[f"d{level}"] for level in range(len(scenario["derived"]))}
    others = {node for name, node in ids.items() if name[0] == "g"}
    group_of = {ids[f"g{group}f{number}"]: group for group, one in enumerate(groups) for number in range(len(one["facts"]))}
    own = {ids[f"f{number}"] for number in range(len(scenario["facts"]))}
    target, stale, steps = ids[scenario["changes"]], set(), []
    for number, update in enumerate(scenario["updates"]):
        session = number + 2
        new = engine.ingest_fact(update["text"], f"session-{session}", session, next(clock))
        labels[new["id"]] = f"session {session}"
        rebuilt = engine.recompute_dirty(next(clock))
        superseded = [edge["to"] for edge in new["edges"] if edge["kind"] == "supersedes"]
        replaced = {pair["old"]: pair["new"] for pair in rebuilt["replaced"]}
        steps.append(
            {
                # The update must supersede the value before it. If not, nothing becomes dirty.
                "supersedes_found": target in superseded,
                "supersedes_to_distractor": sum(node in others for node in superseded),
                "superseded_groups": sorted({group_of[node] for node in superseded if node in group_of}),
                "supersedes_to_other_fact": sum(node in own and node != target for node in superseded),
                "dirtied": sum(node in chain for node in new["dirtied"]),
                "replaced": sum(node in chain for node in replaced),
                "kept": sum(node in chain for node in rebuilt["kept"]),
                "unchanged": sum(node in chain for node in rebuilt["unchanged"]),
                "rebuilds_distractors": sum(node not in chain for node in [*replaced, *rebuilt["kept"]]),
            }
        )
        stale |= chain & set(replaced)
        chain = {replaced.get(node, node) for node in chain}
        target = new["id"]
    return {"labels": labels, "stale": sorted(stale), "steps": steps}


def stale_texts(scenario):
    """Each text of a conclusion of the chain that is not its text after the last update."""
    final = scenario["updates"][-1]["derived"]
    old = [one["text"] for one in scenario["derived"]] + [text for update in scenario["updates"][:-1] for text in update["derived"]]
    return {text for text in old if text not in final}


def ask(engine, scenario, groups, built, asked, reader, judge):
    question, gold = asked["question"], asked["answer"]
    old = stale_texts(scenario)
    if engine:
        lock = engine.build_context_lock(question, question, None, 1000)
        context = common.render(lock, built["labels"])
        # A rebuilt conclusion has the words of the model, so its old version has an id only.
        stale = any(node["text"] in old or node["id"] in built["stale"] for node in lock["active_nodes"])
    else:
        context = full_context(scenario, groups)
        stale = any(text in context for text in old)
    answer = common.read(reader, context, question)
    return {
        "question": question,
        "gold": gold,
        "context": context,
        "answer": answer["text"],
        "provider": answer["provider"],
        "context_tokens": common.tokens(context),
        "update_in_context": scenario["updates"][-1]["text"] in context,
        "stale_in_context": stale,
        "correct": common.judge(judge, "knowledge-update", question, gold, answer["text"]),
    }


def run_scenario(scenario, groups, modes, llms, open_store):
    """One row for each mode. `open_store(scenario, mode)` gives the engine of the mode
    and the path of the file that keeps the result of its build."""
    reader, judge, agent = llms
    rows = []
    for mode in modes:
        stored = missing_edge(scenario) if mode == "elench-missing-edge" else scenario
        if stored is None:
            continue
        row = {key: scenario[key] for key in ("id", "kind", "template", "depth")} | {"mode": mode, "updates": len(scenario["updates"])}
        try:
            engine, built = None, None
            if mode != "full":
                manifests = [one["depends_on"] for one in stored["derived"]]
                if mode == "elench-agent-manifest":
                    manifests = agent_manifests(agent, scenario, groups)
                    row.update(manifest_scores(scenario, manifests), manifests=manifests)
                engine, done = open_store(scenario, mode)
                if done.exists():
                    built = json.loads(done.read_text())
                else:
                    started = time.monotonic()
                    built = build(engine, scenario, groups, manifests)
                    built["build_seconds"] = time.monotonic() - started
                    done.write_text(json.dumps(built))
                steps = built["steps"]
                row.update({name: sum(step[name] for step in steps) for name in COUNTS})
                row.update(supersedes_found=all(step["supersedes_found"] for step in steps), build_seconds=built["build_seconds"])
            for name, key in QUESTIONS:
                row[name] = ask(engine, scenario, groups, built, scenario[key], reader, judge)
            if groups and groups[0]["template"] == scenario["template"]:
                row[OTHER] = ask(engine, scenario, groups, built, groups[0]["question"], reader, judge)
                # The conclusion of the person has its first text, so no rebuild changed it.
                row[OTHER]["intact"] = groups[0]["conclusion"]["text"] in row[OTHER]["context"]
                # A new value of the user superseded a fact of the person.
                row["other_hit"] = any(0 in step["superseded_groups"] for step in built["steps"]) if built else False
        except Exception as error:  # noqa: BLE001 - one bad scenario must not stop the run
            row["error"] = f"{type(error).__name__}: {error}"
        rows.append(row)
    return rows


def summary(rows, modes):
    lines = []
    for mode in modes:
        done = [row for row in rows if row["mode"] == mode and "error" not in row]
        gap = [row for row in done if row["kind"] in GAP_KINDS]
        cosmetic = [row for row in done if row["kind"] == "cosmetic"]
        control = [row for row in done if row["kind"] == "control"]
        share = lambda group, name, field="correct": common.mean([float(row[name][field]) for row in group])  # noqa: E731
        of = lambda group, name: common.mean([float(row[name]) for row in group if name in row])  # noqa: E731
        lines.append(
            {
                "mode": mode,
                "scenarios": len(done),
                "errors": sum(1 for row in rows if row["mode"] == mode and "error" in row),
                "source": share(done, "source"),
                "derived, update": share(gap, "derived"),
                "derived, cosmetic": share(cosmetic, "derived"),
                "derived, control": share(control, "derived"),
                # For the question about the last conclusion, in the kinds of `GAP_KINDS`.
                "stale conclusion in context": share(gap, "derived", "stale_in_context"),
                "new value in context": share(gap, "derived", "update_in_context"),
                # The solver adds each source of a conclusion, so a context can have
                # more than `--top-k` lines.
                "context tokens, derived update": share(gap, "derived", "context_tokens"),
                "supersedes found": of(done, "supersedes_found"),
                "wrong supersedes": sum(row.get("supersedes_to_distractor", 0) + row.get("supersedes_to_other_fact", 0) for row in done),
                # Each conclusion of the chain got a new text after each update.
                "chain rebuilt": common.mean([float(row["replaced"] == row["depth"] * row["updates"]) for row in gap if "replaced" in row]),
                # A control scenario where a conclusion of the chain became dirty.
                "false invalidations": sum(row.get("dirtied", 0) > 0 for row in control),
                "rebuild calls, cosmetic": sum(row.get("replaced", 0) + row.get("kept", 0) for row in cosmetic),
                "calls saved, cosmetic": sum(row.get("unchanged", 0) for row in cosmetic),
                "rebuild calls, distractors": sum(row.get("rebuilds_distractors", 0) for row in done),
                # The question about a different person, with and without a wrong edge
                # from a new value of the user to a fact of that person.
                "other person": share([row for row in done if OTHER in row], OTHER),
                "wrong edge to the person": sum(row.get("other_hit", False) for row in done),
                "other person, wrong edge": share([row for row in done if row.get("other_hit")], OTHER),
                "other person, no wrong edge": share([row for row in done if OTHER in row and not row["other_hit"]], OTHER),
                "manifest recall": of(done, "manifest_recall"),
                "manifest precision": of(done, "manifest_precision"),
                "reaches the change": of(gap, "reaches_change"),
                "context tokens": common.mean([row[name]["context_tokens"] for row in done for name, _ in QUESTIONS]),
                "build s": common.mean([row.get("build_seconds") for row in done]),
            }
        )
    return lines


def cells(rows, modes, field="correct"):
    """For each kind and depth, the scenarios where `field` of the question about the
    last conclusion is true."""
    kinds = [name for name, _, _ in drm_gen.KINDS]
    out = []
    for kind, depth in sorted({(row["kind"], row["depth"]) for row in rows}, key=lambda cell: (kinds.index(cell[0]), cell[1])):
        line = {"kind": kind, "depth": depth}
        for mode in modes:
            group = [row for row in rows if (row["mode"], row["kind"], row["depth"]) == (mode, kind, depth) and "error" not in row]
            line[mode] = f"{sum(row['derived'][field] for row in group)} of {len(group)}" if group else None
        out.append(line)
    return out


def depth_tables(rows, modes):
    return {title: cells(rows, modes, field) for field, title in DEPTH_TABLES.items()}


def comparisons(rows):
    """For each pair of modes, the paired difference of the correct answers about the
    last conclusion, for the scenarios of `GAP_KINDS` that the two modes have."""
    scores = {}
    for row in rows:
        if row["kind"] in GAP_KINDS and "error" not in row:
            scores.setdefault(row["mode"], {})[row["id"]] = float(row["derived"]["correct"])
    out = {}
    for first, second in PAIRS:
        ids = sorted(set(scores.get(first, {})) & set(scores.get(second, {})))
        if len(ids) > 1:
            out[f"{first} minus {second}"] = gdv_arms.paired([scores[first][one] for one in ids], [scores[second][one] for one in ids])
    return out


def result(rows, total, by_depth, meta):
    """The result file of `results.py`. A mode that does not use a scenario has `None`
    for its questions."""
    names = [name for name, _ in QUESTIONS] + [OTHER] * any(OTHER in row for row in rows)
    ids = sorted({f"{row['id']}/{name}" for row in rows for name in names})
    arms, columns = {}, {}
    for line in total:
        mode = line["mode"]
        of_mode = [row for row in rows if row["mode"] == mode]
        answers = {f"{row['id']}/{name}": row[name] for row in of_mode if "error" not in row for name in names}
        extra = {key: value for key, value in line.items() if key not in ("mode", "errors", "context tokens", "build s")}
        extra["by kind and depth"] = {title: {f"{cell['kind']}/{cell['depth']}": cell[mode] for cell in lines} for title, lines in by_depth.items()}
        arms[mode] = results.arm(
            correct=sum(answer["correct"] for answer in answers.values()),
            total=len(names) * len(of_mode),
            context_tokens=line["context tokens"],
            gold_retrieved=sum(answer["update_in_context"] for answer in answers.values()),
            build_seconds=line["build s"],
            errors=line["errors"],
            extra=extra,
        )
        column = lambda field: [answers[qid][field] if qid in answers else None for qid in ids]  # noqa: E731
        columns[mode] = {
            "correct": column("correct"),
            "gold_retrieved": column("update_in_context"),
            "stale": column("stale_in_context"),
            "tokens": column("context_tokens"),
            "turns": [None] * len(ids),
        }
    return {"meta": meta, "arms": arms, "per_question": {"ids": ids, "arms": columns}, "comparisons": comparisons(rows)}


def estimate(scenarios, modes, distractors):
    """An estimate of the calls of a run with empty caches. The modes of the engine with
    Jev have the same facts, so they pay for the Jev requests one time. A wrong edge to
    a distractor adds rebuild calls that the estimate does not have."""
    pairs = sum(mode != "elench-missing-edge" or one["kind"] in GAP_KINDS for one in scenarios for mode in modes)
    rebuilds = sum(one["depth"] * len(one["updates"]) if one["kind"] in GAP_KINDS else one["kind"] == "cosmetic" for one in scenarios)
    rebuilds *= sum(mode in ("elench", "elench-agent-manifest") for mode in modes)
    facts = sum(len(one["facts"]) + 2 * -(-max(distractors, 0) // 3) + len(one["updates"]) for one in scenarios)
    jev = any(mode.startswith("elench") for mode in modes)
    return {
        "reader and judge calls": 2 * (len(QUESTIONS) + (distractors > 0)) * pairs,
        "agent manifest calls": sum(one["depth"] for one in scenarios) if "elench-agent-manifest" in modes else 0,
        "rebuild calls of System 2": rebuilds,
        # One request for each fact, and one for each rebuild (the early cutoff).
        "Jev requests": facts + rebuilds if jev else 0,
    }


def open_store(args, folder, cache, scenario, mode):
    thresholds = dict(common.DEFAULT_THRESHOLDS, **args.thresholds)
    if args.top_k:
        thresholds["context_top_k"] = args.top_k
    if not mode.startswith("elench"):
        thresholds["ingest_top_k"] = 0
    store = folder / f"{scenario['id']}-{mode}.redb"
    done = store.with_suffix(".json")
    if not done.exists():
        store.unlink(missing_ok=True)
    rate = max(1, args.jev_rate // args.workers)
    return common.make_engine(store, args.model, args.provider, thresholds, cache, rate, max_tokens=args.max_tokens), done


def main():
    parser = argparse.ArgumentParser(description="The generated suite for derived memories.")
    parser.add_argument("--file", default=str(common.ROOT / "drm_gen.jsonl"))
    parser.add_argument("--kinds", default="", help="update, multi-update, cosmetic, control. Default: all")
    parser.add_argument("--limit", type=int, default=0, help="only the first scenarios of the file, 0: all")
    parser.add_argument("--modes", default=",".join(MODES))
    parser.add_argument("--model", default=common.DEFAULT_MODEL)
    parser.add_argument("--judge-model", default="", help="default: the same as --model")
    parser.add_argument("--provider", default="", help="one OpenRouter provider slug, such as alibaba")
    parser.add_argument("--distractors", type=int, default=42, help="extra facts and conclusions for each scenario")
    parser.add_argument("--top-k", type=int, default=5, help="facts and conclusions in one context, 0: the engine default")
    parser.add_argument("--thresholds", type=json.loads, default={}, help="JSON dict of engine thresholds")
    parser.add_argument("--jev-rate", type=int, default=12, help="Jev requests in one second, for all workers together")
    parser.add_argument("--run", default="gen-pilot", help="the name of the folder in benchmarks/runs")
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--estimate", action="store_true", help="print the number of calls and stop")
    parser.add_argument("--agent-max-tokens", type=int, default=0, help="the token limit of an answer of the manifest model, 0: the value of --max-tokens")
    common.run_arguments(parser)
    args = parser.parse_args()
    started = time.monotonic()
    modes = [mode for mode in args.modes.split(",") if mode]
    unknown = set(modes) - set(MODES)
    if unknown:
        parser.error(f"unknown modes: {sorted(unknown)}")
    scenarios = drm_gen.load(args.file, [kind for kind in args.kinds.split(",") if kind])
    scenarios = scenarios[: args.limit] if args.limit else scenarios
    print(f"{len(scenarios)} scenarios, modes {modes}, model {args.model}, provider {args.provider or 'any'}")
    if args.estimate:
        for name, count in estimate(scenarios, modes, args.distractors).items():
            print(f"{name}: {count}")
        return 0

    run = common.RUNS / args.run
    llm = functools.partial(common.LLM, provider=args.provider, cache_path=args.cache_dir / "llm_cache.sqlite", max_tokens=args.max_tokens)
    reader, judge = llm(args.model), llm(args.judge_model or args.model)
    # `--max-tokens` is a part of each System 2 request of the engine, and thus of the key of
    # each stored rebuild. A limit for the manifest model only keeps those answers.
    agent = llm(args.model, max_tokens=args.agent_max_tokens or args.max_tokens)
    pool = drm_gen.load(common.ROOT / "drm_gen_distractors.jsonl")
    # A store is used again only for the same scenarios, models and thresholds.
    config = [args.model, args.provider, args.thresholds, common.DEFAULT_THRESHOLDS, scenarios, common.engine_build()]
    folder = run / "drm_stores" / common.digest(config + [args.distractors, args.top_k, pool])[:12]
    folder.mkdir(parents=True, exist_ok=True)
    cache = common.api_cache(args.cache_dir)

    rows = []
    with concurrent.futures.ThreadPoolExecutor(args.workers) as workers:
        jobs = [
            workers.submit(
                run_scenario,
                scenario,
                drm_gen.distractors(scenario, args.distractors, pool),
                modes,
                (reader, judge, agent),
                functools.partial(open_store, args, folder, cache),
            )
            for scenario in scenarios
        ]
        for job in concurrent.futures.as_completed(jobs):
            rows += job.result()
    rows.sort(key=lambda row: (row["id"], MODES.index(row["mode"])))
    (run / "drm_gen_items.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))

    total, by_depth = summary(rows, modes), depth_tables(rows, modes)
    (run / "drm_gen_summary.json").write_text(json.dumps({"modes": total, "by kind and depth": by_depth}, indent=1))
    print("\n" + common.table(total, list(total[0])))
    for title, lines in by_depth.items():
        print(f"\nThe last conclusion, {title}:\n" + common.table(lines, list(lines[0])))
    common.usage_report(started, [reader, judge, agent], cache)
    for name, line in comparisons(rows).items():
        print(f"{name}: {line['mean']:+.3f}, 95 % interval {line['interval_95']}, {line['higher']} higher, {line['lower']} lower, {line['inputs']} scenarios")
    for row in rows:
        if "error" in row:
            print(f"ERROR {row['id']} {row['mode']}: {row['error']}")
    print(f"results: {run}")
    meta = results.meta(
        suite="drm-gen",
        run=args.run,
        model=args.model,
        provider=args.provider or None,
        jev_model=results.JEV_MODEL,
        thresholds=common.DEFAULT_THRESHOLDS | args.thresholds | ({"context_top_k": args.top_k} if args.top_k else {}),
        command=results.command(),
        notes=NOTES,
    )
    print(f"result: {results.write(result(rows, total, by_depth, meta))}")
    return 1 if any("error" in row for row in rows) else 0


if __name__ == "__main__":
    sys.exit(main())
