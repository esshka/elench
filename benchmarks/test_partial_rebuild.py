"""Offline checks of the comparison of the two rebuilds."""

import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import partial_rebuild  # noqa: E402


def test_the_subjects_of_a_memory_are_different_and_fixed():
    rows = partial_rebuild.subjects(1, 48)
    assert rows == partial_rebuild.subjects(1, 48) != partial_rebuild.subjects(2, 48)
    texts = [text for row in rows for text in [*row["facts"], row["updates"][0]["text"], *(one["text"] for one in row["derived"])]]
    assert len(set(texts)) == len(texts)


def test_each_arm_counts_its_rebuilds(tmp_path):
    memory = partial_rebuild.run_memory(tmp_path, 3, 5, 0)
    stale = sum(row["depth"] for row in partial_rebuild.subjects(0, 3))
    assert [row["calls"] for row in memory["none"]] == [0, 0, 0]
    assert not any(row["found"] or row["old"] for row in memory["none"])
    assert [row["calls"] for row in memory["all"]] == [stale] * 3
    assert all(row["found"] and row["listed"] == 0 for row in memory["all"])
    for arm in ("ids", "first-1", "first-3"):
        calls = [row["calls"] for row in memory[arm]]
        assert calls == sorted(calls) and 0 < calls[-1] <= stale
    line = partial_rebuild.summary([memory], 3, 5)[1]
    assert (line["arm"], line["questions"], line["calls, all subjects"]) == ("all", 3, stale)
