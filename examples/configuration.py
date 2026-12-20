"""Switch a dependency and roll back to the previous configuration."""

from pathlib import Path
from tempfile import TemporaryDirectory

import elench

with TemporaryDirectory() as folder, elench.Engine.local(Path(folder) / "config.redb") as engine:
    engine.ingest_many(
        {
            "settings": [{"id": "api", "region": "east"}],
            "regions": [{"id": "east", "timeout": 10}, {"id": "west", "timeout": 30}],
        }
    )

    @engine.derived
    def timeout(ctx):
        region = ctx.record("settings", "api").region
        return ctx.record("regions", region).timeout

    assert timeout() == 10
    saved = engine.head_generation()
    engine.patch("settings", "api", {"region": "west"}, recompute=True)
    assert engine.get("timeout") == 30
    readers = {key["record"] for key in engine.manifest("timeout")}
    assert readers == {"api", "west"}
    change = engine.patch("regions", "east", {"timeout": 15})
    assert change["dirty"] == []
    engine.rollback(saved)
    assert engine.get("timeout") == 10
    print("Timeout 10 -> 30 -> 10")
