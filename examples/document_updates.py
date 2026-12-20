"""Reimport a CSV snapshot and check which values enter the context."""

from pathlib import Path
from tempfile import TemporaryDirectory

import elench

with TemporaryDirectory() as folder:
    path = Path(folder) / "stock.csv"
    path.write_text("id,units\nA,4\nB,3\n", encoding="utf-8")
    with elench.Engine.local(Path(folder) / "stock.redb") as engine:
        engine.ingest_document(path)

        @engine.derived
        def available(ctx):
            return sum(ctx.record("stock", item).units for item in ctx.keys("stock"))

        assert available() == 7
        path.write_text("id,units\nA,6\nC,5\n", encoding="utf-8")
        change = engine.ingest_document(path)
        assert engine.keys("stock") == ["A", "C"]
        assert [key["name"] for key in change["dirty"]] == ["available"]
        nodes = engine.build_context_lock()["active_nodes"]
        assert all(node["key"].get("name") != "available" for node in nodes)
        engine.recompute_dirty()
        assert engine.get("available") == 11
        print("Stock 7 -> stale -> 11")
