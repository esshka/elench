"""Replay the structural benchmark through the public Python and Rust local engine."""

import json
import pathlib
import sys
import tempfile
from collections import Counter

import elench

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from provenance_cases import affected, changes, encode, outputs, reference, scenario, sequence  # noqa: E402

FORMATS = ("json", "csv", "markdown", "yaml")


def register(engine, calls):
    @engine.derived
    def subtotal(ctx, item):
        calls["subtotal"] += 1
        row = ctx.record("orders", item)
        return row.units * row.price - row.get("discount", 0)

    @engine.derived
    def invoice(ctx, item):
        calls["invoice"] += 1
        tier = "express" if ctx.record("orders", item).rush else "standard"
        return ctx.output("subtotal", item) + ctx.record("fees", tier).charge

    @engine.derived
    def review(ctx, item):
        calls["review"] += 1
        return int(ctx.output("invoice", item) > ctx.record("orders", item).limit)

    @engine.derived
    def payment_total(ctx):
        calls["payment"] += 1
        return ctx.output("invoice", "A") + ctx.output("invoice", "B")

    @engine.derived
    def units_total(ctx):
        calls["units"] += 1
        return sum(ctx.record("orders", item).units for item in ctx.keys("orders"))


def label(key):
    if key["kind"] == "field":
        return "/".join(key[k] for k in ("document", "record", "field"))
    if key["kind"] == "rows":
        return key["document"] + "/*"
    return ((key["arg"] or "") + " " + key["name"].replace("_", " ")).strip()


def check(engine, data, dirty):
    assert {label(key) for key in engine.dirty_derived()} == dirty
    nodes = [
        item for item in engine.build_context_lock()["active_nodes"] if item["key"]["kind"] == "output"
    ]
    expected = {key: value for key, value in outputs(data).items() if key not in dirty}
    assert {label(node["key"]): node["value"] for node in nodes} == expected
    actual = {(label(node["key"]), label(dep)) for node in nodes for dep in node["manifest"]}
    assert actual == {(key, dep) for key, dep in reference(data) if key not in dirty}


def ingest(engine, folder, fmt, data, reverse=False):
    for doc, records in data.items():
        path = folder / f"{doc}.{fmt}"
        path.write_text(encode(fmt, records, reverse), encoding="utf-8")
        engine.ingest_document(path)


def run(folder, fmt, seed):
    db = folder / f"{seed}-{fmt}.redb"
    base = scenario(seed)
    calls = Counter()
    with elench.Engine.local(db) as engine:
        register(engine, calls)
        ingest(engine, folder, fmt, base)
        for item in ("A", "B"):
            engine.compute("review", item)
        engine.compute("payment_total")
        engine.compute("units_total")
        check(engine, base, set())
        head = engine.head_generation()
    results = Counter()
    with elench.Engine.local(db) as engine:
        register(engine, calls)
        check(engine, base, set())

        def step(before, after, series, reverse=False):
            ingest(engine, folder, fmt, after, reverse)
            dirty = affected(before, after)
            check(engine, after, dirty)
            calls.clear()
            engine.recompute_dirty()
            check(engine, after, set())
            results[series] += 1
            results["dirty"] += len(dirty)
            results["executed"] += sum(calls.values())
            results["verified_values"] += len(outputs(after))

        for name, data in changes(base):
            engine.rollback(head)
            step(base, data, "paired", name == "reformat")
        engine.rollback(head)
        history = list(sequence(seed))
        for before, after in zip(history, history[1:]):
            step(before, after, "sequential")
    return results


def main():
    totals = Counter()
    with tempfile.TemporaryDirectory() as tmp:
        for fmt in FORMATS:
            for seed in range(8):
                totals.update(run(pathlib.Path(tmp), fmt, seed))
            print(fmt, "done", flush=True)
    print(json.dumps(totals, sort_keys=True))


if __name__ == "__main__":
    main()
