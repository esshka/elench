"""Scores candidate rules for a `Contradicts` edge on the stores and the Jev answers of
completed runs. It makes no paid request. The rules are frozen here before a person
writes the labels.

    # 1. The stores of a run and the question of each store, as the input of the tool:
    python -I benchmarks/contradicts_rules.py inputs RUN FOLDER > inputs.json
    cargo run --release -p elench-runtime --example conflict_probe -- inputs.json > probe.jsonl
    # 2. One row for each `Contradicts` edge, for labels by a person:
    python -I benchmarks/contradicts_rules.py collect RUN probe.jsonl > rows.json
    # 3. The tables, after a person set `label`, `dropped_has_answer` and `set` (the
    #    prompt set of Jev that gave the answers):
    python -I benchmarks/contradicts_rules.py score benchmarks/analysis/contradicts.json

`FOLDER` is the name of one folder in `stores/` or `drm_stores/` of the run.
"""

import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402

# The labels of a person for an edge.
UPDATE = "update"  # the newer fact replaces the older fact: the older fact must go
CONFLICT = "conflict"  # the two facts cannot be true together, and no one is newer
FALSE = "false"  # the two facts can be true together: no fact must go


def same_time(row):
    return row["from"]["time"] == row["to"]["time"]


def to_assistant(row):
    """The older statement is advice of the assistant, not a state of the user."""
    return common.about_assistant(row["to"]["text"])


def facts(row):
    return row["from"]["kind"] == "fact" and row["to"]["kind"] == "fact"


# Frozen on 2026-12-05, before the labels. Each rule tells if the pair gets the edge.
# The stores are from the engine with the limit 0.50. After this diagnosis, the default
# of the engine became 0.80 (`contradicts_threshold`).
EDGE_RULES = {
    "contradicts >= 0.50 (the engine of the stores)": lambda row: True,
    "contradicts >= 0.60": lambda row: row["contradicts"] >= 0.60,
    "contradicts >= 0.70": lambda row: row["contradicts"] >= 0.70,
    "contradicts >= 0.80": lambda row: row["contradicts"] >= 0.80,
    "contradicts >= 0.90": lambda row: row["contradicts"] >= 0.90,
    "no edge for two facts of the same event time": lambda row: not (facts(row) and same_time(row)),
    "no edge to a statement of the assistant": lambda row: not to_assistant(row),
    "the two structural rules together": lambda row: not (facts(row) and same_time(row)) and not to_assistant(row),
}
# Which fact stays when the two are candidates for a question.
KEEP_RULES = ("weight, newer in a margin of 0.1 (the engine at this time)", "the newer fact, always")


def inputs(run, folder):
    base = common.RUNS / run
    cache = str((base / "api_cache.redb").resolve())
    out = []
    if (base / "stores" / folder).exists():
        questions = {}
        for line in (base / "longmemeval_items.jsonl").read_text().splitlines():
            row = json.loads(line)
            questions[row["question_id"]] = row["question"]
        for store in sorted((base / "stores" / folder).glob("*-elench.redb")):
            name = store.name.split("-")[0]
            out.append({"store": str(store.resolve()), "cache": cache, "query": questions[name], "top_k": 10})
    else:
        items = [json.loads(line) for line in (base / "drm_mini_items.jsonl").read_text().splitlines()]
        for row in items:
            if row["mode"] != "elench":
                continue
            store = base / "drm_stores" / folder / f"{row['id']}-elench.redb"
            for key in ("source", "derived"):
                out.append({"store": str(store.resolve()), "cache": cache, "query": row[key]["question"], "top_k": 5})
    return out


def collect(run, probe_file):
    """One row for each `Contradicts` edge and each question of its store."""
    rows = []
    for line in pathlib.Path(probe_file).read_text().splitlines():
        probe = json.loads(line)
        dropped = {pair["dropped"]: pair["kept"] for pair in probe["dropped"]}
        for edge in probe["edges"]:
            if edge["kind"] != "contradicts":
                continue
            ends = (edge["from"], edge["to"])
            ids = {node["id"] for node in ends}
            gone = [node["id"] for node in ends if dropped.get(node["id"]) in ids]
            answer = (edge["answer"] or {}).get("probabilities") or {}
            rows.append(
                {
                    "run": run,
                    "store": pathlib.Path(probe["store"]).name.removesuffix("-elench.redb"),
                    "question": probe["query"],
                    "from": edge["from"],
                    "to": edge["to"],
                    **{name: round(answer.get(name, float("nan")), 4) for name in ("contradicts", "supersedes", "supports", "unrelated")},
                    # The relevance of each fact for the question, or `None` if the fact
                    # is not a candidate.
                    "relevance_from": probe["relevance"].get(edge["from"]["id"]),
                    "relevance_to": probe["relevance"].get(edge["to"]["id"]),
                    "dropped": gone[0] if gone else None,
                    "label": None,
                    "dropped_has_answer": None,
                }
            )
    return rows


def newer(row):
    return max((row["from"], row["to"]), key=lambda node: node["time"])


def drops(row, keep_rule):
    """The id of the fact that goes out of the context, or `None`."""
    if row["dropped"] is None:
        return None
    if keep_rule == KEEP_RULES[0] or same_time(row) or not facts(row):
        return row["dropped"]
    ids = {row["from"]["id"], row["to"]["id"]}
    return (ids - {newer(row)["id"]}).pop()


def is_good_drop(row, dropped):
    """Only the older fact of a true update must go."""
    return row["label"] == UPDATE and dropped != newer(row)["id"]


def score(rows):
    lines = []
    for keep_rule in KEEP_RULES:
        for name, rule in EDGE_RULES.items():
            edges = [row for row in rows if rule(row)]
            out = [(row, drops(row, keep_rule)) for row in edges]
            out = [(row, dropped) for row, dropped in out if dropped]
            # A store with two questions has two rows for one edge.
            unique = {(row["store"], row["from"]["id"], row["to"]["id"]): row["label"] for row in edges}
            lines.append(
                {
                    "edge rule": name,
                    "kept fact": keep_rule.split(" (")[0],
                    "edges": len(unique),
                    "true updates": sum(label == UPDATE for label in unique.values()),
                    "true conflicts": sum(label == CONFLICT for label in unique.values()),
                    "false": sum(label == FALSE for label in unique.values()),
                    "drops": len(out),
                    "good drops": sum(is_good_drop(row, dropped) for row, dropped in out),
                    "bad drops": sum(not is_good_drop(row, dropped) for row, dropped in out),
                    # For the drops of the stores, a person said if the dropped fact
                    # had the answer. For the other kept-fact rule, this is not known.
                    "bad drops with the answer": sum(
                        bool(row["dropped_has_answer"]) and not is_good_drop(row, dropped) and dropped == row["dropped"]
                        for row, dropped in out
                    ),
                }
            )
    return lines


def main():
    command, *arguments = sys.argv[1:] or ["help"]
    if command == "inputs":
        print(json.dumps(inputs(*arguments)))
    elif command == "collect":
        print(json.dumps(collect(*arguments), indent=1, ensure_ascii=False))
    elif command == "score":
        rows = json.loads(pathlib.Path(arguments[0]).read_text())
        # One table for each prompt set of Jev: the answers of two sets do not mix.
        for name in sorted({row["set"] for row in rows}):
            lines = score([row for row in rows if row["set"] == name])
            print(f"\n{name}\n" + common.table(lines, list(lines[0])))
    else:
        print(__doc__)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
