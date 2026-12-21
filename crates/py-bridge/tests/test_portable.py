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


def test_shared_versions_survive_without_archive(tmp_path):
    from elench import LockArchive

    archive = tmp_path / "locks.redb"
    dest = tmp_path / "transfer"
    keys = [{"kind": "output", "name": "bill", "arg": "A"}]
    with Engine.local(tmp_path / "source", strict=True) as db, LockArchive(archive) as shared:
        bill = register(db, 2)
        db.sync_definitions()
        db.ingest("orders", [{"id": "A", "price": 100}])
        assert bill("A") == 205
        a = db.save_context(shared, keys=keys)
        db.patch("orders", "A", {"price": 105}, recompute=True)
        b = db.save_context(shared, keys=keys)
        assert a["id"] != b["id"]
        assert 0 < b["added"]["objects"] < a["added"]["objects"]
        assert db.save_context(shared, keys=keys)["added"] == {"objects": 0, "bytes": 0}
    with LockArchive(archive) as other:
        other.export(a["id"], dest)
        with pytest.raises(RuntimeError):
            other.export(b["id"], dest)
    archive.unlink()
    assert LocalEngine.replay(dest, expect=a["id"])["active_nodes"][0]["value"] == 205


def test_explanation_and_redaction(tmp_path):
    a, b = tmp_path / "a", tmp_path / "b"
    keys = [{"kind": "output", "name": "bill", "arg": "A"}]
    with Engine.local(tmp_path / "orders", strict=True) as db:
        bill = register(db, 2)
        db.sync_definitions()
        db.ingest("orders", [{"id": "A", "price": 100}])
        assert bill("A") == 205
        db.capture_context(a, keys=keys)
        db.patch("orders", "A", {"price": 110})
        dirty = db.why_dirty("bill", "A")
        assert dirty["dirty"] and [k["name"] for k in dirty["path"]] == ["total", "bill"]
        db.recompute_dirty()
        assert not db.why_dirty("bill", "A")["dirty"]
        current = db.capture_context(b, keys=keys)
        why = db.why(b, "bill", "A", expect=current, before=a)
        assert why["reason"] == "source"
        assert [k.get("field", k.get("name")) for k in why["path"]] == ["price", "total", "bill"]
        summary = db.inspect_lock(b, redact=True)
        assert summary["id"] != current and summary["replayable"] is False
        assert db.inspect_lock(b)["id"] == current
        with pytest.raises(RuntimeError):
            db.verify(b, expect=summary["id"])
        trace = tmp_path / "thin"
        saved = db.capture_selection(trace, scope="decision")
        assert db.inspect_selection(trace, expect=saved)["decision_only"]
        assert db.rebuild_selection(trace, scope="decision") == db.replay_selection(trace)
        with pytest.raises(RuntimeError, match="unsupported"):
            db.rebuild_selection(trace, scope="full")
        assert not db.diff_selection(trace, trace)["render_changed"]
