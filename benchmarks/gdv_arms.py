"""The rule evolution of the engine on GDVBench: `no-rules` against `elench`.

The agent of `gdv.py` is the task runner of the engine. The engine gives it the rules of
the playbook as the context, measures each playbook with the mean of 3 runs, and keeps
the edits of the curator (System 2) only with a gain of 0.10 or more.

    python -I benchmarks/gdv_arms.py train --arm elench --provider alibaba --reasoning none --run gdv-arms
    python -I benchmarks/gdv_arms.py eval --arm no-rules --split dev --provider alibaba --reasoning none --run gdv-arms
    python -I benchmarks/gdv_arms.py eval --arm elench --split dev --provider alibaba --reasoning none --run gdv-arms
    python -I benchmarks/gdv_arms.py compare --split dev --run gdv-arms

The arms:

    no-rules    no training: the context has no rule
    elench      the gate (3 runs for a score, a minimum gain) and the leave-out probes
    ace-style   each set of edits that can be applied stays (no gate), and no rule gets a
                value. This is the engine with the gate off, not ACE itself
"""

import argparse
import collections
import concurrent.futures
import json
import pathlib
import queue
import shutil
import sys
import tempfile
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import gdv  # noqa: E402
import gdv_docs  # noqa: E402
import results  # noqa: E402

# `eval_runs` and `min_gain`: two runs of this agent with an equal prompt give a
# different score for 8 of 20 inputs, so one run cannot tell an edit that helps from an
# edit with no effect. Each rule is in each context (`rule_routing_threshold` 0): the
# rules are about the procedure, and the text of an input (a gene, a disease, a paper
# id) gives Jev nothing to route them with. The bandit values are those of the RACE code.
THRESHOLDS = {
    "eval_runs": 3,
    "min_gain": 0.10,
    "rollout_branches": 2,
    "curator_tries": 2,
    "rule_routing_threshold": 0.0,
    "ucb_beta": 0.2,
    "ema_alpha": 0.2,
}
ARMS = {"no-rules": {}, "elench": {}, "ace-style": {"gate_edits": False, "probe_rules": False}}
# The pairs of arms of `compare`: the first minus the second.
PAIRS = (("elench", "no-rules"), ("elench", "ace-style"), ("ace-style", "no-rules"))
# The temperature of a sample run in the RACE code.
SAMPLE_TEMPERATURE = 1.0
# The part of an explanation of the curators that the curator of the rules gets.
GOAL_CHARS = 400


def goal(item):
    """What a good run gets to: the entries of the ClinGen curators. The curator of the
    rules and the step scores of Jev get it. The agent does not."""
    lines = [
        f"{number}. [{gdv.category(entry['Experimental_Category'])}] {entry['Explanation'][:GOAL_CHARS]}"
        for number, entry in enumerate(item["entries"], start=1)
    ]
    return (
        # Without this label, the curator of the rules wrote each rule as if the agent
        # had these entries in its task ("when the task provides an evidence entry").
        "This is a reference for the writer of the rules only. The agent never gets it: the agent gets "
        "only the gene, the disease, the mode of inheritance and the paper, and it must find the "
        "evidence in the paper. A rule must be useful for an agent that does not know these entries.\n"
        "The expert curators scored these evidence entries for this paper, and no other entry:\n"
        + "\n".join(lines)
        + "\nThe score of an answer is the Jaccard of its categories with these entries. It is lower for an "
        "entry of the answer with a category that no curator entry has, and for a curator entry that the "
        "answer does not have."
    )


def categories(answer):
    return [gdv.category(entry.get("Experimental Category", "")) for entry in gdv.entries_of(answer) or []]


def evaluator(item):
    gold = [gdv.category(entry["Experimental_Category"]) for entry in item["entries"]]
    return lambda answer, _steps: gdv.score(categories(answer), gold)["jaccard"]


def runner_version(args):
    """Each thing that can change a run of the agent: the runs go into the cache of the
    engine with this text."""
    prompt = [gdv.SYSTEM, gdv.FINAL_TURN, gdv.NO_SEARCH, gdv.NO_TAG, gdv.NO_LIST, gdv.STOP, gdv.PASSAGE_CHARS]
    tools = [gdv_docs.TOP_K, gdv_docs.SCAN_CHARS, SAMPLE_TEMPERATURE]
    setting = f"{args.model}+{args.provider}+reasoning:{args.reasoning or 'default'}+turns:{args.max_turns}+tokens:{args.max_tokens}"
    return f"gdv-agent-1+{setting}+{common.digest(prompt + tools)[:12]}"


def make_runner(llm, entries, max_turns):
    """The agent as the runner of the engine. `entries` gives the paper and the full
    task text for the query text of an input. An error of a model call goes to the
    engine as an error: the engine keeps each run that the runner gives."""

    def runner(context, task, decoding, prefix):
        entry = entries[task]
        # The number of a run is its seed: a run of its own for the provider and for
        # the cache of the model calls.
        sampling = (SAMPLE_TEMPERATURE, 1000 + decoding["number"]) if decoding["sample"] else (0, decoding["number"])
        run = gdv.agent(llm, entry["paper"], context, entry["text"], sampling, prefix, max_turns)
        steps = [{"text": step["text"], "state": step["state"]} for step in run["steps"]]
        return {"steps": steps, "answer": run["answer"] or ""}

    return runner


def load(keys):
    """The inputs of the train and the validation file, and for each key of `keys` the
    paper and the task text under the query text of the input."""
    items = gdv_docs.inputs("train") | gdv_docs.inputs("validation") | gdv_docs.inputs("test")
    ids = gdv_docs.pmcids(sorted({items[key]["pmid"] for key in keys}))
    entries = {}
    for key in keys:
        item = items[key]
        sop = (gdv_docs.DATA / "sop" / f"{item['sop']}.md").read_text()
        entry = {"paper": gdv_docs.blocks(gdv_docs.xml_of(item["pmid"], ids[item["pmid"]])), "text": gdv.task_text(item, sop)}
        if entries.setdefault(gdv.query(item), entry) is not entry:
            raise SystemExit(f"two inputs have the query text of {key}")
    return items, entries


def playbook(engine):
    keys = ("text", "trials", "mean", "lcb", "token_cost")
    return sorted(({key: rule[key] for key in keys} for rule in engine.rules()), key=lambda rule: rule["text"])


def train(engine, items, keys, runner, version, stop=lambda: False):
    """One evolution step for each train input, in the order of the keys. The training
    ends before a step if `stop` is true: a limit on the cost."""
    out = []
    for step, key in enumerate(keys):
        if stop():
            print(f"  the training stops before step {step + 1}: the limit of model calls", flush=True)
            break
        item = items[key]
        line = {"id": key, "step": step + 1}
        started = time.monotonic()
        try:
            report = engine.evolve_rules_step(
                gdv.query(item), goal(item), evaluator(item), step + 2, runner=runner, runner_version=version
            )
            line.update({name: report[name] for name in ("v_pre", "probe", "outcome", "tries", "edits", "evidence")})
        except RuntimeError as error:
            line["error"] = str(error)
        rules = engine.rules()
        line.update(rules=len(rules), playbook_tokens=sum(rule["token_cost"] for rule in rules), seconds=round(time.monotonic() - started, 1))
        out.append(line)
        status = line.get("outcome", {}).get("status", "error")
        print(f"  {step + 1}/{len(keys)} v_pre {line.get('v_pre', 0):.2f} {status}, {line['rules']} rules, {line['seconds']} s", flush=True)
    return out


def evaluate(engines, items, keys, runner, version):
    """One deterministic run for each input, with the context that the engine serves.
    An engine does one call at a time, so each worker takes one engine of `engines`:
    they are on copies of one store. A run with an error has the score 0."""
    free = queue.SimpleQueue()
    for engine in engines:
        free.put(engine)

    def one(key):
        item = items[key]
        gold = [gdv.category(entry["Experimental_Category"]) for entry in item["entries"]]
        line = {"id": key, "gold": gold}
        engine = free.get()
        try:
            run = engine.run_task(gdv.query(item), runner=runner, runner_version=version)
            predicted = categories(run["answer"])
            nodes = run["lock"]["active_nodes"]
            line.update(
                predicted=predicted,
                valid=gdv.entries_of(run["answer"]) is not None,
                turns=len(run["steps"]) + 1,
                searches=run["steps"],
                rule_tokens=sum(common.tokens(node["text"]) for node in nodes if node["kind"] == "rule"),
                **gdv.score(predicted, gold),
            )
        except RuntimeError as error:
            line.update(gdv.score([], gold), error=str(error))
        finally:
            free.put(engine)
        return line

    out = []
    with concurrent.futures.ThreadPoolExecutor(len(engines)) as pool:
        for line in pool.map(one, keys):
            out.append(line)
            print(f"  {len(out)}/{len(keys)} jaccard {line['jaccard']:.2f}{' error' if 'error' in line else ''}", flush=True)
    return out


def meta(args, split):
    return results.meta(
        suite="gdvbench",
        run=args.run,
        split=split,
        model=args.model,
        provider=args.provider or None,
        jev_model=results.JEV_MODEL,
        thresholds={
            args.arm: thresholds(args)
            | {"max_turns": args.max_turns, "reasoning": args.reasoning or None, "max_tokens": args.max_tokens}
            | ({} if args.curator_reasoning is None else {"curator_reasoning": args.curator_reasoning or "default"})
            | ({} if args.curator_max_tokens is None else {"curator_max_tokens": args.curator_max_tokens})
        },
        command=results.command(),
        notes="Text only, from the PMC XML. `accuracy` is the mean Jaccard, and `correct` counts the inputs with Jaccard 1.",
    )


def usage_extra(usage):
    return {"usage": usage["llm"], "system2_usage": usage.get("system2"), "engine_cache": usage.get("engine"), "wall_seconds": usage["wall_seconds"]}


def train_result(args, lines, rules, usage):
    """The training as a result file: the steps as the trajectory, and the playbook."""
    outcomes = collections.Counter(line.get("outcome", {}).get("status", "error") for line in lines)
    arm = results.arm(
        total=len(lines),
        correct=sum(line.get("v_pre") == 1 for line in lines),
        accuracy=common.mean([line.get("v_pre") for line in lines]),
        playbook_tokens=sum(rule["token_cost"] for rule in rules),
        rules=len(rules),
        llm_calls=usage["llm"]["calls"],
        errors=outcomes["error"],
        extra={"outcomes": dict(outcomes), "seconds_for_one_step": common.mean([line["seconds"] for line in lines])} | usage_extra(usage),
    )
    trajectory = [
        {
            "step": line["step"],
            "v_pre": line.get("v_pre"),
            "outcome": line.get("outcome", {}).get("status", "error"),
            "rules": line["rules"],
            "playbook_tokens": line["playbook_tokens"],
            "val_accuracy": None,
        }
        for line in lines
    ]
    columns = {
        "correct": [line.get("v_pre") == 1 for line in lines],
        "gold_retrieved": [None] * len(lines),
        "tokens": [None] * len(lines),
        "turns": [None] * len(lines),
        "jaccard": [line.get("v_pre") for line in lines],
    }
    return {
        "meta": meta(args, args.split),
        "arms": {args.arm: arm},
        "trajectory": {args.arm: trajectory},
        "per_question": {"ids": [line["id"] for line in lines], "arms": {args.arm: columns}},
        "playbooks": {args.arm: rules},
    }


def eval_result(args, lines, rules, usage):
    done = [line for line in lines if "error" not in line]
    tp, fp, fn = (sum(line[name] for line in lines) for name in ("tp", "fp", "fn"))
    arm = results.arm(
        correct=sum(line["jaccard"] == 1 for line in lines),
        total=len(lines),
        accuracy=common.mean([line["jaccard"] for line in lines]),
        context_tokens=common.mean([line["rule_tokens"] for line in done]),
        playbook_tokens=sum(rule["token_cost"] for rule in rules),
        rules=len(rules),
        turns_mean=common.mean([line["turns"] for line in done]),
        llm_calls=usage["llm"]["calls"],
        errors=len(lines) - len(done),
        extra={
            "precision": tp / (tp + fp) if tp + fp else None,
            "recall": tp / (tp + fn) if tp + fn else None,
            "tp": tp,
            "fp": fp,
            "fn": fn,
            "empty_lists": sum(line["valid"] and not line["predicted"] for line in done),
            "inputs_with_no_valid_answer": sum(not line["valid"] for line in done),
            "entries_for_one_answer": common.mean([len(line["predicted"]) for line in done]),
        }
        | usage_extra(usage),
    )
    columns = {
        "correct": [line["jaccard"] == 1 for line in lines],
        "gold_retrieved": [None] * len(lines),
        "tokens": [line.get("rule_tokens") for line in lines],
        "turns": [line.get("turns") for line in lines],
        "jaccard": [round(line["jaccard"], 4) for line in lines],
        "tp": [line["tp"] for line in lines],
        "fp": [line["fp"] for line in lines],
        "fn": [line["fn"] for line in lines],
    }
    return {
        "meta": meta(args, args.split),
        "arms": {args.arm: arm},
        "per_question": {"ids": [line["id"] for line in lines], "arms": {args.arm: columns}},
        "playbooks": {args.arm: rules},
    }


def thresholds(args):
    return THRESHOLDS | ARMS[args.arm] | args.thresholds


def paired(first, second):
    """The paired difference of two lists of scores: the mean of first minus second,
    with its 95 % interval from the standard deviation of the differences."""
    differences = [a - b for a, b in zip(first, second, strict=True)]
    mean = sum(differences) / len(differences)
    deviation = (sum((value - mean) ** 2 for value in differences) / (len(differences) - 1)) ** 0.5
    half = 1.96 * deviation / len(differences) ** 0.5
    return {
        "inputs": len(differences),
        "mean": round(mean, 4),
        "standard_deviation": round(deviation, 4),
        "interval_95": [round(mean - half, 4), round(mean + half, 4)],
        "higher": sum(value > 0 for value in differences),
        "lower": sum(value < 0 for value in differences),
        "equal": sum(value == 0 for value in differences),
    }


def compare(path):
    """Adds `comparisons` to a result file of `eval`: the paired difference of the
    Jaccard for each pair of arms that the file has."""
    data = json.loads(path.read_text())
    scores = {name: columns["jaccard"] for name, columns in data["per_question"]["arms"].items()}
    data["comparisons"] = {f"{a} minus {b}": paired(scores[a], scores[b]) for a, b in PAIRS if a in scores and b in scores}
    path.write_text(results.dumps(data))
    return data["comparisons"]


def engine_at(store, args, jev_rate=None):
    curator = args.reasoning if args.curator_reasoning is None else args.curator_reasoning.replace("default", "")
    # A curator with reasoning needs a higher limit than the agent: with 4096 tokens,
    # 2 of 3 steps of a probe had no answer.
    limit = args.max_tokens if args.curator_max_tokens is None else args.curator_max_tokens
    return common.make_engine(store, args.model, args.provider, thresholds(args), args.cache, jev_rate, curator, limit)


def main():
    parser = argparse.ArgumentParser(description="The rule evolution on GDVBench.")
    parser.add_argument("command", choices=["train", "eval", "compare"])
    parser.add_argument("--arm", default="elench", choices=sorted(ARMS))
    parser.add_argument("--split", default="", help="a set of gdv_split.json. Default: train for `train`, dev for `eval`")
    parser.add_argument("--limit", type=int, default=0, help="only the first inputs of the set, 0: all")
    parser.add_argument("--model", default=common.DEFAULT_MODEL)
    parser.add_argument("--provider", default="", help="one OpenRouter provider slug, such as alibaba")
    parser.add_argument("--reasoning", default="", help="the reasoning effort of the agent: `none` is no reasoning")
    parser.add_argument(
        "--curator-reasoning",
        default=None,
        help="the reasoning effort of System 2, which writes the rules: `none`, an effort, or `default` for the default of the model. Without it: as the agent",
    )
    parser.add_argument("--curator-max-tokens", type=int, default=None, help="the token limit of one System 2 answer. Without it: --max-tokens")
    parser.add_argument("--max-turns", type=int, default=gdv.MAX_TURNS)
    parser.add_argument("--workers", type=int, default=8, help="eval: the number of engines, each on a copy of the store")
    parser.add_argument("--thresholds", type=json.loads, default={}, help="JSON dict of engine thresholds")
    parser.add_argument("--max-calls", type=int, default=0, help="train: no new step after this number of new model calls, 0: no limit")
    parser.add_argument("--run", default="gdv-arms", help="the name of the folder in benchmarks/runs")
    common.run_arguments(parser)
    args = parser.parse_args()
    started = time.monotonic()
    args.split = args.split or {"train": "train", "eval": "dev", "compare": "dev"}[args.command]
    if args.command == "compare":
        lines = [{"pair": pair} | numbers for pair, numbers in compare(results.RESULTS / f"gdvbench-{args.run}-{args.split}.json").items()]
        print(common.table(lines, list(lines[0])))
        return 0

    keys = json.loads(gdv.SPLIT.read_text())[args.split]
    keys = keys[: args.limit] if args.limit else keys
    items, entries = load(keys)
    run = common.RUNS / args.run
    run.mkdir(parents=True, exist_ok=True)
    args.cache = common.api_cache(args.cache_dir)
    llm = common.LLM(args.model, args.provider, args.cache_dir / "llm_cache.sqlite", reasoning=args.reasoning, max_tokens=args.max_tokens)
    runner, version = make_runner(llm, entries, args.max_turns), runner_version(args)
    store = run / f"{args.arm}.redb"

    if args.command == "train":
        if args.arm == "no-rules":
            parser.error("the arm no-rules has no training")
        # A training starts from a store with no rule, so a second run gives the same
        # playbook from the caches.
        store.unlink(missing_ok=True)
        with engine_at(store, args) as engine:
            over = lambda: bool(args.max_calls) and llm.usage["new"]["calls"] > args.max_calls  # noqa: E731
            lines = train(engine, items, keys, runner, version, over)
            rules = playbook(engine)
            usage = common.usage_report(started, [llm], args.cache, [engine])
        (run / f"train_{args.arm}.jsonl").write_text("".join(json.dumps(line) + "\n" for line in lines))
        data = train_result(args, lines, rules, usage)
        columns = ["steps", "accepted", "ungated", "not_better", "no_edit", "invalid", "error", "rules"]
        print(common.table([{"steps": len(lines)} | data["arms"][args.arm]["extra"]["outcomes"] | {"rules": len(rules)}], columns))
        # A second arm of the same train inputs goes into the same file.
        print(f"result: {results.write(data, merge=True)}")
        return 0

    if args.arm != "no-rules" and not store.exists():
        parser.error(f"the arm {args.arm} has no trained store in {run}: run `train` first")
    with engine_at(store, args) as engine:
        rules = playbook(engine)
    with tempfile.TemporaryDirectory(dir=run) as folder:
        copies = [pathlib.Path(folder) / f"{number}.redb" for number in range(args.workers)]
        for copy in copies:
            shutil.copy(store, copy)
        engines = [engine_at(copy, args, max(1, 12 // args.workers)) for copy in copies]
        lines = evaluate(engines, items, keys, runner, version)
        usage = common.usage_report(started, [llm], args.cache, engines)
        for engine in engines:
            engine.close()
    (run / f"eval_{args.arm}_{args.split}.jsonl").write_text("".join(json.dumps(line) + "\n" for line in lines))
    data = eval_result(args, lines, rules, usage)
    arm = data["arms"][args.arm]
    line = {"arm": args.arm, "jaccard": arm["accuracy"], "rules": arm["rules"], "errors": arm["errors"]}
    line |= {name: arm["extra"][name] for name in ("precision", "recall", "tp", "fp", "fn", "empty_lists")}
    print(common.table([line], list(line)))
    print(f"result: {results.write(data, merge=True)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
