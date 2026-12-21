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
    original = compatible.read_bytes()
    with pytest.raises(RuntimeError):
        Engine.local(compatible, strict=True)
    assert compatible.read_bytes() == original
    with Engine.local(compatible) as db:
        assert db.field("orders", "A", "price") == 200


def test_registration_change_blocks_index_nested_reads_and_context(tmp_path):
    path = tmp_path / "orders"

    def register(db, multiplier):
        @db.derived(version="1")
        def subtotal(ctx, row):
            return ctx.record("orders", row).price * multiplier

        @db.derived(version="1")
        def bill(ctx, row):
            return ctx.output("subtotal", row) + 5

        return bill

    with Engine.local(path, strict=True) as db:
        db.ingest("orders", [{"id": "A", "price": 100}, {"id": "B", "price": 110}])
        bill = register(db, 2)
        db.sync_definitions()
        assert [bill("A"), bill("B")] == [205, 225]
        old_head = db.head_generation()
        old = db.record_id("bill", "A")
        assert len(old) == 64
        assert len(db.manifest("bill", "A")) == 1
    with Engine.local(path, strict=True) as db:
        with pytest.raises(RuntimeError, match="sync_definitions"):
            db.get("bill", "A")
        bill = register(db, 3)
        with pytest.raises(RuntimeError, match="sync_definitions"):
            bill("A")
        assert not db.is_loaded()
        with pytest.raises(RuntimeError, match="sync_definitions"):
            db.patch("orders", "A", {"price": 120}, recompute=True)
        assert db.head_generation() == old_head
        with pytest.raises(RuntimeError, match="sync_definitions"):
            db.build_context_lock()
        assert db.sync_definitions() == old_head + 1
        assert len(db.dirty_derived()) == 4
        assert db.sync_definitions() == old_head + 1
        assert bill("A") == 305
        db.recompute_dirty()
        assert bill("B") == 335
        assert db.record_id("bill", "A") != old
        db.rollback(old_head)
        assert db.record_id("bill", "A") == old
        with pytest.raises(RuntimeError, match="sync_definitions"):
            bill("A")
    with Engine.local(path, strict=True) as db:
        bill = register(db, 2)
        assert bill("A") == 205
        assert db.sync_definitions() == old_head
        assert not db.is_loaded()
        db.patch("orders", "A", {"price": 120}, recompute=True)
        assert not db.is_loaded()
        assert bill("A") == 245
        assert db.record_id("bill", "A") != old


def test_strict_capture_changes_and_missing_implementation(tmp_path):
    path = tmp_path / "data"
    with Engine.local(path, strict=True) as db:
        db.ingest("d", [{"id": "a", "price": 100}])
        with pytest.raises(ValueError, match="version"):
            db.derived(lambda ctx: 1)
        config = {"factor": 2}

        @db.derived(version="1", config=config)
        def price(ctx):
            return ctx.record("d", "a").price * config["factor"]

        db.sync_definitions()
        assert price() == 200
        config["factor"] = 3
        with pytest.raises(RuntimeError, match="sync_definitions"):
            price()
        db.sync_definitions()
        assert price() == 300
    with Engine.local(path, strict=True) as db:
        with pytest.raises(RuntimeError, match="sync_definitions"):
            db.sync_definitions()


def test_import_requires_explicit_refresh(tmp_path):
    from elench import LocalEngine

    old, new = tmp_path / "legacy", tmp_path / "new"
    with Engine.local(old) as db:
        db.ingest("d", [{"id": "a", "x": 10}])

        @db.derived
        def total(ctx):
            return ctx.record("d", "a").x * 2

        assert total() == 20
    before = old.read_bytes()
    LocalEngine.convert(old, new)
    assert old.read_bytes() == before
    with Engine.local(new, strict=True) as db:
        assert db.record_id("total") is None
        with pytest.raises(RuntimeError, match="sync_definitions"):
            db.get("total")

        @db.derived(version="2")
        def total(ctx):
            return ctx.record("d", "a").x * 3

        db.sync_definitions()
        assert db.record_id("total") is None
        assert total() == 30
        assert db.record_id("total") is not None
        db.rollback(2)
        with pytest.raises(RuntimeError, match="sync_definitions"):
            total()


def test_strict_cutoff_tracks_evidence_and_defers_refresh(tmp_path):
    with Engine.local(tmp_path / "db", strict=True) as db:
        db.ingest("d", [{"id": "a", "choice": "x", "x": 7, "y": 7}])

        @db.derived(version="1")
        def pick(ctx):
            row = ctx.record("d", "a")
            return row[row.choice]

        @db.derived(version="1")
        def parent(ctx):
            return ctx.output("pick") * 2

        db.sync_definitions()
        assert parent() == 14
        old = db.record_id("parent")
        db.patch("d", "a", {"choice": "y"})
        assert len(db.dirty_derived()) == 2
        db.recompute_dirty()
        assert parent() == 14
        assert db.record_id("parent") != old
        assert db.patch("d", "a", {"x": 9})["dirty"] == []
        db.patch("d", "a", {"y": 9}, recompute=True)
        assert parent() == 18


def test_helper_change_and_abort_leave_old_records_intact(tmp_path):
    with Engine.local(tmp_path / "db", strict=True) as db:
        db.ingest("d", [{"id": "a", "x": 4}])

        def original(value):
            return 20 // value

        helper = original

        @db.derived(version="1")
        def total(ctx):
            return helper(ctx.record("d", "a").x)

        db.sync_definitions()
        assert total() == 5
        old = db.record_id("total")
        head = db.head_generation()
        with pytest.raises(ZeroDivisionError):
            db.patch("d", "a", {"x": 0}, recompute=True)
        assert db.field("d", "a", "x") == 4
        assert db.head_generation() == head and db.record_id("total") == old

        def replacement(value):
            return 40 // value

        helper = replacement
        with pytest.raises(RuntimeError, match="sync_definitions"):
            total()
        db.sync_definitions()
        assert total() == 10
        assert db.record_id("total") != old


def test_strict_default_and_membership_tracking(tmp_path):
    with Engine.local(tmp_path / "db", strict=True) as db:
        db.ingest("d", [{"id": "a"}])

        @db.derived(version="1")
        def combined(ctx):
            return [ctx.keys("d"), ctx.record("d", "a").get("x", "missing")]

        db.sync_definitions()
        assert combined() == [["a"], "missing"]
        db.ingest("d", [{"id": "a", "x": None}, {"id": "b"}])
        assert combined() == [["a", "b"], None]
        db.ingest("d", [{"id": "a", "x": 7}])
        assert combined() == [["a"], 7]
