"""Compares the 4-way Choice of the engine with two Noul questions for a pair of
statements. It calls Jev (small paid requests) and changes nothing in the engine.

    Choice    the question of `crates/runtime/src/jev.rs` (prompt set `prompts-3`)
    2-Noul    `same_target` and `incompatible` in one request. Code that knows the
              event times makes the edge: `Supersedes` for two facts of different
              times, `Contradicts` if not.

The pairs are the 150 pairs of `wording_probe.py`, the pairs of the `Contradicts`
diagnosis, and a control sample of pairs that the Choice did not see as a conflict.

    python -I benchmarks/noul_probe.py run > benchmarks/analysis/noul_probe_run2.json
    python -I benchmarks/noul_probe.py score benchmarks/analysis/noul_probe_run2.json
"""

import concurrent.futures
import json
import pathlib
import sys
import threading
import time
import urllib.error
import urllib.request

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import wording_probe  # noqa: E402

NOULS = {
    "same_target": {
        "question": "Are `new_statement` and `existing_statement` about the exact same person or thing and the same attribute?",
        "true": "The two statements are about the same person or thing, and about the same attribute of it.",
        "false": "The statements are about different people, different objects or different items, or about different attributes.",
    },
    "incompatible": {
        "question": "Do `new_statement` and `existing_statement` give different or incompatible values that cannot both be true at the same time?",
        "true": "The two statements give different values, and the two values cannot be true at the same time.",
        "false": "The two statements can be true at the same time: two suggestions, two separate events, or details that agree.",
    },
}
# Written before the first answer was read. The Noul page of the TypeSafe docs gives
# 0.7 as the start value.
GRID = {
    "2-Noul, the two >= 0.70": lambda noul: min(noul.values()) >= 0.70,
    "2-Noul, the two >= 0.75": lambda noul: min(noul.values()) >= 0.75,
    "2-Noul, the two >= 0.80": lambda noul: min(noul.values()) >= 0.80,
    "2-Noul, product >= 0.50": lambda noul: noul["same_target"] * noul["incompatible"] >= 0.50,
    "2-Noul, product >= 0.60": lambda noul: noul["same_target"] * noul["incompatible"] >= 0.60,
    "2-Noul, product >= 0.70": lambda noul: noul["same_target"] * noul["incompatible"] >= 0.70,
}
RATE = 12  # requests in one second
_lock = threading.Lock()
_next = [0.0]
refused = [0]  # the `429` answers


def post(body, sort_keys):
    with _lock:
        wait = _next[0] - time.monotonic()
        _next[0] = max(_next[0], time.monotonic()) + 1 / RATE
    if wait > 0:
        time.sleep(wait)
    request = urllib.request.Request(
        "https://api.typesafe.ai/v1/systemone",
        # The engine sends the keys of each JSON object in sorted order.
        data=json.dumps(body, sort_keys=sort_keys).encode(),
        headers={
            "Authorization": "Bearer " + common.env_key("TYPESAFE_API_KEY"),
            "Content-Type": "application/json",
        },
    )
    for attempt in range(6):
        try:
            with urllib.request.urlopen(request, timeout=120) as response:
                return json.loads(response.read())["answers"]
        except urllib.error.HTTPError as error:
            if error.code == 429:
                with _lock:
                    refused[0] += 1
            elif error.code not in common.RETRY_STATUS:
                raise
        except (urllib.error.URLError, TimeoutError):
            pass
        time.sleep(min(2**attempt, 30))
    raise RuntimeError("no answer after 6 tries")


def choice(pair):
    question = {
        "type": "choice",
        "instructions": {"question": wording_probe.QUESTION, "existing_statement": pair["old"]},
        "criteria": wording_probe.ENGINE,
    }
    body = {"model": "jev-1.16.0", "state": {"new_statement": pair["new"]}, "questions": {"q0": question}}
    return post(body, sort_keys=True)["q0"]["probabilities"]


def nouls(pair, sort_keys=True):
    questions = {
        name: {
            "type": "noul",
            "instructions": {"question": text["question"], "existing_statement": pair["old"]},
            "criteria": {"true": text["true"], "false": text["false"]},
        }
        for name, text in NOULS.items()
    }
    body = {"model": "jev-1.16.0", "state": {"new_statement": pair["new"]}, "questions": questions}
    answers = post(body, sort_keys)
    return {name: answers[name]["noul"] for name in NOULS}


def pairs():
    """Each pair has `conflict`: a person said that the two cannot be true together (an
    update or a true conflict). For the control pairs it is `None`: no label."""
    out = {}

    def add(new, old, **fields):
        if (new, old) in out:
            # The same pair from two sets must have the same label.
            assert out[(new, old)]["conflict"] == fields["conflict"], (new, old)
            return
        out[(new, old)] = {"new": new, "old": old, **fields}

    conclusions = {
        group["conclusion"]["text"] for group in wording_probe.drm_mini.load(common.ROOT / "drm_distractors.jsonl", [])
    }
    for row in wording_probe.pairs():
        kind = "derived" if row["old"] in conclusions else "fact"
        add(row["new"], row["old"], set=row["set"], conflict=row["update"], same_time=False, old_kind=kind)
    for row in json.loads((common.ROOT / "analysis" / "contradicts.json").read_text()):
        add(
            row["from"]["text"],
            row["to"]["text"],
            set="diagnosis: " + ("prompts-3 edge" if row["set"] == "prompts-3" else "other edge"),
            conflict=row["label"] != "false",
            same_time=row["from"]["time"] == row["to"]["time"],
            old_kind=row["to"]["kind"],
        )
    for row in json.loads((common.ROOT / "analysis" / "noul_control_pairs.json").read_text()):
        add(row["new"], row["old"], set=row["set"], conflict=None, same_time=row["same_time"], old_kind="fact")
    return list(out.values())


def run():
    rows = pairs()
    jobs = {
        "choice": [choice, choice],
        "noul": [nouls, nouls],
        "noul_written_order": [lambda pair: nouls(pair, sort_keys=False)],
    }
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        for name, calls in jobs.items():
            results = [list(pool.map(call, rows)) for call in calls]
            for number, row in enumerate(rows):
                row[name] = [result[number] for result in results]
    return {"rate": RATE, "refused_429": refused[0], "rows": rows}


def choice_edge(row, answer):
    """The rule of the engine: an edge that takes a fact out of a context."""
    facts = row["old_kind"] == "fact" and not row["same_time"]
    if answer["supersedes"] + answer["contradicts"] >= 0.9 and answer["supersedes"] >= 0.5:
        return facts
    best = max(answer, key=answer.get)
    return best == "contradicts" and answer["contradicts"] >= 0.8


METHODS = {"Choice, the rule of the engine": ("choice", choice_edge)} | {
    name: ("noul", lambda row, answer, rule=rule: rule(answer)) for name, rule in GRID.items()
}


def score(data):
    rows = data["rows"]
    groups = {
        "labelled, old node is a fact": lambda row: row["conflict"] is not None and row["old_kind"] == "fact",
        "labelled, old node is a conclusion": lambda row: row["conflict"] is not None and row["old_kind"] != "fact",
        "control (no label)": lambda row: row["conflict"] is None,
    }
    lines = []
    for group, in_group in groups.items():
        of_group = [row for row in rows if in_group(row)]
        for name, (key, edge) in METHODS.items():
            first = [edge(row, row[key][0]) for row in of_group]
            second = [edge(row, row[key][1]) for row in of_group]
            true = sum(hit and row["conflict"] is True for hit, row in zip(first, of_group))
            wrong = sum(hit and row["conflict"] is False for hit, row in zip(first, of_group))
            positives = sum(row["conflict"] is True for row in of_group)
            lines.append(
                {
                    "pairs": f"{group} ({len(of_group)})",
                    "method": name,
                    "edges": sum(first),
                    "correct": true,
                    "wrong": wrong,
                    "precision": true / (true + wrong) if true + wrong else None,
                    "recall": true / positives if positives else None,
                    # The same request two times: how many decisions are different.
                    "flips": sum(a != b for a, b in zip(first, second)),
                }
            )
    return lines


def by_set(data):
    """The edges of each method for each set of pairs: correct + wrong (+ no label)."""
    rows = data["rows"]
    lines = []
    for name in sorted({row["set"] for row in rows}):
        for conflict in (True, False, None):
            of_set = [row for row in rows if row["set"] == name and row["conflict"] is conflict]
            if not of_set:
                continue
            label = {True: "conflict", False: "no conflict", None: "no label"}[conflict]
            line = {"set": name, "label": label, "pairs": len(of_set)}
            for method, (key, edge) in METHODS.items():
                line[method.replace("2-Noul, ", "").replace("Choice, the rule of the engine", "Choice")] = sum(
                    edge(row, row[key][0]) for row in of_set
                )
            lines.append(line)
    return lines


def main():
    command, *arguments = sys.argv[1:] or ["help"]
    if command == "run":
        print(json.dumps(run(), indent=1, ensure_ascii=False))
    elif command == "score":
        data = json.loads(pathlib.Path(arguments[0]).read_text())
        lines = score(data)
        print(common.table(lines, list(lines[0])))
        sets = by_set(data)
        print("\n" + common.table(sets, list(sets[0])))
        print(f"\n{data['rate']} requests in one second, {data['refused_429']} answers with status 429")
    else:
        print(__doc__)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
