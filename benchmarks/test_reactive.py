"""Checks of the offline reactive retrieval pilot."""

import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import reactive as r  # noqa: E402


def test_a_pair_changes_the_goal_only_in_one_world():
    for group in r.GROUPS:
        for n in range(20):
            (move, changed), (keep, same) = r.pair(group, n, 0, 0, 1)
            assert move["nodes"] == keep["nodes"]
            assert move["queries"] == keep["queries"]
            assert "gold" not in move and "gold" not in keep
            assert changed["gold"] != same["gold"]
            for case, key in ((move, changed), (keep, same)):
                nodes = case["nodes"]
                assert all(all(j < i for j in deps) for i, (_, deps) in enumerate(nodes))
                after = dict(case["edits"])

                def sources(output, edits):
                    return sorted(edits.get(i, nodes[i][0]) for i in r.required(nodes, output) if not nodes[i][1])

                before = sources(same["gold"], {})
                assert [i for i in case["outputs"] if sources(i, after) == before] == [key["gold"]]
                assert len(r.required(nodes, key["gold"])) == key["depth"] + 2


def test_the_score_requires_both_worlds_and_the_whole_manifest():
    rows = []
    for case, key in r.pair("shift", 0, 0, 0, 1):
        gold = key["gold"]
        complete = sorted(r.required(case["nodes"], gold))
        active = complete if key["world"] == "move" else [gold]
        row = r.evaluate(case, key, {name: dict(top=[gold], active=active) for name in r.METHODS})
        rows.append(row)
        assert row["methods"]["walk"]["rank"] == 1
    assert r.paired(rows, "walk") == {("shift", 0): 0}


def test_time_includes_the_write_and_all_reads_but_not_the_initial_build():
    rounds = [[50000, 2000, [(500, 1000), (1000, 3000)]]]
    assert r.timings(rounds) == dict(
        build_us=50, write_us=2, search_us=0.75, read_us=2, p95_read_us=3, total_us=6
    )
