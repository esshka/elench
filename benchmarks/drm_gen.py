"""Makes the scenarios of the generated suite for derived memories. It is our own data.

A template gives the facts of one topic, a chain of one to three conclusions, and the
answers. Code calculates each answer. Each conclusion uses the conclusion before it and
one more fact, and its text has the value that the next conclusion uses.

    update        a new value of the first fact changes each conclusion of the chain
    multi-update  two new values of the first fact, one after the other
    cosmetic      the new first fact changes a detail that no conclusion uses
    control       the new value is for a fact that no conclusion uses

The distractors are the same templates about other persons, with other values.

    python -I benchmarks/drm_gen.py

The command writes `drm_gen.jsonl` and `drm_gen_distractors.jsonl`. The two files are in
git, so that each run uses the same scenarios.
"""

import argparse
import json
import pathlib
import random
import sys

ROOT = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT))
from drm_templates import TEMPLATES, USER  # noqa: E402

PERSONS = ("Nora", "Paul", "Mia", "Tom", "Sofia", "David")
# The kind, the depths of its chains, and the scenarios for each template and depth.
KINDS = (("update", (1, 2, 3), 2), ("multi-update", (1, 2, 3), 1), ("cosmetic", (2, 3), 1), ("control", (1, 2, 3), 1))
# The groups of a scenario that have its template: the same attribute of a different person.
HARD = 3


def draw(rng, kind, distractor=False):
    return {name: rng.choice(lists[distractor]) for name, lists in kind["values"].items()}


def manifest(level):
    """The first conclusion uses the first two facts. Each later conclusion uses the
    conclusion before it and the next fact."""
    return ["f0", "f1"] if level == 0 else [f"d{level - 1}", f"f{level + 1}"]


def scenario(rng, kind, name, depth, person=USER):
    values = draw(rng, kind)
    start = kind["texts"](person, values)
    facts = start["facts"][: depth + 1]
    changes, updates = "f0", []
    if name == "control":
        old, new = rng.sample(kind["extra_values"], 2)
        facts.append(kind["extra"](person, old, False)[0])
        changes = f"f{depth + 1}"
        text, *source = kind["extra"](person, new, True)
        updates.append({"text": text, "derived": start["derived"][:depth]})
        end = start
    elif name == "cosmetic":
        others = [value for value in kind["values"][kind["detail"]][0] if value != values[kind["detail"]]]
        end = kind["texts"](person, values | {kind["detail"]: rng.choice(others)})
        updates.append({"text": end["facts"][0], "derived": end["derived"][:depth]})
        source = end["detail"]
    else:
        others = [value for value in kind["values"][kind["key"]][0] if value != values[kind["key"]]]
        for value in rng.sample(others, 2 if name == "multi-update" else 1):
            end = kind["texts"](person, values | {kind["key"]: value})
            updates.append({"text": end["moved"], "derived": end["derived"][:depth]})
        source = end["source"]
    question, answer = end["questions"][depth - 1]
    return {
        "kind": name,
        "template": kind["name"],
        "depth": depth,
        "facts": facts,
        "derived": [{"text": text, "depends_on": manifest(level)} for level, text in enumerate(start["derived"][:depth])],
        # The fact that each update gives a new value for.
        "changes": changes,
        # `derived` is the text of each conclusion after the update.
        "updates": updates,
        "source_question": {"question": source[0], "answer": source[1]},
        "derived_question": {"question": question, "answer": answer},
    }


def scenarios(seed=0, count=None):
    """The scenarios in a mixed order, so that the first ones are a sample of all kinds."""
    cells = [(name, depth, kind) for name, depths, copies in KINDS for depth in depths for kind in TEMPLATES for _ in range(copies)]
    count = len(cells) if count is None else count
    rng = random.Random(seed)
    out, seen = [], set()
    for name, depth, kind in cells * -(-count // len(cells)):
        while True:
            one = scenario(rng, kind, name, depth)
            key = json.dumps(one, sort_keys=True)
            if key not in seen:
                break
        seen.add(key)
        out.append(one)
    rng.shuffle(out)
    return [{"id": f"gen-{number + 1:03d}"} | one for number, one in enumerate(out[:count])]


def pool(seed=0):
    """For each template and person, two facts, one conclusion from them, and a question
    about that conclusion."""
    rng = random.Random(f"{seed}/distractors")
    groups = []
    for kind in TEMPLATES:
        for person in PERSONS:
            texts = kind["texts"](person, draw(rng, kind, distractor=True))
            conclusion = {"text": texts["derived"][0], "depends_on": manifest(0)}
            question, answer = texts["questions"][0]
            group = {"id": f"{kind['name']}/{person}", "template": kind["name"], "facts": texts["facts"][:2], "conclusion": conclusion}
            groups.append(group | {"question": {"question": question, "answer": answer}})
    return groups


def distractors(one, count, groups):
    """`HARD` groups of the template of the scenario, then groups of other templates.
    The selection is the same in each run."""
    if count <= 0:
        return []
    rng = random.Random(one["id"])
    own = [group for group in groups if group["template"] == one["template"]]
    others = [group for group in groups if group["template"] != one["template"]]
    rng.shuffle(own)
    rng.shuffle(others)
    return (own[:HARD] + others)[: -(-count // 3)]


def dumps(rows):
    return "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows)


def load(path, kinds=()):
    rows = [json.loads(line) for line in pathlib.Path(path).read_text().splitlines() if line.strip()]
    return [row for row in rows if not kinds or row["kind"] in kinds]


def main():
    parser = argparse.ArgumentParser(description="Makes the scenarios of the generated suite for derived memories.")
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--count", type=int, default=None, help="the number of scenarios, default: 168")
    parser.add_argument("--out", type=pathlib.Path, default=ROOT, help="the folder of the two files")
    args = parser.parse_args()
    made = scenarios(args.seed, args.count)
    (args.out / "drm_gen.jsonl").write_text(dumps(made))
    (args.out / "drm_gen_distractors.jsonl").write_text(dumps(pool(args.seed)))
    print(f"{len(made)} scenarios and {len(pool(args.seed))} distractor groups in {args.out}")


if __name__ == "__main__":
    main()
