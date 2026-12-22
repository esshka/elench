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

The read modes use the MCP server (`elench_mcp.py`) with a task, so that the server
records what the agent reads. They are not in the default modes:

    elench-read-all               the agent reads the full memory before each conclusion
    elench-read-log               the agent makes search queries for each conclusion
    elench-read-log-missing-edge  the same queries, but the agent does not name the fact
                                  that changes, as in `elench-missing-edge`

`--mock` runs the engine modes with ideal mock models and makes no network call. It
measures the graph and the search, not the quality of a model.

`--estimate` prints an estimate of the calls of a run with empty caches, and makes no call.
"""

import argparse
import concurrent.futures
import functools
import importlib.util
import itertools
import json
import pathlib
import random
import sys
import tempfile
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import drm_gen  # noqa: E402
import drm_mock  # noqa: E402
import gdv_arms  # noqa: E402
import results  # noqa: E402

MODES = ("full", "rag", "elench", "elench-missing-edge", "elench-agent-manifest")
# The agent reads the memory with the tools of the MCP server, in a task.
READ_MODES = ("elench-read-all", "elench-read-log", "elench-read-log-missing-edge")
QUESTIONS = (("source", "source_question"), ("derived", "derived_question"))
# The kinds where the new value changes the answer about the last conclusion.
GAP_KINDS = ("update", "multi-update")
# The pairs of modes that a result file compares.
PAIRS = (("elench", "rag"), ("elench-agent-manifest", "rag"), ("elench", "elench-agent-manifest"),
         ("elench-read-log", "elench"), ("elench-read-log", "elench-read-all"), ("elench-read-log-missing-edge", "elench-missing-edge"),
         ("elench-read-log-missing-edge", "elench"))
# The numbers of one update that a row adds for all updates of its scenario.
COUNTS = ("supersedes_to_distractor", "supersedes_to_other_fact", "dirtied", "replaced", "kept", "unchanged", "rebuilds_distractors", "failed")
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


QUERY = (
    "You keep the memory of an assistant. You want to record a conclusion. Before you "
    "record it, you must read the items of the memory that it is made from. Write the "
    "search queries that find these items: one short query for each item, 4 at most. A "
    "query is about the subject of an item. Name the person or the thing in each query, for "
    "example `kitchen repair of Anna` and not `kitchen repair`."
)
QUERY_SCHEMA = {
    "type": "object",
    "properties": {"queries": {"type": "array", "items": {"type": "string"}}},
    "required": ["queries"],
    "additionalProperties": False,
}
MAX_QUERIES = 4


def mcp_server(engine):
    path = common.ROOT.parent / "crates" / "py-bridge" / "tools" / "elench_mcp.py"
    spec = importlib.util.spec_from_file_location("elench_mcp", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module.Server(engine)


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


def select(llm, items, conclusion, seed):
    """The names of the items that the model selects as the sources of a conclusion."""
    items = list(items)
    random.Random(seed).shuffle(items)
    listed = "\n".join(f"{number + 1}. {text}" for number, (_, text) in enumerate(items))
    reply = llm.chat(AGENT, f"Items:\n{listed}\n\nConclusion: {conclusion}", schema=SCHEMA)
    numbers = list(dict.fromkeys(json.loads(reply["text"])["depends_on"]))
    if not all(1 <= number <= len(items) for number in numbers):
        raise ValueError(f"the model selected {numbers} of {len(items)} items")
    return [items[number - 1][0] for number in numbers]


def agent_manifests(llm, scenario, groups):
    """The sources of each conclusion of the chain as the model selects them, as names.
    An empty selection is an error: the engine refuses a conclusion with no source."""
    facts, conclusions = session_one(scenario, groups)
    out = []
    for level, derived in enumerate(scenario["derived"]):
        items = facts + conclusions + [(f"d{number}", one["text"]) for number, one in enumerate(scenario["derived"][:level])]
        names = select(llm, items, derived["text"], f"{scenario['id']}/{level}")
        if not names:
            raise ValueError(f"the model selected [] of {len(items)} items for conclusion {level}")
        out.append(names)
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


def reading_agent(engine, scenario, groups, mode, llm, limit):
    """A function that adds one conclusion of the chain as an agent with the MCP server
    does: it reads in a task, then it records the conclusion. All conclusions are in one
    task, so a later conclusion also has the items that an earlier one read."""
    server, task = mcp_server(engine), scenario["id"]
    server.call_tool("elench_begin_task", {"task": task})
    seen = {}

    def add(level, derived, ids, now):
        names = {node: name for name, node in ids.items()}
        if mode == "elench-read-all":
            found = server.call_tool("elench_list_nodes", {"limit": 10**6, "task": task})["nodes"]
        else:
            reply = llm.chat(QUERY, f"Conclusion to record: {derived['text']}", schema=QUERY_SCHEMA)
            queries = [query for query in json.loads(reply["text"])["queries"] if query.strip()][:MAX_QUERIES]
            found = [item for query in queries for item in server.call_tool("elench_search", {"query": query, "limit": limit, "task": task})["items"]]
        seen.update((names[item["id"]], item["text"]) for item in found)
        if mode == "elench-read-log-missing-edge":
            cited = missing_edge(scenario)["derived"][level]["depends_on"]
        else:
            # The agent knows its own conclusions with no search. With all items, the
            # prompt is that of `elench-agent-manifest`, so its answer can be in the cache.
            facts, conclusions = session_one(scenario, groups)
            known = seen | {f"d{number}": one["text"] for number, one in enumerate(scenario["derived"][:level])}
            order = [name for name, _ in facts + conclusions] + [f"d{number}" for number in range(level)]
            seed = f"{task}/{level}" + ("" if mode == "elench-read-all" else "/read-log")
            cited = select(llm, [(name, known[name]) for name in order if name in known], derived["text"], seed)
        # With no selected item, the conclusion cites all items that the task read.
        arguments = {"text": derived["text"], "task": task, "cited_ids": [ids[name] for name in cited], "event_time": 1, "gen_time": now}
        return server.call_tool("elench_add_derived", arguments)["id"]

    return add


def build(engine, scenario, groups, manifests, add=None):
    """Session 1, then each update with its rebuild. `manifests` has the sources of each
    conclusion of the chain, as names. `add` adds a conclusion in a different way (see
    `reading_agent`). The result says what the engine did."""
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
        if add:
            ids[f"d{level}"] = add(level, derived, ids, next(clock))
        else:
            ids[f"d{level}"] = engine.add_derived(derived["text"], [ids[name] for name in manifests[level]], 1, next(clock))["id"]
    names = {node: name for name, node in ids.items()}
    sources = [sorted(names[node] for node in engine.get_node(ids[f"d{level}"])["manifest_ids"]) for level in range(len(scenario["derived"]))]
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
                # The rebuilds with no usable answer. The conclusion stays out of the context.
                "failed": len(rebuilt["failed"]),
                "rebuilds_distractors": sum(node not in chain for node in [*replaced, *rebuilt["kept"]]),
            }
        )
        stale |= chain & set(replaced)
        chain = {replaced.get(node, node) for node in chain}
        target = new["id"]
    return {"labels": labels, "stale": sorted(stale), "steps": steps, "sources": sources}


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


def run_scenario(scenario, groups, modes, llms, open_store, search_limit=15):
    """One row for each mode. `open_store(scenario, mode)` gives the engine of the mode
    and the path of the file that keeps the result of its build."""
    reader, judge, agent = llms
    rows = []
    for mode in modes:
        stored = missing_edge(scenario) if mode.endswith("missing-edge") else scenario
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
                    add = reading_agent(engine, scenario, groups, mode, agent, search_limit) if mode in READ_MODES else None
                    built = build(engine, scenario, groups, manifests, add)
                    built["build_seconds"] = time.monotonic() - started
                    done.write_text(json.dumps(built))
                steps = built["steps"]
                row["sources"] = common.mean([float(len(names)) for names in built["sources"]])
                if mode in READ_MODES:
                    row.update(manifest_scores(scenario, built["sources"]))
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
                # No conclusion of a control or cosmetic scenario changes its meaning, so
                # each of these calls has no use.
                "rebuild calls, control": sum(row.get("replaced", 0) + row.get("kept", 0) for row in control),
                "rebuild calls, all": sum(row.get("replaced", 0) + row.get("kept", 0) for row in done),
                "failed rebuilds": sum(row.get("failed", 0) for row in done),
                "sources of a conclusion": of(done, "sources"),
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
    pairs = sum(not mode.endswith("missing-edge") or one["kind"] in GAP_KINDS for one in scenarios for mode in modes)
    rebuilds = sum(one["depth"] * len(one["updates"]) if one["kind"] in GAP_KINDS else one["kind"] == "cosmetic" for one in scenarios)
    rebuilds *= sum(mode in ("elench", "elench-agent-manifest") for mode in modes)
    # The highest number: each conclusion reads the fact that changes.
    rebuilds += sum(one["depth"] * len(one["updates"]) for one in scenarios for mode in modes if mode in READ_MODES and (one["kind"] in GAP_KINDS or not mode.endswith("missing-edge")))
    depth = sum(one["depth"] for one in scenarios)
    # The two search modes have the same queries. `elench-read-all` selects from the same
    # items as `elench-agent-manifest`.
    agent = depth * bool({"elench-agent-manifest", "elench-read-all"} & set(modes))
    reads = depth * (any(mode.startswith("elench-read-log") for mode in modes) + ("elench-read-log" in modes))
    facts = sum(len(one["facts"]) + 2 * -(-max(distractors, 0) // 3) + len(one["updates"]) for one in scenarios)
    jev = any(mode.startswith("elench") for mode in modes)
    return {
        "reader and judge calls": 2 * (len(QUESTIONS) + (distractors > 0)) * pairs,
        "agent manifest calls": agent,
        "rebuild calls of System 2": rebuilds,
        # One request for each fact, and one for each rebuild (the early cutoff).
        "Jev requests": facts + rebuilds if jev else 0,
    } | ({"query and selection calls": reads} if reads else {})


def mock_run(scenarios, pool, modes, args):
    """The rows of a run with the ideal models of `drm_mock.py`, in a temporary folder."""
    import elench

    def one(folder, scenario):
        groups = drm_gen.distractors(scenario, args.distractors, pool)
        llm, _ = drm_mock.fake_llm(folder / f"{scenario['id']}.sqlite", scenario, groups)

        def opened(stored, mode):
            thresholds = {"context_top_k": args.top_k or 20} | ({} if mode.startswith("elench") else {"ingest_top_k": 0})
            store = folder / f"{scenario['id']}-{mode}.redb"
            return elench.Engine.with_mocks(str(store), drm_mock.tables(stored), thresholds), store.with_suffix(".json")

        return run_scenario(scenario, groups, modes, (llm, llm, llm), opened, args.search_limit)

    with tempfile.TemporaryDirectory() as folder, concurrent.futures.ThreadPoolExecutor(args.workers) as workers:
        return [row for rows in workers.map(functools.partial(one, pathlib.Path(folder)), scenarios) for row in rows]


# The numbers of a mock run that have a meaning: they do not come from the text of a model.
MOCK_COLUMNS = (
    "mode", "scenarios", "errors", "stale conclusion in context", "chain rebuilt", "reaches the change", "sources of a conclusion",
    "rebuild calls, all", "rebuild calls, cosmetic", "rebuild calls, control", "false invalidations",
)  # fmt: skip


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
    return common.make_engine(store, args.model, args.provider, thresholds, cache, rate, max_tokens=args.max_tokens, embed_model=args.embed_model), done


def main():
    parser = argparse.ArgumentParser(description="The generated suite for derived memories.")
    parser.add_argument("--file", default=str(common.ROOT / "drm_gen.jsonl"))
    parser.add_argument("--seed", type=int, default=0, help="make new scenarios and distractors with this seed, 0: the files in git")
    parser.add_argument("--kinds", default="", help="update, multi-update, cosmetic, control. Default: all")
    parser.add_argument("--limit", type=int, default=0, help="only the first scenarios of the file, 0: all")
    parser.add_argument("--modes", default=",".join(MODES))
    parser.add_argument("--model", default=common.DEFAULT_MODEL)
    parser.add_argument("--judge-model", default="", help="default: the same as --model")
    parser.add_argument("--provider", default="", help="one OpenRouter provider slug, such as alibaba")
    parser.add_argument("--distractors", type=int, default=42, help="extra facts and conclusions for each scenario")
    parser.add_argument("--top-k", type=int, default=5, help="facts and conclusions in one context, 0: the engine default")
    parser.add_argument("--thresholds", type=json.loads, default={}, help="JSON dict of engine thresholds")
    parser.add_argument("--search-limit", type=int, default=15, help="items of one search of the agent, in the modes with `read-log`")
    parser.add_argument("--mock", action="store_true", help="ideal mock models, no network call and no result file")
    parser.add_argument("--jev-rate", type=int, default=12, help="Jev requests in one second, for all workers together")
    parser.add_argument("--embed-model", default="", help="an embedding model of OpenRouter: the hybrid retrieval")
    parser.add_argument("--run", default="gen-pilot", help="the name of the folder in benchmarks/runs")
    parser.add_argument("--workers", type=int, default=4)
    parser.add_argument("--estimate", action="store_true", help="print the number of calls and stop")
    parser.add_argument("--agent-max-tokens", type=int, default=0, help="the token limit of an answer of the manifest model, 0: the value of --max-tokens")
    common.run_arguments(parser)
    args = parser.parse_args()
    started = time.monotonic()
    modes = [mode for mode in args.modes.split(",") if mode]
    unknown = set(modes) - set(MODES + READ_MODES)
    if unknown:
        parser.error(f"unknown modes: {sorted(unknown)}")
    kinds = [kind for kind in args.kinds.split(",") if kind]
    if args.seed:
        scenarios = [one for one in drm_gen.scenarios(args.seed) if not kinds or one["kind"] in kinds]
        pool = drm_gen.pool(args.seed)
    else:
        scenarios, pool = drm_gen.load(args.file, kinds), drm_gen.load(common.ROOT / "drm_gen_distractors.jsonl")
    scenarios = scenarios[: args.limit] if args.limit else scenarios
    print(f"{len(scenarios)} scenarios, modes {modes}, model {args.model}, provider {args.provider or 'any'}")
    if args.estimate:
        for name, count in estimate(scenarios, modes, args.distractors).items():
            print(f"{name}: {count}")
        return 0

    if args.mock:
        rows = mock_run(scenarios, pool, modes, args)
        print("\n" + common.table(summary(rows, modes), list(MOCK_COLUMNS)))
        for row in rows:
            if "error" in row:
                print(f"ERROR {row['id']} {row['mode']}: {row['error']}")
        return 1 if any("error" in row for row in rows) else 0

    run = common.RUNS / args.run
    llm = functools.partial(common.LLM, provider=args.provider, cache_path=args.cache_dir / "llm_cache.sqlite", max_tokens=args.max_tokens)
    reader, judge = llm(args.model), llm(args.judge_model or args.model)
    # `--max-tokens` is a part of each System 2 request of the engine, and thus of the key of
    # each stored rebuild. A limit for the manifest model only keeps those answers.
    agent = llm(args.model, max_tokens=args.agent_max_tokens or args.max_tokens)
    # A store is used again only for the same scenarios, models and thresholds.
    config = [args.model, args.provider, args.thresholds, common.DEFAULT_THRESHOLDS, scenarios, common.engine_build()] + [args.embed_model] * bool(args.embed_model)
    folder = run / "drm_stores" / common.digest(config + [args.distractors, args.top_k, args.search_limit, pool])[:12]
    folder.mkdir(parents=True, exist_ok=True)
    cache = common.api_cache(args.cache_dir)
    if args.embed_model:
        texts = {text for one in scenarios for _, text in sum(session_one(one, drm_gen.distractors(one, args.distractors, pool)), [])}
        texts |= {derived["text"] for one in scenarios for derived in one["derived"]} | {update["text"] for one in scenarios for update in one["updates"]}
        common.warm_vectors(sorted(texts), folder, args.model, args.provider, cache, args.embed_model)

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
                args.search_limit,
            )
            for scenario in scenarios
        ]
        for job in concurrent.futures.as_completed(jobs):
            rows += job.result()
    rows.sort(key=lambda row: (row["id"], (MODES + READ_MODES).index(row["mode"])))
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
