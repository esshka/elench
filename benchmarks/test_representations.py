"""Offline checks of the paired retrieval test."""

import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import representations as r  # noqa: E402


def test_each_question_finds_one_output_from_the_current_sources():
    # Decode the question directly. Do not use the target slot to find the answer.
    for group in r.GROUPS:
        for n in range(20):
            move, keep = r.challenge(group, n, 0, 0, 1)
            assert move[0]["nodes"] == keep[0]["nodes"]
            assert move[0]["queries"] == keep[0]["queries"]
            assert move[1]["gold"] != keep[1]["gold"]
            for case, key in (move, keep):
                assert "gold" not in case and "world" not in case
                fields = case["queries"][0].split(" with ")[1][:-1].split(", ")
                needed = set()
                for field in fields:
                    if " as " in field:
                        value, role = field.split(" as ")
                    else:
                        role, value = field.split()
                    needed.add(f"{role}: {value}")
                nodes = case["nodes"]
                updates = dict(case["edits"])
                matches = []
                for output in case["outputs"]:
                    leaves = [i for i in r.pilot.required(nodes, output) if not nodes[i][1]]
                    facts = {updates.get(i, nodes[i][0]) for i in leaves}
                    if needed <= facts:
                        matches.append(output)
                assert matches == [key["gold"]]


def test_balanced_forms_and_unseen_seed():
    for group in r.GROUPS:
        keys = [next(r.challenge(group, n, 0, 0, 1))[1] for n in range(20)]
        assert sum(key["reverse"] for key in keys) == 10
        assert sum(key["opaque"] for key in keys) == 10
        assert next(r.challenge(group, 0, 0, 0, 1)) != next(r.challenge(group, 0, 1, 0, 1))


def test_interval_uses_the_supplied_groups():
    candidate = {("one", 0): 1, ("two", 0): 1}
    baseline = dict.fromkeys(candidate, 0)
    assert r.pilot.interval(candidate, baseline, ("one", "two"), 62) == [100.0, 100.0]
