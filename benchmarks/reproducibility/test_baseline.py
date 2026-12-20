"""Check the reference independently of a local engine installation."""

import pytest

from .baseline import FIXTURES, compare, sessions
from .reference import check_reference, rebuild


@pytest.mark.parametrize("case", FIXTURES["cases"].values())
def test_reference_matches_hand_labels(case):
    assert check_reference(case) == case["expected"]


def test_reference_rejects_stale_implementation():
    def faulty(source, prefix):
        return rebuild(source, prefix[:1])

    with pytest.raises(ValueError, match="hand-labeled"):
        check_reference(FIXTURES["cases"]["B1"], faulty)


def test_sessions_withhold_expected_values_and_reopen_once():
    for name in ["B1", "B3"]:
        first, rest = sessions(FIXTURES["cases"][name])
        assert set(first) == {"source", "steps"}
        assert set(rest) == {"steps"}
        assert rest["steps"][0]["factor"] == 3


def test_known_discrepancy_is_separate_from_baseline_drift():
    case = FIXTURES["cases"]["B1"]
    read = dict(kind="field", field="price", document="orders", record="A")
    node = dict(key=dict(name="total"), value=200, manifest=[read])
    row = dict(context=dict(active_nodes=[node]), dirty=[], value=200)
    rows = [dict(row, calls=1), dict(row, calls=0, renamed=300)]
    result = compare("B1", rows, check_reference(case), case["baseline"])
    assert result["matches_baseline"]
    assert result["value_mismatches"] == [1]
    read["field"] = "other"
    assert not compare("B1", rows, check_reference(case), case["baseline"])["matches_baseline"]
