"""BioASQ factoid questions as a task for the rule evolution of the engine.

The 18,739 gold snippets of all questions are facts in one engine store. For a question,
the engine retrieves 5 facts and routes the rules, and one System 2 call gives the answer.
The score is the exact match of the official RACE code. This is not the benchmark of
the RACE paper (arXiv:2612.03366): that one uses a search agent with many turns.

    python -I benchmarks/race_qa.py split
    python -I benchmarks/race_qa.py train --arm elench --run race
    python -I benchmarks/race_qa.py eval --arm elench --split dev --run race
    python -I benchmarks/race_qa.py rules --arm elench --run race

The arms:

    no-rules     no training: the store has no rule
    ace-style    each set of edits stays (no gate), no rule gets a value, and each rule
                 is in each context
    elench       the gate and the rule values of the engine, with Jev routing of the rules
    elench-full  as `elench`, but each rule is in each context (no routing)
"""

import argparse
import concurrent.futures
import json
import pathlib
import queue
import random
import re
import shutil
import string
import sys
import tempfile
import time
import urllib.parse
import urllib.request

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import results  # noqa: E402

DATASET = "PaperSearchQA/BioASQ_factoid"
DATA = common.ROOT / "data" / "race" / "bioasq_factoid_test.jsonl"
SPLIT = common.ROOT / "race_split.json"
SIZES = {"train": 40, "dev": 40, "test": 100}
# Each arm gets this same text after the question. It is not a rule: without it, an arm
# with rules only shows the effect of this one line.
FORMAT = (
    "Give the answer as one name, one term or one number, in its most usual form: "
    "no explanation, no second name, no parentheses."
)
# The values of the official RACE code for the bandit.
THRESHOLDS = {"context_top_k": 5, "ucb_beta": 0.2, "ema_alpha": 0.2}
ARMS = {
    "no-rules": None,
    "ace-style": {"gate_edits": False, "probe_rules": False, "rule_routing_threshold": 0.0},
    "elench": {},
    "elench-full": {"rule_routing_threshold": 0.0},
}


def fetch():
    """Downloads the questions through the rows API of Hugging Face, 100 for each request."""
    rows = []
    while True:
        query = urllib.parse.urlencode(
            {"dataset": DATASET, "config": "default", "split": "test", "offset": len(rows), "length": 100}
        )
        for attempt in range(6):
            try:
                with urllib.request.urlopen("https://datasets-server.huggingface.co/rows?" + query, timeout=60) as response:
                    page = json.loads(response.read())["rows"]
                break
            except OSError:
                time.sleep(5 * (attempt + 1))
        else:
            raise SystemExit("the rows API of Hugging Face gave no answer")
        rows += [item["row"] for item in page]
        if len(page) < 100:
            break
    DATA.parent.mkdir(parents=True, exist_ok=True)
    DATA.write_text("".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows))


def load():
    """The questions by id, with no question two times."""
    if not DATA.exists():
        fetch()
    rows, seen = {}, set()
    for line in DATA.read_text().splitlines():
        row = json.loads(line)
        key = re.sub(r"\W+", " ", row["question"].lower()).strip()
        if key not in seen:
            seen.add(key)
            rows[row["id"]] = row
    return rows


def make_split(rows, seed=42):
    """Train, dev and test ids. Each BioASQ folder has its part in each set."""
    rng = random.Random(seed)
    folders = {}
    for row in sorted(rows.values(), key=lambda row: row["id"]):
        folders.setdefault(row["folder_name"], []).append(row["id"])
    for ids in folders.values():
        rng.shuffle(ids)
    counts = {folder: len(ids) for folder, ids in folders.items()}
    largest_first = sorted(counts, key=lambda folder: (-counts[folder], folder))
    split = {}
    for name, size in SIZES.items():
        take = {folder: size * count // len(rows) for folder, count in counts.items()}
        # The largest folders give the questions that the rounding leaves.
        for folder in largest_first * size:
            if sum(take.values()) == size:
                break
            take[folder] += 1
        split[name] = sorted(folders[folder].pop() for folder in folders for _ in range(take[folder]))
    return split


def normalize(text):
    """The rule of the RACE code: lower case, no punctuation, no articles."""
    text = "".join(ch for ch in text.lower() if ch not in string.punctuation)
    return " ".join(re.sub(r"\b(a|an|the)\b", " ", text).split())


def exact_match(answer, golden):
    return normalize(answer) in {normalize(text) for text in golden}


def snippets(rows):
    """Each different gold snippet of all questions, sorted."""
    return sorted({item["text"].strip() for row in rows.values() for item in row["snippets"] if item["text"].strip()})


def open_store(run, arm, rows, args, name=None, start=None):
    """The store `name` of an arm. If it is not there, it starts as a copy of the store
    `start`, or of the store with only the snippets."""
    base = run / "snippets.redb"
    if not base.exists():
        import elench

        with elench.Engine.with_mocks(str(base)) as engine:
            facts = [{"text": text, "source": "bioasq", "event_time": 0, "relate": False} for text in snippets(rows)]
            engine.ingest_batch(facts, 1)
    store = run / f"{name or arm}.redb"
    if not store.exists():
        shutil.copy(run / f"{start}.redb" if start else base, store)
    return engine_at(store, arm, args)


def thresholds(arm, args):
    return dict(THRESHOLDS, **(ARMS[arm] or {}), **args.thresholds)


def engine_at(store, arm, args, jev_rate=None):
    return common.make_engine(
        store, args.model, args.provider, thresholds(arm, args), args.cache, jev_rate, args.reasoning, args.max_tokens
    )


def train(engine, rows, ids):
    """One evolution step for each train question, in the order of the ids. The curator
    gets the golden answers in the goal, as the reflector of RACE does."""
    out = []
    for step, qid in enumerate(ids):
        row = rows[qid]
        golden = row["golden_answers"]
        line = {"id": qid, "question": row["question"]}
        try:
            report = engine.evolve_rules_step(
                row["question"],
                "The correct answer is one of: " + "; ".join(golden) + ".",
                lambda answer, _steps, golden=golden: float(exact_match(answer, golden)),
                step + 2,
                FORMAT,
            )
            line.update(
                v_pre=report["v_pre"],
                probe=report["probe"],
                outcome=report["outcome"],
                tries=report["tries"],
                edits=report["edits"],
                evidence=report["evidence"],
            )
        except RuntimeError as error:
            line["error"] = str(error)
        out.append(line)
        print(f"  {step + 1}/{len(ids)} {line.get('outcome', {}).get('status', 'error')}", flush=True)
    return out


def playbook(engine):
    rules = engine.rules()
    return {"rules": len(rules), "playbook tokens": sum(rule["token_cost"] for rule in rules)}


def evaluate(engines, rows, ids):
    """One deterministic run for each question. A call with an error is a wrong answer.
    An engine does one call at a time, so each worker takes one engine of `engines`:
    they are on copies of one store."""
    free = queue.SimpleQueue()
    for engine in engines:
        free.put(engine)

    def one(qid):
        row = rows[qid]
        line = {"id": qid, "question": row["question"], "golden": row["golden_answers"]}
        engine = free.get()
        try:
            started = time.monotonic()
            run = engine.run_task(row["question"], FORMAT)
            # The time of the context and of one System 2 call. It is small for an
            # answer that came from the cache.
            line["seconds"] = round(time.monotonic() - started, 3)
            nodes = run["lock"]["active_nodes"]
            gold = {item["text"].strip() for item in row["snippets"]}
            line.update(
                answer=run["answer"],
                correct=exact_match(run["answer"], row["golden_answers"]),
                rules=[node["text"] for node in nodes if node["kind"] == "rule"],
                rule_tokens=sum(common.tokens(node["text"]) for node in nodes if node["kind"] == "rule"),
                gold_fact=any(node["text"] in gold for node in nodes if node["kind"] == "fact"),
            )
        except RuntimeError as error:
            line.update(answer="", correct=False, error=str(error))
        finally:
            free.put(engine)
        return line

    with concurrent.futures.ThreadPoolExecutor(len(engines)) as pool:
        return list(pool.map(one, ids))


def result(args, name, lines, rules, usage):
    """One arm as the dict of a tracked result file."""
    done = [line for line in lines if "error" not in line]
    arm = results.arm(
        correct=sum(line["correct"] for line in lines),
        total=len(lines),
        playbook_tokens=sum(rule["token_cost"] for rule in rules),
        rules=len(rules),
        turns_mean=1,
        gold_retrieved=sum(line["gold_fact"] for line in done),
        llm_calls=usage["engine"]["hits"] + usage["engine"]["misses"],
        errors=len(lines) - len(done),
        extra={
            "rule_tokens_in_context": common.mean([line["rule_tokens"] for line in done]),
            "seconds_mean": common.mean([line["seconds"] for line in done]),
            # The System 2 requests that the run made: an answer from the cache is not in it.
            "system2_usage": usage["system2"],
        },
    )
    columns = {
        "correct": [line["correct"] for line in lines],
        "gold_retrieved": [line.get("gold_fact") for line in lines],
        "tokens": [line.get("rule_tokens") for line in lines],
        "turns": [1] * len(lines),
        "seconds": [line.get("seconds") for line in lines],
    }
    keys = ("text", "trials", "mean", "lcb", "token_cost")
    meta = results.meta(
        suite="race-bioasq",
        run=args.run,
        split=args.split,
        model=args.model,
        provider=args.provider or None,
        jev_model=results.JEV_MODEL,
        thresholds={name: thresholds(args.arm, args) | {"reasoning": args.reasoning or None, "max_tokens": args.max_tokens}},
        command=results.command(),
    )
    return {
        "meta": meta,
        "arms": {name: arm},
        "per_question": {"ids": [line["id"] for line in lines], "arms": {name: columns}},
        "playbooks": {name: sorted(({key: rule[key] for key in keys} for rule in rules), key=lambda rule: rule["text"])},
    }


def summary(arm, split, lines, rules):
    done = [line for line in lines if "error" not in line]
    return {
        "arm": arm,
        "split": split,
        **rules,
        "questions": len(lines),
        "errors": len(lines) - len(done),
        "correct": sum(line["correct"] for line in lines),
        "accuracy": common.mean([float(line["correct"]) for line in lines]),
        "gold fact in context": sum(line["gold_fact"] for line in done),
        "rule tokens in a context": common.mean([line["rule_tokens"] for line in done]),
        "seconds for one question": common.mean([line["seconds"] for line in done]),
    }


def main():
    parser = argparse.ArgumentParser(description="BioASQ factoid questions with a playbook of rules.")
    parser.add_argument("command", choices=["split", "train", "eval", "rules"])
    parser.add_argument("--arm", default="no-rules", choices=sorted(ARMS))
    parser.add_argument("--split", default="dev", choices=sorted(SIZES))
    parser.add_argument("--model", default=common.DEFAULT_MODEL)
    parser.add_argument("--provider", default="", help="one OpenRouter provider slug, such as alibaba")
    parser.add_argument("--thresholds", type=json.loads, default={}, help="JSON dict of engine thresholds")
    parser.add_argument("--run", default="race", help="the name of the folder in benchmarks/runs")
    parser.add_argument("--prune-max-rules", type=int, default=0, help="eval: retire this number of rules with the lowest LCB first")
    parser.add_argument("--prune-min-trials", type=int, default=1, help="eval: retire only a rule with this number of trials or more")
    parser.add_argument("--reasoning", default="", help="the reasoning effort of System 2: `none` is no reasoning")
    parser.add_argument("--workers", type=int, default=8, help="eval: the number of engines, each on a copy of the store")
    common.run_arguments(parser)
    args = parser.parse_args()
    started = time.monotonic()

    rows = load()
    if args.command == "split":
        SPLIT.write_text(json.dumps(make_split(rows), indent=1) + "\n")
        print(f"{len(rows)} questions, split: {SIZES}")
        return 0
    split = json.loads(SPLIT.read_text())
    run = common.RUNS / args.run
    run.mkdir(parents=True, exist_ok=True)
    args.cache = common.api_cache(args.cache_dir)

    def write(name, lines):
        (run / name).write_text("".join(json.dumps(line) + "\n" for line in lines))

    if args.command == "train":
        if ARMS[args.arm] is None:
            parser.error(f"the arm {args.arm} has no training")
        # A training starts from the store with no rule, so a second run gives the
        # same playbook (from the caches).
        (run / f"{args.arm}.redb").unlink(missing_ok=True)
        with open_store(run, args.arm, rows, args) as engine:
            lines = train(engine, rows, split["train"])
            rules = playbook(engine)
        write(f"train_{args.arm}.jsonl", lines)
        statuses = [line.get("outcome", {}).get("status", "error") for line in lines]
        line = {"arm": args.arm, "steps": len(lines), **{name: statuses.count(name) for name in sorted(set(statuses))}}
        line.update(solved=sum(line.get("v_pre") == 1.0 for line in lines), **rules)
        print(common.table([line], list(line)))
        common.usage_report(started, cache=args.cache, engines=[engine])
        return 0

    name = args.arm
    if args.command == "eval" and args.prune_max_rules:
        # The removal changes the store, so it works on a copy.
        name = f"{args.arm}-pruned-{args.prune_max_rules}-{args.prune_min_trials}"
        (run / f"{name}.redb").unlink(missing_ok=True)
    if ARMS[args.arm] is not None and not (run / f"{args.arm}.redb").exists():
        parser.error(f"the arm {args.arm} has no trained store in {run}: run `train` first")
    # A store with removed rules starts as a copy of the store of its arm.
    with open_store(run, args.arm, rows, args, name, start=args.arm if name != args.arm else None) as engine:
        if name != args.arm:
            engine.prune_rules(args.prune_max_rules, args.prune_min_trials, 1000)
        if args.command == "rules":
            lines = sorted(engine.rules(), key=lambda rule: -rule["lcb"])
            print(common.table(lines, ["trials", "mean", "lcb", "token_cost", "text"]))
            return 0
        rules = engine.rules()
    with tempfile.TemporaryDirectory(dir=run) as folder:
        copies = [pathlib.Path(folder) / f"{number}.redb" for number in range(args.workers)]
        for copy in copies:
            shutil.copy(run / f"{name}.redb", copy)
        # Each engine has its own Jev limit: together they stay at 12 requests in one second.
        engines = [engine_at(copy, args.arm, args, max(1, 12 // args.workers)) for copy in copies]
        lines = evaluate(engines, rows, split[args.split])
        usage = common.usage_report(started, cache=args.cache, engines=engines)
        for engine in engines:
            engine.close()
    write(f"eval_{name}_{args.split}.jsonl", lines)
    line = summary(name, args.split, lines, {"rules": len(rules), "playbook tokens": sum(rule["token_cost"] for rule in rules)})
    print(common.table([line], list(line)))
    print(f"result: {results.write(result(args, name, lines, rules, usage), merge=True)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
