"""Strict stores use a separate file and explicit registration."""

import pytest
from elench import Engine


def test_strict_open_never_converts_in_place(tmp_path):
    path = tmp_path / "strict.redb"
    with Engine.local(path, strict=True) as db:
        db.ingest("orders", [{"id": "A", "price": 100}])
    with pytest.raises(RuntimeError):
        Engine.local(path)
    with Engine.local(path, strict=True) as db:
        assert db.field("orders", "A", "price") == 100
        assert not db.is_loaded()

    compatible = tmp_path / "old.redb"
    with Engine.local(compatible) as db:
        db.ingest("orders", [{"id": "A", "price": 200}])
    with pytest.raises(RuntimeError):
        Engine.local(compatible, strict=True)
    with Engine.local(compatible) as db:
        assert db.field("orders", "A", "price") == 200
