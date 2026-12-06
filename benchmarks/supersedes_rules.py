"""Scores candidate rules for a `Supersedes` edge on Jev answers that a run stored.

It makes no paid request. The rules are frozen here, so a set of new questions (a
holdout) is scored with the same rules as the set that the rules came from.

    # 1. All pairs of facts of a run, as the input of the tool `edge_probe`:
    python -I benchmarks/supersedes_rules.py pairs RUN > pairs.json
    cargo run --release -p elench-runtime --example edge_probe -- pairs.json > answers.jsonl
    # 2. The pairs that a rule can select, for labels by a person:
    python -I benchmarks/supersedes_rules.py collect pairs.json answers.jsonl > set.json
    # 3. The table, after a person set `label` (and `target` for the update pairs):
    python -I benchmarks/supersedes_rules.py score benchmarks/analysis/pilot_v2.json
"""

import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402

CLASSES = ("supersedes", "contradicts", "supports", "unrelated")


def best(row):
    return max(CLASSES, key=lambda name: row[name])


def later(row):
    """The new fact has a later event time. Two facts of one session have the same time."""
    return row["new_time"] > row["old_time"]


def conflict(row):
    """Jev gets no dates, so it divides a true update between these two classes."""
    return row["supersedes"] + row["contradicts"]


def is_supersedes(row, threshold):
    return best(row) == "supersedes" and row["supersedes"] >= threshold


# Frozen on the pilot set (2026-12-05), before the holdout set was read.
RULES = {
    "supersedes >= 0.85 (the engine at this time)": lambda row: is_supersedes(row, 0.85),
    "supersedes >= 0.70": lambda row: is_supersedes(row, 0.70),
    "supersedes >= 0.60": lambda row: is_supersedes(row, 0.60),
    "later, supersedes >= 0.85": lambda row: later(row) and is_supersedes(row, 0.85),
    "later, supersedes >= 0.70": lambda row: later(row) and is_supersedes(row, 0.70),
    "later, supersedes >= 0.60": lambda row: later(row) and is_supersedes(row, 0.60),
    "later, conflict >= 0.90, supersedes >= 0.50": lambda row: later(row)
    and conflict(row) >= 0.90
    and row["supersedes"] >= 0.50,
    "later, conflict >= 0.90, supersedes >= 0.30": lambda row: later(row)
    and conflict(row) >= 0.90
    and row["supersedes"] >= 0.30,
    "later, conflict >= 0.80, supersedes >= 0.50": lambda row: later(row)
    and conflict(row) >= 0.80
    and row["supersedes"] >= 0.50,
}


def about_assistant(row):
    """The benchmark-side condition: a statement of the assistant is not a fact about
    the user or the world, so it is kept out of the `Supersedes` step."""
    return any(common.about_assistant(row[side]) for side in ("new", "old"))


def pairs(run):
    """All pairs `(new, old)` of the facts of each question of a run."""
    folder = common.RUNS / run
    out = []
    for done in sorted(folder.glob("stores/*/*-elench.json")):
        build = json.loads(done.read_text())
        ids = list(build["texts"])
        for new in range(len(ids)):
            for old in range(new):
                out.append(
                    {
                        "store": str((folder / "api_cache.redb").resolve()),
                        "question": done.name.split("-")[0],
                        "new": build["texts"][ids[new]],
                        "old": build["texts"][ids[old]],
                        "new_time": build["times"][ids[new]],
                        "old_time": build["times"][ids[old]],
                    }
                )
    return out


def collect(pairs_file, answers_file):
    """The pairs that Jev was asked about and that one rule or more can select."""
    asked = []
    answers = [json.loads(line) for line in pathlib.Path(answers_file).read_text().splitlines()]
    for pair, answer in zip(json.loads(pathlib.Path(pairs_file).read_text()), answers):
        if answer["asked"]:
            row = {key: pair[key] for key in ("question", "new", "old", "new_time", "old_time")}
            row.update({name: round(answer["answer"][name], 4) for name in CLASSES})
            asked.append(row)
    rows = [row for row in asked if any(rule(row) for rule in RULES.values())]
    for row in rows:
        row.update(label=None, target=False)
    rows.sort(key=lambda row: (not later(row), -row["supersedes"]))
    return {"asked": len(asked), "later": sum(later(row) for row in asked), "rows": rows}


def score(data):
    rows = data["rows"]
    targets = sum(row["target"] for row in rows) + data.get("targets_not_selected", 0)
    lines = []
    for keep_assistant in (True, False):
        for name, rule in RULES.items():
            selected = [row for row in rows if rule(row) and (keep_assistant or not about_assistant(row))]
            correct = sum(row["label"] is True for row in selected)
            wrong = sum(row["label"] is False for row in selected)
            lines.append(
                {
                    "rule": name,
                    "assistant statements": "kept" if keep_assistant else "out",
                    "edges": len(selected),
                    "correct": correct,
                    "wrong": wrong,
                    "no label": len(selected) - correct - wrong,
                    "precision": correct / (correct + wrong) if correct + wrong else None,
                    "update pairs found": f"{sum(row['target'] for row in selected)} of {targets}",
                }
            )
    return lines


def main():
    command, *arguments = sys.argv[1:] or ["help"]
    if command == "pairs":
        print(json.dumps(pairs(arguments[0])))
    elif command == "collect":
        print(json.dumps(collect(*arguments), indent=1, ensure_ascii=False))
    elif command == "score":
        data = json.loads(pathlib.Path(arguments[0]).read_text())
        lines = score(data)
        print(f"{data['asked']} pairs asked, {data['later']} with a later new fact, {len(data['rows'])} selected by a rule")
        print(common.table(lines, list(lines[0])))
    else:
        print(__doc__)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
