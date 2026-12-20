"""Compares ways to stop a `Supersedes` edge from a new value of the user to the same
attribute of a different person. It calls Jev (small paid requests) and changes nothing
in the engine.

    engine   the 4-way Choice of `crates/runtime/src/jev.rs` (prompt set `prompts-3`)
    owner    the Choice with the wording `owner` of `wording_probe.py`
    same     a Noul question in the same request: are the two statements about the same
             person or thing? A variant gives the edge of a Choice only above a limit

The pairs are the new values of the generated suite (`drm_gen.jsonl`) against the value
before, the same attribute of three other persons and a different fact of the user, and
the 150 pairs of `wording_probe.py`. One request has all questions of one new statement.

    python -I benchmarks/owner_probe.py count
    python -I benchmarks/owner_probe.py run > benchmarks/analysis/owner_probe.json
    python -I benchmarks/owner_probe.py score benchmarks/analysis/owner_probe.json
"""

import concurrent.futures
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import drm_gen  # noqa: E402
import noul_probe  # noqa: E402
import wording_probe  # noqa: E402

MODEL = "jev-1.16.0"
SAME = {
    "question": "Are `new_statement` and `existing_statement` about the same person or the same thing?",
    "true": "The two statements are about one person or one thing. Their values can be different.",
    "false": "The two statements are about different persons or different things, also when they are about the same attribute.",
}
CHOICES = {"engine": wording_probe.ENGINE, "owner": wording_probe.WORDINGS["owner"]}
# Written before the first answer was read. Each variant tells if a pair gets the edge.
VARIANTS = {
    "engine (prompts-3)": lambda answer: wording_probe.is_update(answer["engine"]),
    "owner": lambda answer: wording_probe.is_update(answer["owner"]),
    "engine, same >= 0.30": lambda answer: wording_probe.is_update(answer["engine"]) and answer["same"] >= 0.30,
    "engine, same >= 0.50": lambda answer: wording_probe.is_update(answer["engine"]) and answer["same"] >= 0.50,
    "owner, same >= 0.50": lambda answer: wording_probe.is_update(answer["owner"]) and answer["same"] >= 0.50,
}


def pairs():
    """Each pair has `update`: the new statement replaces the old one."""
    pool = drm_gen.load(common.ROOT / "drm_gen_distractors.jsonl")
    out = []
    for scenario in drm_gen.load(common.ROOT / "drm_gen.jsonl"):
        before = scenario["facts"][int(scenario["changes"][1:])]
        persons = [group["facts"][0] for group in drm_gen.distractors(scenario, 42, pool)[: drm_gen.HARD]]
        for update in scenario["updates"]:
            out.append({"set": "generated: the value before", "update": True, "new": update["text"], "old": before})
            out += [{"set": "generated: a different person", "update": False, "new": update["text"], "old": old} for old in persons]
            if scenario["kind"] == "control":
                out.append({"set": "generated: a different fact of the user", "update": False, "new": update["text"], "old": scenario["facts"][0]})
            before = update["text"]
    return out + [dict(row, set="earlier pairs: " + row["set"]) for row in wording_probe.pairs()]


def body(new, olds):
    """The request for one new statement: for each old statement, the two Choices and
    the Noul."""
    questions = {}
    for number, old in enumerate(olds):
        for name, criteria in CHOICES.items():
            questions[f"{number}/{name}"] = {
                "type": "choice",
                "instructions": {"question": wording_probe.QUESTION, "existing_statement": old},
                "criteria": criteria,
            }
        questions[f"{number}/same"] = {
            "type": "noul",
            "instructions": {"question": SAME["question"], "existing_statement": old},
            "criteria": {"true": SAME["true"], "false": SAME["false"]},
        }
    return {"model": MODEL, "state": {"new_statement": new}, "questions": questions}


def groups(rows):
    """The rows of each new statement: one request for each."""
    out = {}
    for row in rows:
        out.setdefault(row["new"], []).append(row)
    return out


def run(rows, post):
    def one(item):
        new, of_new = item
        answers = post(body(new, [row["old"] for row in of_new]), True)
        for number, row in enumerate(of_new):
            row["answer"] = {name: answers[f"{number}/{name}"]["probabilities"] for name in CHOICES} | {"same": answers[f"{number}/same"]["noul"]}

    with concurrent.futures.ThreadPoolExecutor(8) as workers:
        list(workers.map(one, groups(rows).items()))
    return rows


def score(rows):
    lines = []
    for group in sorted({row["set"] for row in rows}):
        of_group = [row for row in rows if row["set"] == group]
        for update, title in ((True, "updates found"), (False, "wrong edges")):
            part = [row for row in of_group if row["update"] is update]
            if part:
                counts = {name: sum(rule(row["answer"]) for row in part) for name, rule in VARIANTS.items()}
                lines.append({"pairs": group, "value": title, "of": len(part)} | counts)
    return lines


def main():
    command, *arguments = sys.argv[1:] or ["help"]
    if command == "count":
        rows = pairs()
        print(f"{len(rows)} pairs, {len(groups(rows))} Jev requests, {3 * len(rows)} questions")
    elif command == "run":
        rows = run(pairs(), noul_probe.post)
        # One row on each line: the file stays small, and a change is easy to read.
        lines = ",\n".join(json.dumps(row, ensure_ascii=False) for row in rows)
        print(f'{{"model": "{MODEL}", "rows": [\n{lines}\n]}}')
        totals = score(rows)
        print(common.table(totals, list(totals[0])), file=sys.stderr)
        print(f"requests with the status 429: {noul_probe.refused[0]}", file=sys.stderr)
    elif command == "score":
        lines = score(json.loads(pathlib.Path(arguments[0]).read_text())["rows"])
        print(common.table(lines, list(lines[0])))
    else:
        print(__doc__)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
