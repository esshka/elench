import pytest

from .selection import ARMS, LIMIT, SELECTION, SIZES
from .selection_report import validate_selection, validate_snapshots


def fixture():
    series = {}
    for n in SIZES:
        stages = series[str(n)] = {}
        for s, m in ARMS:
            stages.setdefault(s, {})[m] = [
                dict(selected=n, bytes=10, digest="original", select_ms=1, open_ms=1, peak_mib=1)
                for _ in range(5)
            ]
    transfers = [
        dict(
            export=dict(id="a"),
            decision=dict(id="a", digest="original"),
            full=dict(id="a", digest="original"),
            bytes=123,
        )
        for _ in range(5)
    ]
    return dict(
        series=series, transfers=transfers, sha256=dict(zip(SELECTION, range(4))), limit_s=LIMIT
    )


def test_reject_changed_bytes_timeouts_and_missing_modes():
    data = fixture()
    validate_selection(data)
    final = data["series"]["1000000"]["rebuild"]
    final["render"][2]["digest"] = "other"
    with pytest.raises(ValueError, match="render changed"):
        validate_selection(data)
    final["render"][2] = {"timeout_s": 120, "peak_mib": 14}
    with pytest.raises(ValueError, match="timeout"):
        validate_selection(data)
    del final["render"]
    with pytest.raises(ValueError, match="incomplete"):
        validate_selection(data)


def test_reject_different_offline_bundle():
    data = fixture()
    data["transfers"][-1]["full"]["id"] = "b"
    with pytest.raises(ValueError, match="offline"):
        validate_selection(data)


def test_snapshots_require_identical_output_and_explicit_limit_failures():
    data = fixture()
    result = {
        "series": {
            str(n): [
                dict(selected=n, digest="original", full_ms=1, decision_ms=1, peak_mib=1)
                for _ in range(5)
            ]
            for n in SIZES
        },
        "limits": {str(n): {"refused": "too large"} for n in SIZES[1:]},
    }
    validate_snapshots(result, data)
    result["series"]["100000"][3]["digest"] = "other"
    with pytest.raises(ValueError, match="snapshot repeat"):
        validate_snapshots(result, data)
    del result["limits"]["1000000"]
    with pytest.raises(ValueError, match="missing snapshot"):
        validate_snapshots(result, data)
