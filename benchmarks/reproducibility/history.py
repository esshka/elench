"""E03. Compare a strict store with a fresh calculation from source values."""

import argparse
from pathlib import Path
import random
from tempfile import TemporaryDirectory

from elench import Engine

SHAPES = ("chain", "diamond", "fanout", "disconnected", "dynamic")


def reference(shape, row):
    x, y = row["x"], row["y"]
    if shape == "chain":
        return [x + i for i in range(5)], [["x"], ["0"], ["1"], ["2"], ["3"]]
    if shape == "diamond":
        return [x, x + 1, x + 2, x * 2 + 3, x * 2 + 4], [["x"], ["0"], ["0"], ["1", "2"], ["3"]]
    if shape == "fanout":
        return [x + i for i in range(16)], [["x"]] + [["0"]] * 15
    if shape == "disconnected":
        return [x, y, x + 1, y + 1], [["x"], ["y"], ["0"], ["1"]]
    field = "y" if row["pick"] else "x"
    return [row[field], row[field] + 1], [["pick", field], ["0"]]


def register(db, shape):
    @db.derived(version="1")
    def node(ctx, arg):
        i = int(arg)
        row = ctx.record("d", "a")
        if i == 0:
            return row.y if shape == "dynamic" and row.pick else row.x
        if shape == "diamond":
            if i == 3:
                return ctx.output("node", "1") + ctx.output("node", "2")
            if i < 3:
                return ctx.output("node", "0") + i
        if shape == "fanout":
            return ctx.output("node", "0") + i
        if shape == "disconnected":
            return row.y if i == 1 else ctx.output("node", str(i - 2)) + 1
        return ctx.output("node", str(i - 1)) + 1

    db.sync_definitions()
    return node


def verify(db, shape, row):
    expected, reads = reference(shape, row)
    if db.dirty_derived():
        raise AssertionError("unfinished refresh")
    for i, (value, inputs) in enumerate(zip(expected, reads, strict=True)):
        arg = str(i)
        actual = db.get("node", arg)
        manifest = db.manifest("node", arg)
        keys = sorted(item.get("arg", item.get("field")) for item in manifest)
        if actual != value or keys != inputs or not db.record_id("node", arg):
            raise AssertionError((shape, row, i, value, actual, inputs, keys))


def history(path, shape, seed, count):
    rng = random.Random(seed)
    row = dict(x=7, y=7, pick=False)
    db = Engine.local(path, strict=True)
    step = -1
    try:
        db.ingest("d", [dict(row, id="a")])
        node = register(db, shape)
        for i in range(len(reference(shape, row)[0])):
            node(str(i))
        saved = [(db.head_generation(), row.copy())]
        for step in range(count):
            if step in (25, 50, 75):
                head, snapshot = rng.choice(saved)
                db.rollback(head)
                row = snapshot.copy()
            else:
                if step % 11 == 0:
                    db.close()
                    db = Engine.local(path, strict=True)
                    register(db, shape)
                field = rng.choice(["x", "y", "pick"])
                value = not row["pick"] if field == "pick" else rng.randrange(1, 40)
                before, inputs = reference(shape, row)
                changed = value != row[field]
                dirty = set()
                if changed:
                    for i, keys in enumerate(inputs):
                        if field in keys or dirty.intersection(keys):
                            dirty.add(str(i))
                atomic = step % 3 != 0
                report = db.patch("d", "a", {field: value}, recompute=atomic)
                if not atomic:
                    actual = {item["arg"] for item in report["dirty"]}
                    if actual != dirty:
                        raise AssertionError(("dirty", actual, dirty))
                    for arg in dirty:
                        try:
                            db.get("node", arg)
                        except RuntimeError as exc:
                            if "recompute" not in str(exc):
                                raise
                        else:
                            raise AssertionError(("served stale output", arg, before))
                    db.recompute_dirty()
                row[field] = value
                saved.append((db.head_generation(), row.copy()))
            verify(db, shape, row)
    except Exception as error:
        raise RuntimeError(f"{shape} seed {seed}, first failing prefix {step + 1}") from error
    finally:
        db.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seeds", type=int, default=20)
    parser.add_argument("--steps", type=int, default=100)
    args = parser.parse_args()
    if min(args.seeds, args.steps) < 1:
        parser.error("use positive seed and step counts")
    for shape in SHAPES:
        for seed in range(args.seeds):
            with TemporaryDirectory() as folder:
                history(Path(folder) / "data", shape, seed, args.steps)
        print(shape, args.seeds * args.steps, "verified operations", flush=True)


if __name__ == "__main__":
    main()
