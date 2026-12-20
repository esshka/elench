"""Public local API. These tests need no service or model credentials."""

import subprocess
import sys
from pathlib import Path

import pytest

import elench


def output(engine, name):
    return next(
        node for node in engine.build_context_lock()["active_nodes"] if node["key"].get("name") == name
    )


def test_dynamic_manifest_early_cutoff_and_rollback(tmp_path):
    path = tmp_path / "local.redb"
    with elench.Engine.local(path) as engine:
        calls = []

        @engine.derived
        def bill(ctx):
            calls.append("bill")
            return ctx.record("rates", ctx.record("orders", "o").tier).price

        @engine.derived
        def total(ctx):
            calls.append("total")
            return ctx.output("bill") * 2

        def rates(a, b):
            return [{"id": "a", "price": a}, {"id": "b", "price": b}]

        engine.ingest_many({"orders": [{"id": "o", "tier": "a"}], "rates": rates(10, 10)})
        assert total() == 20
        assert calls == ["total", "bill"]
        before = engine.head_generation()
        initial = output(engine, "bill")
        assert engine.ingest("rates", rates(10, 10)[::-1])["changed"] == []
        assert total() == 20 and engine.head_generation() == before
        calls.clear()
        engine.ingest("orders", [{"id": "o", "tier": "b"}])
        assert [k["name"] for k in engine.dirty_derived()] == ["bill", "total"]
        with pytest.raises(RuntimeError, match="recompute"):
            engine.get("total")
        assert not any(n["key"]["kind"] == "output" for n in engine.build_context_lock()["active_nodes"])
        engine.recompute_dirty()
        assert calls == ["bill"]
        assert output(engine, "bill")["id"] == initial["id"]
        assert engine.manifest("bill") != initial["manifest"]
        assert engine.ingest("rates", rates(50, 10))["dirty"] == []
        engine.ingest("rates", rates(50, 11))
        assert total() == 22
        assert engine.head_generation() > before
        engine.rollback(before)
        assert total() == 20
        assert engine.manifest("bill") == initial["manifest"]
        assert engine.ingest("rates", rates(10, 42))["dirty"] == []
    with pytest.raises(RuntimeError, match="closed"):
        bill()
    with pytest.raises(RuntimeError, match="LocalEngine"):
        elench.Engine.with_mocks(str(path))


def test_observe_missing_null_and_membership(tmp_path):
    with elench.Engine.local(tmp_path / "docs") as engine:

        @engine.derived
        def collect(ctx):
            return [ctx.record("d", k).get("price", "missing") for k in ctx.keys("d")]

        assert collect() == []
        engine.ingest("d", [{"id": "b", "price": None}, {"id": "a"}])
        assert collect() == ["missing", None]
        assert engine.keys("d") == ["a", "b"]
        assert engine.field("d", "a", "price", 9) == 9
        assert engine.field("d", "b", "price", 9) is None
        engine.ingest("d", [{"id": "a", "price": 0}])
        assert collect() == [0]
        engine.ingest("d", [])
        assert collect() == []
        engine.ingest("d", [{"id": "a", "price": 0}])
        assert collect() == [0]


def test_atomic_callback_failure_and_cycle(tmp_path):
    with elench.Engine.local(tmp_path / "docs") as engine:
        saved = []
        engine.ingest("d", [{"id": "a", "price": 1}])

        @engine.derived
        def child(ctx):
            saved.append(ctx)
            return ctx.record("d", "a").price

        @engine.derived
        def bad(ctx):
            ctx.output("child")
            raise ArithmeticError("broken")

        @engine.derived
        def cycle(ctx):
            return ctx.output("cycle")

        @engine.derived
        def untracked(ctx):
            return 1

        @engine.derived
        def bypass(ctx):
            return engine.field("d", "a", "price")

        with pytest.raises(ArithmeticError, match="broken"):
            bad()
        with pytest.raises(KeyError):
            engine.get("child")
        with pytest.raises(RuntimeError, match="not active"):
            saved[0].keys("d")
        for function, message in ((cycle, "cycle"), (untracked, "manifest"), (bypass, "read context")):
            with pytest.raises(RuntimeError, match=message):
                function()
        assert engine.head_generation() == 1
        assert child() == 1


@pytest.mark.parametrize(
    "suffix, text",
    [
        ("json", '[{"id":"A","value":3}]'),
        ("md", "| id | value |\n| --- | --- |\n| A | 3 |"),
        ("csv", "id,value\nA,3\n"),
        ("yaml", '- id: "A"\n  value: 3\n'),
    ],
)
def test_ingest_document(tmp_path, suffix, text):
    file = tmp_path / ("items." + suffix)
    file.write_text(text, encoding="utf-8")
    with elench.Engine.local(tmp_path / "data") as engine:
        engine.ingest_document(file)
        assert engine.field("items", "A", "value") == 3
        assert engine.ingest("items", [{"value": 3, "id": "A"}])["changed"] == []
        file.write_text(text.replace("3", "5"), encoding="utf-8")
        assert len(engine.ingest_document(file)["changed"]) == 1
        assert engine.field("items", "A", "value") == 5


def test_bad_snapshot_does_not_replace_good_data(tmp_path):
    with elench.Engine.local(tmp_path / "local") as engine:
        engine.ingest("d", [{"id": "1", "price": 2}])
        with pytest.raises(ValueError, match="duplicate"):
            engine.ingest_many({"d": [], "other": [{"id": "2"}, {"id": "2"}]})
        for name, text in [
            ("d.json", '[{"id":"x","val":1,"val":2}]'),
            ("d.csv", "id,p,p\nx,1,2"),
            ("d.yaml", "- id: a\n  p: &bad"),
        ]:
            file = tmp_path / name
            file.write_text(text, encoding="utf-8")
            with pytest.raises(ValueError):
                engine.ingest_document(file)
        assert engine.head_generation() == 1
        assert engine.field("d", "1", "price") == 2


def test_a_new_process_restores_dependencies_without_keys(tmp_path):
    path = tmp_path / "memory.redb"
    first = """
import elench, sys
with elench.Engine.local(sys.argv[1]) as e:
    @e.derived
    def price(ctx, key):
        return ctx.record("products", key).get("discount", 0)
    e.ingest("products", [{"id":"item"}])
    assert price("item") == 0
"""
    second = """
import elench, sys
with elench.Engine.local(sys.argv[1]) as e:
    assert e.get("price","item") == 0
    e.ingest("products", [{"id":"item", "discount":10}])
    assert len(e.dirty_derived()) == 1
    assert not any(n["key"]["kind"] == "output" for n in e.build_context_lock()["active_nodes"])
"""
    for script in (first, second):
        subprocess.run(
            [sys.executable, "-I", "-c", script, str(path)],
            env={"PATH": str(Path(sys.executable).parent)},
            check=True,
            timeout=30,
        )
    with elench.Engine.local(path) as engine:
        with pytest.raises(KeyError, match="register"):
            engine.recompute_dirty()
        assert engine.dirty_derived()

        @engine.derived
        def price(ctx, key):
            return ctx.record("products", key).get("discount", 0)

        engine.recompute_dirty()
        assert price("item") == 10


def test_patch_records_and_refresh_after_restart(tmp_path):
    path = tmp_path / "store"
    with elench.Engine.local(path) as engine:
        engine.ingest("d", [{"id": "a", "x": 3, "y": 4}, {"id": "b", "x": 2}])

        @engine.derived
        def amount(ctx, key):
            row = ctx.record("d", key)
            return row.x - row.get("discount", 0)

        @engine.derived
        def keys(ctx):
            return ctx.keys("d")

        assert (amount("a"), amount("b"), keys()) == (3, 2, ["a", "b"])
        head = engine.head_generation()
        assert engine.patch("d", "a", {"x": 3})["generation"] == head
        with pytest.raises(RuntimeError, match="unknown record"):
            engine.patch_many("d", {"a": {"x": 10}, "z": {"x": 5}})
        assert engine.head_generation() == head
        assert engine.field("d", "a", "x") == 3
        for invalid in ({"id": "c"}, {}, {1: 5}):
            with pytest.raises(ValueError):
                engine.patch("d", "a", invalid)
        updated = engine.patch_many("d", {"a": {"discount": 1, "z": None}, "b": {"x": 8}})
        assert updated["generation"] == head + 1
        assert len(updated["changed"]) == 3
        assert {k["arg"] for k in updated["dirty"]} == {"a", "b"}
        assert engine.get("keys") == ["a", "b"]
        assert amount("a") == 2
    with elench.Engine.local(path) as engine:
        assert engine.field("d", "a", "z", 9) is None
        assert engine.field("d", "a", "y") == 4
        assert engine.get("amount", "a") == 2
        assert engine.dirty_derived() == [{"kind": "output", "name": "amount", "arg": "b"}]
        engine.rollback(head)
        assert engine.get("amount", "b") == 2
        assert engine.field("d", "a", "z", 9) == 9


def test_atomic_patch_restores_sources_and_nested_outputs_after_failure(tmp_path):
    path = tmp_path / "local"
    with elench.Engine.local(path) as engine:
        engine.ingest("d", [{"id": "a", "x": 1}, {"id": "b", "x": 2}])

        @engine.derived
        def amount(ctx):
            return ctx.record("d", "a").x + ctx.record("d", "b").x

        @engine.derived
        def total(ctx):
            value = ctx.output("amount")
            if value == 9:
                raise ValueError("invalid total")
            return 2 * value

        assert total() == 6
        before = engine.build_context_lock()
        with pytest.raises(ValueError, match="invalid total"):
            engine.patch_many("d", {"a": {"x": 4}, "b": {"x": 5}}, recompute=True)
        assert engine.build_context_lock() == before
        assert engine.dirty_derived() == []
    with elench.Engine.local(path) as engine:
        assert engine.build_context_lock() == before
        with pytest.raises(KeyError, match="register"):
            engine.patch("d", "a", {"x": 4}, recompute=True)
        assert engine.head_generation() == before["generation"]
        assert engine.field("d", "a", "x") == 1
        assert engine.get("total") == 6


def test_atomic_patch_updates_manifest_and_stops_at_equal_values(tmp_path):
    path = tmp_path / "local"
    with elench.Engine.local(path) as engine:
        engine.ingest("d", [{"id": "a", "x": 3, "y": 3, "select": "x"}, {"id": "b", "fee": 1}])
        calls = []

        @engine.derived
        def amount(ctx):
            row = ctx.record("d", "a")
            return row[row.select]

        @engine.derived
        def total(ctx):
            calls.append("total")
            return ctx.output("amount") + ctx.record("d", "b").fee

        assert total() == 4
        start = engine.head_generation()
        switch = engine.patch("d", "a", {"select": "y"}, recompute=True)
        assert [key["name"] for key in switch["processed"]] == ["amount", "total"]
        assert switch["dirty"] == [] and switch["generation"] == start + 1
        assert calls == ["total"]
        assert {key["field"] for key in engine.manifest("amount")} == {"select", "y"}
        assert engine.patch("d", "a", {"select": "y"}, recompute=True) == {
            "generation": start + 1,
            "changed": [],
            "dirty": [],
            "processed": [],
        }
        assert engine.patch("d", "a", {"x": 7}, recompute=True)["processed"] == []
        updated = engine.patch_many("d", {"a": {"y": 5}, "b": {"fee": 3}}, recompute=True)
        assert len(updated["changed"]) == 2
        assert updated["generation"] == start + 3
        assert engine.get("total") == 8
        engine.patch("d", "b", {"fee": 4})
        pending = engine.dirty_derived()
        refresh = engine.patch_many("d", {}, recompute=True)
        assert refresh["processed"] == pending
        assert refresh["generation"] == start + 5
        assert engine.get("total") == 9
    with elench.Engine.local(path) as engine:
        assert engine.get("total") == 9
        assert engine.dirty_derived() == []
        engine.rollback(start)
        assert engine.get("total") == 4
        assert {key["field"] for key in engine.manifest("amount")} == {"select", "x"}


def test_recompute_skips_a_nested_result_that_finished_ahead_of_plan(tmp_path):
    with elench.Engine.local(tmp_path / "db") as engine:
        engine.ingest("d", [{"id": "a", "x": 1}])
        calls = []
        parent = None

        @engine.derived
        def value(ctx, arg):
            calls.append(arg)
            x = ctx.record("d", "a").x
            if arg == parent:
                return x + ctx.output("value", other)
            return x

        assert value("left") == value("right") == 1
        pending = engine.patch("d", "a", {"x": 2})["dirty"]
        parent, other = [key["arg"] for key in pending]
        calls.clear()
        report = engine.recompute_dirty()
        assert report["processed"] == pending
        assert calls == [parent, other]
        assert engine.get("value", parent) == 4
        assert engine.get("value", other) == 2
        assert engine.dirty_derived() == []


def test_batch_uses_actual_reads_when_the_input_branch_changes(tmp_path):
    with elench.Engine.local(tmp_path / "db") as engine:
        engine.ingest("d", [{"id": "a", "select": "x", "x": 2, "y": 3}])

        @engine.derived
        def cell(ctx, arg):
            return ctx.record("d", "a")[arg]

        @engine.derived
        def converted(ctx):
            return 10 * ctx.output("cell", ctx.record("d", "a").select)

        assert cell("y") == 3
        assert converted() == 20
        engine.patch("d", "a", {"select": "y"}, recompute=True)
        assert engine.get("converted") == 30
        assert engine.patch("d", "a", {"x": 5}, recompute=True)["processed"] == [
            {"kind": "output", "name": "cell", "arg": "x"}
        ]
        engine.patch("d", "a", {"y": 4}, recompute=True)
        assert engine.get("converted") == 40


def test_indexed_reads_and_explicit_load_after_reopen(tmp_path):
    path = tmp_path / "local"
    with elench.Engine.local(path) as engine:
        engine.ingest("d", [{"id": "a", "x": 1}, {"id": "b", "x": None}])

        @engine.derived
        def fee(ctx, key):
            return ctx.record("d", key).x

        assert fee("a") == 1
        assert fee("b") is None
        saved = engine.head_generation()
        engine.patch("d", "a", {"x": 2})
    with elench.Engine.local(path) as engine:
        assert not engine.is_loaded()
        assert engine.keys("d") == ["a", "b"]
        assert engine.field("d", "a", "x") == 2
        assert engine.get("fee", "b") is None
        assert engine.manifest("fee", "a")[0]["field"] == "x"
        assert engine.field("d", "b", "x", 3) is None
        assert engine.field("d", "b", "absent", 3) == 3
        with pytest.raises(RuntimeError, match="recompute"):
            engine.get("fee", "a")
        with pytest.raises(KeyError):
            engine.get("unknown")
        assert not engine.is_loaded()
        engine.load()
        assert engine.is_loaded()
        engine.rollback(saved)
    with elench.Engine.local(path) as engine:
        assert not engine.is_loaded()
        assert engine.get("fee", "a") == 1
        assert engine.field("d", "a", "x") == 1
        engine.patch("d", "b", {"x": 3})
        assert not engine.is_loaded()
    with elench.Engine.local(path) as engine:
        assert not engine.is_loaded()
        assert engine.get("fee", "a") == 1
        assert engine.field("d", "b", "x") == 3


def test_lazy_patch_switches_inputs_and_keeps_failed_edits_private(tmp_path):
    path = tmp_path / "local"
    calls = []

    def quote(ctx):
        row = ctx.record("d", "a")
        calls.append(row.select)
        if row.select == "reject":
            raise ValueError("rejected")
        return row.get(row.select, 42)

    with elench.Engine.local(path) as engine:
        engine.ingest("d", [{"id": "a", "select": "x", "x": 1, "y": 1}])
        assert engine.derived(quote)() == 1
        head = engine.head_generation()

    with elench.Engine.local(path) as engine:
        engine.derived(quote)
        with pytest.raises(ValueError, match="rejected"):
            engine.patch("d", "a", {"select": "reject"}, recompute=True)
        assert engine.head_generation() == head
        assert engine.field("d", "a", "select") == "x"
        engine.patch("d", "a", {"select": "y"}, recompute=True)
        assert {key["field"] for key in engine.manifest("quote")} == {"select", "y"}
        assert engine.patch("d", "a", {"x": 3}, recompute=True)["processed"] == []
        engine.patch("d", "a", {"select": "z"}, recompute=True)
        assert engine.get("quote") == 42
        engine.patch("d", "a", {"z": None}, recompute=True)
        assert engine.get("quote") is None
        assert calls == ["x", "reject", "y", "z", "z"]
        assert not engine.is_loaded()

    with elench.Engine.local(path) as engine:
        assert engine.get("quote") is None
        assert engine.patch("d", "a", {"z": 4})["dirty"][0]["name"] == "quote"
        assert not engine.is_loaded()
        engine.derived(quote)
        assert engine.patch("d", "a", {"x": 5}, recompute=True)["processed"][0]["name"] == "quote"
        assert engine.is_loaded()
        assert engine.get("quote") == 4
