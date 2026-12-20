"""Compares ways to stop a `Supersedes` edge from a new value of the user to the same
attribute of a different person. It calls Jev (small paid requests) and changes nothing
in the engine.

    engine   the 4-way Choice of the engine with the prompt set `prompts-3`
    owner    the Choice with the wording `owner` of `wording_probe.py`
    named    the wording `owner`, and: the user and a person with a name are different.
             The engine has this wording from the prompt set `prompts-4`
    same     a Noul: are the two statements about the same person or the same thing?
    person   a Noul: is the old statement about the same person as the new one?
    subject  a Choice of three: the same person and thing, a different person, or a
             different thing of the same person

A question that is not a 4-way Choice is a gate: a pair gets the edge of a Choice only
if the answer of the gate is at a limit or more.

The pairs are the new values of the generated suite (`drm_gen.jsonl`) against the value
before, the same attribute of three other persons and a different fact of the user, and
the 150 pairs of `wording_probe.py`. One request has all questions of one new statement.

    python -I benchmarks/owner_probe.py count
    python -I benchmarks/owner_probe.py run 1 > benchmarks/analysis/owner_probe.json
    python -I benchmarks/owner_probe.py run 2 > benchmarks/analysis/owner_probe_2.json
    python -I benchmarks/owner_probe.py score 1 benchmarks/analysis/owner_probe.json

Round 2 selects the limit of each gate on one half of the pairs, and gives the result
on the other half.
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
OWNER = wording_probe.WORDINGS["owner"]
CHOICES = {
    "engine": wording_probe.ENGINE,
    "owner": OWNER,
    "named": OWNER
    | {
        "supersedes": OWNER["supersedes"] + " The user and a person with a name are different persons.",
        "unrelated": OWNER["unrelated"] + " A statement about the user and a statement about a person with a name are about different persons, so they are unrelated.",
    },
}
NOULS = {
    "same": {
        "question": "Are `new_statement` and `existing_statement` about the same person or the same thing?",
        "true": "The two statements are about one person or one thing. Their values can be different.",
        "false": "The two statements are about different persons or different things, also when they are about the same attribute.",
    },
    "person": {
        "question": "Is `existing_statement` about the same person as `new_statement`?",
        "true": "The two statements are about one person. For example, the two are about the user, or the two are about the person with the same name.",
        "false": "The two statements are about two different persons. For example, one is about the user and one is about a person with a name, or the two names are different.",
    },
}
SUBJECT = {
    "question": "Who or what is `existing_statement` about, in comparison with `new_statement`?",
    "criteria": {
        "same": "The same person and the same thing as the new statement.",
        "other_person": "A different person: the user in one statement and a person with a name in the other one, or two different names.",
        "other_thing": "The same person, but a different thing, place or event of that person.",
    },
}
# The questions of each run of the probe.
ROUNDS = {1: ("engine", "owner", "same"), 2: ("engine", "owner", "named", "person", "subject")}
# Round 1, written before the first answer was read. Each variant tells if a pair gets the edge.
VARIANTS = {
    "engine (prompts-3)": lambda answer: edge(answer, "engine"),
    "owner": lambda answer: edge(answer, "owner"),
    "engine, same >= 0.30": lambda answer: edge(answer, "engine", "same", 0.30),
    "engine, same >= 0.50": lambda answer: edge(answer, "engine", "same", 0.50),
    "owner, same >= 0.50": lambda answer: edge(answer, "owner", "same", 0.50),
}
# Round 2, written before the first answer was read: the limits that a gate can get.
GRID = (0.5, 0.6, 0.7, 0.8, 0.9, 0.95)
PERSON, UPDATES, USER_FACTS = "generated: a different person", "generated: the value before", "earlier pairs: longmemeval user"


def edge(answer, choice, gate=None, limit=0.0):
    """The rule of the engine for the Choice, and the gate if there is one."""
    return wording_probe.is_update(answer[choice]) and (gate is None or answer[gate] >= limit)


def pairs():
    """Each pair has `update`: the new statement replaces the old one."""
    pool = drm_gen.load(common.ROOT / "drm_gen_distractors.jsonl")
    out = []
    for scenario in drm_gen.load(common.ROOT / "drm_gen.jsonl"):
        before = scenario["facts"][int(scenario["changes"][1:])]
        persons = [group["facts"][0] for group in drm_gen.distractors(scenario, 42, pool)[: drm_gen.HARD]]
        for update in scenario["updates"]:
            out.append({"set": UPDATES, "update": True, "new": update["text"], "old": before})
            out += [{"set": PERSON, "update": False, "new": update["text"], "old": old} for old in persons]
            if scenario["kind"] == "control":
                out.append({"set": "generated: a different fact of the user", "update": False, "new": update["text"], "old": scenario["facts"][0]})
            before = update["text"]
    return out + [dict(row, set="earlier pairs: " + row["set"]) for row in wording_probe.pairs()]


def question(name, old):
    if name in NOULS:
        text = NOULS[name]
        return {"type": "noul", "instructions": {"question": text["question"], "existing_statement": old}, "criteria": {"true": text["true"], "false": text["false"]}}
    if name == "subject":
        return {"type": "choice", "instructions": {"question": SUBJECT["question"], "existing_statement": old}, "criteria": SUBJECT["criteria"]}
    return {"type": "choice", "instructions": {"question": wording_probe.QUESTION, "existing_statement": old}, "criteria": CHOICES[name]}


def value(name, answer):
    """A Choice of the edge classes gives its probabilities. A gate gives one number."""
    if name in NOULS:
        return answer["noul"]
    return answer["probabilities"]["same"] if name == "subject" else answer["probabilities"]


def body(new, olds, names=ROUNDS[1]):
    """The request for one new statement: each question for each old statement."""
    questions = {f"{number}/{name}": question(name, old) for number, old in enumerate(olds) for name in names}
    return {"model": MODEL, "state": {"new_statement": new}, "questions": questions}


def groups(rows):
    """The rows of each new statement: one request for each."""
    out = {}
    for row in rows:
        out.setdefault(row["new"], []).append(row)
    return out


def run(rows, post, names=ROUNDS[1]):
    def one(item):
        new, of_new = item
        answers = post(body(new, [row["old"] for row in of_new], names), True)
        for number, row in enumerate(of_new):
            row["answer"] = {name: value(name, answers[f"{number}/{name}"]) for name in names}

    with concurrent.futures.ThreadPoolExecutor(8) as workers:
        list(workers.map(one, groups(rows).items()))
    return rows


def score(rows, variants=VARIANTS):
    lines = []
    for group in sorted({row["set"] for row in rows}):
        of_group = [row for row in rows if row["set"] == group]
        for update, title in ((True, "updates found"), (False, "wrong edges")):
            part = [row for row in of_group if row["update"] is update]
            if part:
                counts = {name: sum(rule(row["answer"]) for row in part) for name, rule in variants.items()}
                lines.append({"pairs": group, "value": title, "of": len(part)} | counts)
    return lines


def held_out(row):
    """One half of the new statements gives the limits, the other half the result."""
    return int(common.digest(row["new"])[:8], 16) % 2 == 1


def select(rows, choice, gate):
    """The limit of a gate for a Choice, from the pairs that are not held out: the fewest
    wrong edges to a different person, with a loss of one update at most in the
    generated pairs and in the LongMemEval user facts. `None` if no limit does this."""
    count = lambda group, limit: sum(edge(row["answer"], choice, gate, limit) for row in rows if row["set"] == group and (row["update"] or group == PERSON))  # noqa: E731
    good = [limit for limit in GRID if all(count(group, limit) >= count(group, 0.0) - 1 for group in (UPDATES, USER_FACTS))]
    return min(good, key=lambda limit: (count(PERSON, limit), limit)) if good else None


def variants_2(rows):
    """Each Choice alone, and with each gate at its selected limit."""
    tune = [row for row in rows if not held_out(row)]
    out = {}
    for choice in ("engine", "owner", "named"):
        out[choice] = lambda answer, choice=choice: edge(answer, choice)
        for gate in ("person", "subject"):
            limit = select(tune, choice, gate)
            if limit is not None:
                out[f"{choice}, {gate} >= {limit:.2f}"] = lambda answer, choice=choice, gate=gate, limit=limit: edge(answer, choice, gate, limit)
    return out


def score_2(rows):
    return score([row for row in rows if held_out(row)], variants_2(rows))


def main():
    command, *arguments = sys.argv[1:] or ["help"]
    if command == "count":
        rows = pairs()
        for number, names in ROUNDS.items():
            size = sum(len(json.dumps(body(new, [row["old"] for row in of_new], names), sort_keys=True)) for new, of_new in groups(rows).items())
            print(f"round {number}: {len(rows)} pairs, {len(groups(rows))} Jev requests, {len(names) * len(rows)} questions, about {size // 4} tokens")
        print(f"held out: {sum(map(held_out, rows))} pairs")
    elif command == "run":
        number = int(arguments[0])
        rows = run(pairs(), noul_probe.post, ROUNDS[number])
        # One row on each line: the file stays small, and a change is easy to read.
        lines = ",\n".join(json.dumps(row, ensure_ascii=False) for row in rows)
        print(f'{{"model": "{MODEL}", "rows": [\n{lines}\n]}}')
        totals = score(rows) if number == 1 else score_2(rows)
        print(common.table(totals, list(totals[0])), file=sys.stderr)
        print(f"requests with the status 429: {noul_probe.refused[0]}", file=sys.stderr)
    elif command == "score":
        rows = json.loads(pathlib.Path(arguments[1]).read_text())["rows"]
        lines = score(rows) if arguments[0] == "1" else score_2(rows)
        print(common.table(lines, list(lines[0])))
    else:
        print(__doc__)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
