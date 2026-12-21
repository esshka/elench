"""Offline checks for the portable experiment."""

import json

import pytest

from .portable import inventory
from .portable_control import order


def test_rotation_balances_positions():
    names = set(order(0))
    for column in zip(*(order(i) for i in range(5)), strict=True):
        assert len(column) == len(names) and set(column) == names


def test_inventory_detects_wrong_length(tmp_path):
    folder = tmp_path / "objects"
    folder.mkdir()
    (folder / "one").write_bytes(b"value")
    body = {
        "selected": list(range(10)),
        "evidence": list(range(43)),
        "objects": {"one": {"bytes": 5}},
    }
    raw = json.dumps({"id": "lock", "body": body}).encode()
    (tmp_path / "context.lock").write_bytes(raw)
    assert inventory(tmp_path) == ("lock", len(raw), {"one": 5})
    (folder / "one").write_bytes(b"broken")
    with pytest.raises(AssertionError):
        inventory(tmp_path)


def test_report_rejects_missing_checks_and_different_locks():
    from .portable_report import PORTABLE, SIZES, STAGES, validate

    def sample(stage):
        data = {"a": "first", "b": "second", "damage_checks": 6}
        for metric in PORTABLE:
            if stage == "capture" and metric.startswith(("verify", "replay")):
                continue
            if stage in ("capture", "verify") and metric.startswith(("rebuild", "current", "diff")):
                continue
            data[metric] = 1
        return data

    series = {n: {s: [sample(s) for _ in range(5)] for s in STAGES} for n in SIZES}
    validate(series)
    last = series["1000000"]["cli"][-1]
    last["a"] = "another"
    with pytest.raises(ValueError, match="deterministic"):
        validate(series)
    last["a"] = "first"
    del last["rebuild_ms"]
    with pytest.raises(ValueError, match="rebuild_ms"):
        validate(series)


def test_pack_inventory_and_performance_matrix(tmp_path):
    from .portable import PERFORMANCE, SIZES
    from .portable_report import ARCHIVE, PORTABLE, validate_performance

    pack = tmp_path / "objects.pack"
    pack.write_bytes(b"ELP1data")
    body = {
        "selected": list(range(10)),
        "evidence": list(range(43)),
        "objects": {"one": {"bytes": 4}},
    }
    raw = json.dumps({"id": "lock", "body": body}).encode()
    (tmp_path / "context.lock").write_bytes(raw)
    assert inventory(tmp_path) == ("lock", len(raw), {"one": 4})
    pack.write_bytes(b"ELP1data!")
    with pytest.raises(AssertionError):
        inventory(tmp_path)

    def sample(stage):
        row = dict.fromkeys(PORTABLE, 1)
        row.update(
            a="a",
            b="b",
            shared=78,
            objects=86,
            object_bytes=28214,
            new_bytes=5011,
            files=87 if stage in PERFORMANCE[:2] else 2,
            manifest_bytes=25383,
            damage_checks=6,
            open_create_ms=2,
        )
        if stage in PERFORMANCE[3:]:
            row.update(dict.fromkeys(ARCHIVE, 1))
            row.update(initial={"objects": 86, "bytes": 28214}, added={"objects": 8, "bytes": 5011})
        return row

    series = {str(n): {s: [sample(s) for _ in range(5)] for s in PERFORMANCE} for n in SIZES}
    validate_performance(series)
    series["1000000"]["edits"][2]["added"]["objects"] += 1
    with pytest.raises(ValueError, match="reuse"):
        validate_performance(series)
