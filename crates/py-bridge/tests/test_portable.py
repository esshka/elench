"""A historical rebuild must use the approved artifact and frozen input."""

import pytest
from elench import Engine, LocalEngine


def register(db, factor):
    @db.derived(version="1")
    def total(ctx, row):
        return ctx.record("orders", row).price * factor

    @db.derived(version="1")
    def bill(ctx, row):
        return ctx.output("total", row) + 5

    return bill


def test_rebuild_with_explicit_registry(tmp_path):
    path = tmp_path / "orders"
    a = tmp_path / "a"
    b = tmp_path / "b"
    keys = [{"kind": "output", "name": "bill", "arg": "A"}]
    with Engine.local(path, strict=True) as db:
        db.ingest("orders", [{"id": "A", "price": 100}])
        bill = register(db, 2)
        db.sync_definitions()
        assert bill("A") == 205
        lock = db.capture_context(a, keys=keys)
    with Engine.local(path, strict=True) as db:
        register(db, 2)
        assert db.capture_context(tmp_path / "indexed", keys=keys) == lock
        assert db.check_current(a)["current"]
        assert not db.is_loaded()
    with Engine.local(path, strict=True) as db:
        bill = register(db, 3)
        with pytest.raises(RuntimeError, match="sync_definitions"):
            db.capture_context(b)
        db.sync_definitions()
        db.recompute_dirty()
        assert bill("A") == 305
        db.capture_context(b, keys=keys)
        head = db.head_generation()
        assert not db.check_current(a)["current"]
        assert db.check_current(b)["current"]
        assert db.diff(a, b)["changes"][0]["reason"] == "definition"
        with pytest.raises(RuntimeError, match="unsupported"):
            db.rebuild(a)
        assert db.rebuild(b) == db.replay(b)
        assert db.head_generation() == head
    path.unlink()
    assert LocalEngine.verify(a, expect=lock) == lock
    with Engine.local(tmp_path / "empty", strict=True) as registry:
        with pytest.raises(RuntimeError, match="unsupported"):
            registry.rebuild(a)
        register(registry, 2)
        restored = registry.rebuild(a, expect=lock)
        assert restored == LocalEngine.replay(a)
        assert restored["active_nodes"][0]["value"] == 205
        assert registry.head_generation() is None
    with pytest.raises(RuntimeError):
        LocalEngine.replay(a, expect="wrong")
