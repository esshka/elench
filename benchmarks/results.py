"""The result files in `benchmarks/results/` (in git): one small JSON file for each run
and split, with the same keys for each suite. `benchmarks/runs/` is not in git.

    meta          suite, run, split, git_commit, date, model, provider, jev_model,
                  thresholds, command, notes
    arms          for each arm or mode: the keys of `ARM`, and `extra` for the numbers
                  that only one suite has. A number that the run did not record is null
    trajectory    rule evolution only: for each arm, one row for each training step
    per_question  `ids`, and for each arm one list for each field, in the order of `ids`
    playbooks     rule evolution only: for each arm, the active rules at the end
    comparisons   optional: for a pair of arms, the paired difference of the score of
                  each input, with its 95 % interval

A benchmark script writes its file with `write`. The command below makes the files of
the runs that were completed before this module, from `benchmarks/runs/`, with no
paid call:

    python -I benchmarks/results.py export
"""

import datetime
import json
import pathlib
import re
import subprocess
import sys
import tempfile

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402

RESULTS = common.ROOT / "results"
META = ("suite", "run", "split", "git_commit", "date", "model", "provider", "jev_model", "thresholds", "command", "notes")
ARM = (
    "correct",
    "total",
    "accuracy",
    "context_tokens",
    "playbook_tokens",
    "rules",
    "turns_mean",
    "gold_retrieved",
    "build_seconds",
    "lock_ms",
    "store_bytes",
    "llm_calls",
    "jev_calls",
    "errors",
)
JEV_MODEL = "jev-1.16.0"
# A step with one of these outcomes changed the playbook.
KEPT = ("accepted", "ungated")


def arm(extra=None, **values):
    """The numbers of one arm. `accuracy` comes from `correct` and `total`."""
    unknown = set(values) - set(ARM)
    if unknown:
        raise ValueError(f"not a key of an arm: {sorted(unknown)}")
    out = dict.fromkeys(ARM) | values
    if out["accuracy"] is None and out["total"]:
        out["accuracy"] = out["correct"] / out["total"]
    return out | {"extra": extra or {}}


def git_commit():
    """The commit of the scripts, with `-dirty` if a file in git has a change."""

    def git(*arguments):
        return subprocess.run(["git", *arguments], cwd=common.ROOT, capture_output=True, text=True, check=True).stdout.strip()

    return git("rev-parse", "--short", "HEAD") + ("-dirty" if git("status", "--porcelain", "--untracked-files=no") else "")


def meta(**values):
    """The `meta` of a run that writes its own result: the commit and the date are of
    this moment."""
    unknown = set(values) - set(META)
    if unknown:
        raise ValueError(f"not a key of meta: {sorted(unknown)}")
    now = {"git_commit": git_commit(), "date": datetime.date.today().isoformat()}
    return dict.fromkeys(META) | now | values


def command():
    """The command of this process, with no path of the computer in it."""
    return " ".join(["python -I benchmarks/" + pathlib.Path(sys.argv[0]).name, *sys.argv[1:]])


def dumps(result):
    """JSON with sorted keys. Each list of `per_question` and each row of `trajectory`
    is on one line, so a file stays small and a change is easy to read."""
    lines = []

    def one_line(value):
        lines.append(json.dumps(value, sort_keys=True, ensure_ascii=False))
        return f"@@{len(lines) - 1}@@"

    shown = dict(result)
    questions = result["per_question"]
    shown["per_question"] = {
        "ids": one_line(questions["ids"]),
        "arms": {name: {field: one_line(values) for field, values in fields.items()} for name, fields in questions["arms"].items()},
    }
    if result.get("trajectory"):
        shown["trajectory"] = {name: [one_line(row) for row in rows] for name, rows in result["trajectory"].items()}
    text = json.dumps(shown, indent=1, sort_keys=True, ensure_ascii=False)
    return re.sub(r'"@@(\d+)@@"', lambda found: lines[int(found.group(1))], text) + "\n"


def write(result, merge=False):
    """Writes `results/<suite>-<run>-<split>.json` and gives its path. With `merge`, the
    arms of a file that is there for the same questions stay: a script that measures
    one arm in one call adds its arm to the file."""
    if set(result["meta"]) != set(META):
        raise ValueError("the meta of a result has the keys of `META`")
    for name, values in result["arms"].items():
        if set(values) != {*ARM, "extra"}:
            raise ValueError(f"the arm {name} does not have the keys of `ARM`")
    size = len(result["per_question"]["ids"])
    for fields in result["per_question"]["arms"].values():
        if any(len(values) != size for values in fields.values()):
            raise ValueError("a list of per_question has one value for each id")
    names = [result["meta"][key] for key in ("suite", "run", "split") if result["meta"][key]]
    RESULTS.mkdir(exist_ok=True)
    path = RESULTS / ("-".join(names) + ".json")
    old = json.loads(path.read_text()) if merge and path.exists() else None
    if old and old["per_question"]["ids"] == result["per_question"]["ids"]:
        result = dict(result, arms=old["arms"] | result["arms"])
        result["meta"] = dict(result["meta"], thresholds=(old["meta"]["thresholds"] or {}) | (result["meta"]["thresholds"] or {}))
        result["per_question"] = {"ids": old["per_question"]["ids"], "arms": old["per_question"]["arms"] | result["per_question"]["arms"]}
        for key in ("trajectory", "playbooks"):
            if old.get(key) or result.get(key):
                result[key] = (old.get(key) or {}) | (result.get(key) or {})
    path.write_text(dumps(result))
    return path


# --- The runs that were completed before this module ---------------------------------

NOT_RECORDED = "Made from the files of the run after the run. The run did not record its commit and its number of calls."
DRM_NOTES = "Each scenario has two questions. `gold_retrieved`: the new fact is in the context."


def old_meta(folder, file, **values):
    """The date is the time of the result file of the run. The commit is not known."""
    date = datetime.date.fromtimestamp((folder / file).stat().st_mtime).isoformat()
    defaults = {"date": date, "model": common.DEFAULT_MODEL, "provider": "alibaba", "jev_model": "jev-1.14.0", "notes": NOT_RECORDED}
    return dict.fromkeys(META) | defaults | values


def jsonl(path):
    return [json.loads(line) for line in path.read_text().splitlines()]


def export_drm(run="drm-distract"):
    import drm_mini

    folder = common.RUNS / run
    rows = jsonl(folder / "drm_mini_items.jsonl")
    summary = {line["mode"]: line for line in json.loads((folder / "drm_mini_summary.json").read_text())}
    names = [name for name, _ in drm_mini.QUESTIONS]
    ids = sorted({f"{row['id']}/{name}" for row in rows for name in names})
    arms, columns = {}, {}
    for mode in summary:
        answers = {f"{row['id']}/{name}": row[name] for row in rows if row["mode"] == mode and "error" not in row for name in names}
        of_mode = [row for row in rows if row["mode"] == mode]
        arms[mode] = arm(
            correct=sum(answer["correct"] for answer in answers.values()),
            total=len(names) * len(of_mode),
            context_tokens=common.mean([answer["context_tokens"] for answer in answers.values()]),
            gold_retrieved=sum(answer["update_in_context"] for answer in answers.values()),
            build_seconds=common.mean([row.get("build_seconds") for row in of_mode]),
            errors=sum("error" in row for row in of_mode),
            # The table of the suite: the shares of correct answers for each kind of question.
            extra={key: value for key, value in summary[mode].items() if key not in ("mode", "errors", "context tokens", "build s")},
        )
        columns[mode] = {
            "correct": [answers[qid]["correct"] if qid in answers else None for qid in ids],
            "gold_retrieved": [answers[qid]["update_in_context"] if qid in answers else None for qid in ids],
            "tokens": [answers[qid]["context_tokens"] if qid in answers else None for qid in ids],
            "turns": [None] * len(ids),
        }
    notes = NOT_RECORDED + " " + DRM_NOTES
    return {
        "meta": old_meta(
            folder,
            "drm_mini_summary.json",
            suite="drm-mini",
            run=run,
            thresholds=common.DEFAULT_THRESHOLDS | {"context_top_k": 5},
            command="python -I benchmarks/drm_mini.py --provider alibaba --distractors 42 --top-k 5 --run drm-distract",
            notes=notes,
        ),
        "arms": arms,
        "per_question": {"ids": ids, "arms": columns},
    }


def export_longmemeval(run="s20"):
    folder = common.RUNS / run
    rows = [row for row in jsonl(folder / "longmemeval_items.jsonl")]
    ids = sorted({row["question_id"] for row in rows})
    arms, columns = {}, {}
    for mode, top_k in sorted({(row["mode"], row["top_k"]) for row in rows}, key=lambda case: (case[1], case[0])):
        of_arm = {row["question_id"]: row for row in rows if (row["mode"], row["top_k"]) == (mode, top_k)}
        done = [row for row in of_arm.values() if "error" not in row]
        edges = lambda kind: common.mean([row["edges"].get(kind, 0) for row in done])  # noqa: E731
        name = f"{mode}-k{top_k}"
        arms[name] = arm(
            correct=sum(row["correct"] for row in done),
            total=len(of_arm),
            context_tokens=common.mean([row["context_tokens"] for row in done]),
            gold_retrieved=sum(row["answer_facts_in_context"] > 0 for row in done),
            build_seconds=common.mean([row.get("build_seconds") for row in done]),
            lock_ms=common.mean([row["lock_seconds"] * 1000 for row in done if row.get("lock_seconds") is not None]),
            store_bytes=common.mean([row.get("store_bytes") for row in done]),
            errors=len(of_arm) - len(done),
            extra={
                "facts": common.mean([row["facts"] for row in done]),
                "prompt_tokens": common.mean([row["prompt_tokens"] for row in done]),
                "supersedes_edges": edges("supersedes"),
                "contradicts_edges": edges("contradicts"),
                "dropped_conflicts": common.mean([len(row["dropped"]) for row in done]),
            },
        )
        value = lambda qid, key: of_arm[qid].get(key) if qid in of_arm else None  # noqa: E731
        columns[name] = {
            "correct": [value(qid, "correct") for qid in ids],
            "gold_retrieved": [None if value(qid, "answer_facts_in_context") is None else value(qid, "answer_facts_in_context") > 0 for qid in ids],
            "tokens": [value(qid, "context_tokens") for qid in ids],
            "turns": [None] * len(ids),
        }
    return {
        "meta": old_meta(
            folder,
            "longmemeval_summary.json",
            suite="longmemeval",
            run=run,
            split="knowledge-update",
            thresholds=dict(common.DEFAULT_THRESHOLDS),
            command="python -I benchmarks/longmemeval.py --file longmemeval_s_cleaned.json --question-types knowledge-update"
            " --skip 30 --limit 20 --modes rag,elench,elench-history --top-k 5,10 --provider alibaba --workers 6 --run s20",
            notes=NOT_RECORDED + " `gold_retrieved`: a fact of an answer session is in the context.",
        ),
        "arms": arms,
        "per_question": {"ids": ids, "arms": columns},
    }


def replay(steps):
    """The playbook after each training step, from the edits of the steps that kept
    them. The id of a rule comes from an engine with mocks, in a folder of its own."""
    import elench

    rules, ids, out = {}, {}, []
    with tempfile.TemporaryDirectory() as folder, elench.Engine.with_mocks(str(pathlib.Path(folder) / "ids.redb")) as engine:
        for number, step in enumerate(steps):
            status = step.get("outcome", {}).get("status", "error")
            for edit in step.get("edits", []) if status in KEPT else []:
                if edit["op"] != "add":
                    del rules[edit["rule"]]
                if edit["op"] != "retire":
                    text = edit["text"]
                    if text not in ids:
                        ids[text] = engine.add_rule(text, 1, 1)["id"]
                    rules[ids[text]] = text
            out.append(
                {
                    "step": number + 1,
                    "v_pre": step.get("v_pre"),
                    "outcome": status,
                    "rules": len(rules),
                    "playbook_tokens": sum(common.tokens(text) for text in rules.values()),
                    "val_accuracy": None,
                }
            )
    return out, rules


def stored_rules(store):
    """The active rules of an engine store. A copy is opened, with mocks: no paid call
    and no change to the store of the run."""
    import shutil

    import elench

    with tempfile.TemporaryDirectory() as folder:
        copy = pathlib.Path(folder) / store.name
        shutil.copy(store, copy)
        with elench.Engine.with_mocks(str(copy)) as engine:
            rules = engine.rules()
    keys = ("text", "trials", "mean", "lcb", "token_cost")
    return sorted(({key: rule[key] for key in keys} for rule in rules), key=lambda rule: rule["text"])


def export_race(run, split, name, notes="", stores=True):
    """The rule evolution on BioASQ. Without `stores`, the playbook of an arm is the
    result of the replay: the texts, with no value."""
    import race_qa

    folder = common.RUNS / run
    ids = json.loads(race_qa.SPLIT.read_text())[split]
    arms, columns, trajectory, playbooks = {}, {}, {}, {}
    for file in sorted(folder.glob(f"eval_*_{split}.jsonl")):
        arm_name = file.name.removeprefix("eval_").removesuffix(f"_{split}.jsonl")
        lines = {line["id"]: line for line in jsonl(file)}
        done = [line for line in lines.values() if "error" not in line]
        base = arm_name.split("-pruned-")[0]
        train = folder / f"train_{base}.jsonl"
        playbook = None
        if train.exists() and arm_name == base:
            trajectory[arm_name], rules = replay(jsonl(train))
            playbook = [{"text": text, "trials": None, "mean": None, "lcb": None, "token_cost": common.tokens(text)} for text in sorted(rules.values())]
            if stores:
                playbook = stored_rules(folder / f"{arm_name}.redb")
                if sorted(rules.values()) != [rule["text"] for rule in playbook]:
                    raise SystemExit(f"{run} {arm_name}: the replay of the edits does not give the stored rules")
        if playbook is not None or race_qa.ARMS.get(arm_name, 0) is None:
            playbooks[arm_name] = playbook or []
        known = playbooks.get(arm_name)
        arms[arm_name] = arm(
            correct=sum(line["correct"] for line in lines.values()),
            total=len(lines),
            playbook_tokens=None if known is None else sum(rule["token_cost"] for rule in known),
            rules=None if known is None else len(known),
            turns_mean=1,
            gold_retrieved=sum(line["gold_fact"] for line in done),
            errors=len(lines) - len(done),
            extra={"rule_tokens_in_context": common.mean([line["rule_tokens"] for line in done])},
        )
        columns[arm_name] = {
            "correct": [lines[qid]["correct"] for qid in ids],
            "gold_retrieved": [lines[qid].get("gold_fact") for qid in ids],
            "tokens": [lines[qid].get("rule_tokens") for qid in ids],
            "turns": [1] * len(ids),
        }
    return {
        "meta": old_meta(
            folder,
            f"eval_no-rules_{split}.jsonl",
            suite="race-bioasq",
            run=name,
            split=split,
            thresholds={"all arms": race_qa.THRESHOLDS, **{key: value for key, value in race_qa.ARMS.items() if value}},
            command=f"python -I benchmarks/race_qa.py eval --arm <arm> --split {split} --provider alibaba --run race",
            notes=NOT_RECORDED + " `tokens`: the tokens of the rules in the context. " + notes,
        ),
        "arms": arms,
        "trajectory": trajectory,
        "per_question": {"ids": ids, "arms": columns},
        "playbooks": playbooks,
    }


ROUND_1 = (
    "Round 1 of the training: the curator prompt of `prompts-4`, before the correction. Its stores were "
    "erased by round 2, so a rule has no value here."
)
ROUND_2 = "Round 2 of the training, with the curator prompt of `prompts-5`."


def export():
    """Each file, and the numbers of `benchmarks/NOTEBOOK.md` as a check."""
    files = [
        (export_drm(), {"full": 40, "rag-facts-only": 30, "rag": 32, "elench": 40}),
        (export_longmemeval(), {"rag-k5": 20, "elench-k5": 19, "elench-history-k5": 19, "rag-k10": 20, "elench-k10": 19, "elench-history-k10": 19}),
        (export_race("race", "test", "race", ROUND_2), {"no-rules": 65, "elench": 60, "elench-full": 61, "ace-style": 63}),
        (export_race("race", "dev", "race", ROUND_2), {"no-rules": 26, "elench": 23, "elench-full": 24, "ace-style": 24}),
        (export_race("race-round1", "dev", "race-round1", ROUND_1, stores=False), {"no-rules": 26, "elench": 26, "elench-full": 23, "ace-style": 23}),
    ]
    for result, correct in files:
        for name, count in correct.items():
            if result["arms"][name]["correct"] != count:
                raise SystemExit(f"{result['meta']['run']} {name}: {result['arms'][name]['correct']} correct, but the notebook has {count}")
        print(write(result).relative_to(common.ROOT.parent))


if __name__ == "__main__":
    if sys.argv[1:] != ["export"]:
        print(__doc__)
        sys.exit(2)
    export()
