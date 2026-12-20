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
