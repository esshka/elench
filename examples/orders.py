"""Change one price, then change only the fee."""

from pathlib import Path
from tempfile import TemporaryDirectory

import elench

with TemporaryDirectory() as folder:
    path = Path(folder) / "orders.redb"
    with elench.Engine.local(path) as engine:
        engine.ingest("orders", [{"id": "A", "price": 100, "units": 2, "fee": 5}])

        @engine.derived
        def subtotal(ctx, item):
            order = ctx.record("orders", item)
            return order.price * order.units

        @engine.derived
        def bill(ctx, item):
            return ctx.output("subtotal", item) + ctx.record("orders", item).fee

        assert bill("A") == 205
        update = engine.patch("orders", "A", {"price": 110}, recompute=True)
        assert [k["name"] for k in update["processed"]] == ["subtotal", "bill"]
        assert engine.get("bill", "A") == 225
        update = engine.patch("orders", "A", {"fee": 10}, recompute=True)
        assert [k["name"] for k in update["processed"]] == ["bill"]

    with elench.Engine.local(path) as reader:
        assert reader.get("bill", "A") == 230
        assert not reader.is_loaded()
        print("Bill 205 -> 225 -> 230")
