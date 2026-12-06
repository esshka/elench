"""Compares wordings of the Jev edge classes on labelled pairs, with the rule of the engine.

It calls Jev (a few small paid requests) and changes nothing in the engine. The pairs:

    update      the new fact of a `drm_mini` scenario against its old fact, and the pairs
                of the two LongMemEval sets that a person labelled as a true update
    no update   the new fact of a `drm_mini` scenario against the distractors that were
                written for it (the same attribute of a different person or thing), and
                the LongMemEval pairs that a person labelled as no update

    python -I benchmarks/wording_probe.py > benchmarks/analysis/wording_probe_run3.json
"""

import json
import pathlib
import sys
import urllib.request

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import drm_mini  # noqa: E402

QUESTION = "How does `new_statement` relate to `existing_statement`?"

# The text of `crates/runtime/src/jev.rs` at this time (prompt set `prompts-3`).
ENGINE = {
    "supports": "The new statement agrees with the existing statement in each detail, or it is evidence for it.",
    "contradicts": "The two statements cannot be true at the same time, and they are not two values of one attribute at different times.",
    "supersedes": "The two statements are about the same subject and the same attribute, and they give different values. The new statement is later, so its value replaces the value of the existing statement.",
    "unrelated": "The two statements are about different things, or the two can be true at the same time and one is not evidence for the other.",
}
WORDINGS = {
    "engine": ENGINE,
    # The words that the user gave: a different person, place or entity is unrelated.
    "entity": ENGINE
    | {
        "supersedes": ENGINE["supersedes"]
        + " The same attribute of a different person, place or entity does not supersede.",
        "unrelated": ENGINE["unrelated"]
        + " The same attribute of a different person, place or entity is unrelated.",
    },
    # A variant that names the owner of the attribute, because the new value of an
    # update can be a place: an office that moved from Paris to Berlin.
    "owner": ENGINE
    | {
        "supersedes": "The two statements give different values for the same attribute of the same person or thing. The new statement is later, so its value replaces the value of the existing statement. A value for a different person or a different thing does not supersede.",
        "unrelated": ENGINE["unrelated"]
        + " The same attribute of a different person or a different thing is unrelated.",
    },
}


def classify(new, olds, criteria):
    questions = {
        f"q{number}": {
            "type": "choice",
            "instructions": {"question": QUESTION, "existing_statement": old},
            "criteria": criteria,
        }
        for number, old in enumerate(olds)
    }
    body = {"model": "jev-1.14.0", "state": {"new_statement": new}, "questions": questions}
    request = urllib.request.Request(
        "https://api.typesafe.ai/v1/systemone",
        # The engine sends the keys of each JSON object in sorted order, and the answer
        # of Jev changes with the order of the criteria.
        data=json.dumps(body, sort_keys=True).encode(),
        headers={
            "Authorization": "Bearer " + common.env_key("TYPESAFE_API_KEY"),
            "Content-Type": "application/json",
        },
    )
    with urllib.request.urlopen(request, timeout=120) as response:
        answers = json.loads(response.read())["answers"]
    return [answers[f"q{number}"]["probabilities"] for number in range(len(olds))]


def is_update(probabilities, conflict_threshold=0.9, supersedes_min=0.5):
    """The rule of the engine for two facts with different event times."""
    conflict = probabilities["supersedes"] + probabilities["contradicts"]
    return conflict >= conflict_threshold and probabilities["supersedes"] >= supersedes_min


def pairs():
    out = []
    pool = {group["id"]: group for group in drm_mini.load(common.ROOT / "drm_distractors.jsonl", [])}
    for scenario in drm_mini.load(common.ROOT / "drm_mini.jsonl", []):
        out.append({"set": "drm", "update": True, "new": scenario["update"], "old": scenario["facts"][0]})
        group = pool[scenario["id"]]
        for old in [*group["facts"], group["conclusion"]["text"]]:
            out.append({"set": "drm distractor", "update": False, "new": scenario["update"], "old": old})
    for name in ("pilot_v2", "holdout"):
        data = json.loads((common.ROOT / "analysis" / f"{name}.json").read_text())
        for row in data["rows"]:
            if row["new_time"] > row["old_time"] and row["label"] is not None:
                kind = "assistant" if common.about_assistant(row["new"] + row["old"]) else "user"
                out.append({"set": f"longmemeval {kind}", "update": row["label"], "new": row["new"], "old": row["old"]})
    return out


def main():
    rows = pairs()
    for row in rows:
        row["answers"] = {
            name: classify(row["new"], [row["old"]], criteria)[0] for name, criteria in WORDINGS.items()
        }
    summary = []
    for group in sorted({row["set"] for row in rows}):
        for name in WORDINGS:
            of_group = [row for row in rows if row["set"] == group]
            updates = [row for row in of_group if row["update"]]
            others = [row for row in of_group if not row["update"]]
            summary.append(
                {
                    "set": group,
                    "wording": name,
                    "updates found": f"{sum(is_update(row['answers'][name]) for row in updates)} of {len(updates)}",
                    "wrong edges": f"{sum(is_update(row['answers'][name]) for row in others)} of {len(others)}",
                }
            )
    print(json.dumps({"summary": summary, "rows": rows}, indent=1, ensure_ascii=False))
    print(common.table(summary, list(summary[0])), file=sys.stderr)


if __name__ == "__main__":
    main()
