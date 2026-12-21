"""Run held-out edits, recovery and package checks with the installed RC wheel."""

import argparse
import hashlib
import json
from pathlib import Path
import random
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

from elench import Engine, LocalEngine

from .interfaces import SETUP, binary, cli, rpc


LEGACY = """
from importlib.metadata import version
from elench import ApiCache, Engine
assert version("elench-py") == "0.2.0"
with Engine.local("callback") as db:
    db.ingest("orders", [{"id":"A","price":100}])
    @db.derived
    def total(ctx):
        return ctx.record("orders", "A").price * 2
    assert total() == 200
    for i in range(31):
        db.patch("orders", "A", {"price":101+i}, recompute=True)
    db.rollback(2)
    db.patch("orders", "A", {"price":151}, recompute=True)
    assert total() == 302 and db.head_generation() == 34
with Engine.with_mocks("model") as engine:
    engine.ingest_fact("An order costs 5 EUR.", "orders", 1, 1)
with ApiCache("separate-cache") as cache:
    assert cache.stats()["hits"] == 0
"""

INTERRUPT = """
import os,sys
from elench import Engine
db = Engine.local("interrupt", strict=True)
if sys.argv[1]=="after":
    db.patch("orders", "A", {"price":200})
os._exit(73)
"""


def migration(root, old_python, old_mcp, tmp):
    subprocess.run([old_python, "-I", "-c", LEGACY], cwd=tmp, check=True)
    rpc([old_mcp], tmp / "formula", SETUP, strict=False)
    for name in ("callback", "formula", "model", "separate-cache"):
        source = tmp / name
        initial = hashlib.sha256(source.read_bytes()).digest()
        for run in range(2):
            new = tmp / f"{name}-{run}"
            LocalEngine.convert(source, new)
            original = new.read_bytes()
            try:
                LocalEngine.convert(source, new)
            except RuntimeError:
                assert new.read_bytes() == original
            else:
                raise AssertionError("replaced an existing store")
            copy = tmp / "disposable"
            shutil.copyfile(new, copy)
            failed = subprocess.run(
                [old_mcp, "--local", "--store", copy],
                input=b"",
                capture_output=True,
                timeout=10,
            )
            assert failed.returncode == 2, (name, failed.returncode)
            assert copy.read_bytes() == original, (name, "old reader modified the file")
            if name in ("model", "separate-cache"):
                continue
            with Engine.local(new, strict=True) as db:
                assert db.record_id("total") is None
                try:
                    db.get("total")
                except RuntimeError as error:
                    assert "sync_definitions" in str(error)
                else:
                    raise AssertionError("unverified output served")
                if name == "callback":
                    assert db.head_generation() == 34

                    @db.derived(version="1")
                    def total(ctx):
                        return ctx.record("orders", "A").price * 2

                    db.sync_definitions()
                    assert total() == 302
                    for generation in range(2, 35):
                        db.rollback(generation)
                        price = 151 if generation == 34 else 98 + generation
                        assert db.field("orders", "A", "price") == price
                        assert db.record_id("total") is None
                        db.sync_definitions()
                        assert total() == price * 2
                else:
                    db.sync_definitions()
            if name == "formula":
                refresh, result = rpc(
                    [binary(root, "elench-mcp")],
                    new,
                    [("recompute_dirty", {}), ("get", {"name": "total"})],
                )
                assert result.get("value") == 200, (refresh, result)
        assert hashlib.sha256(source.read_bytes()).digest() == initial
        print(name, "two conversions, no overwrite, old reader refused", flush=True)
    # Restore the original file into a separate working copy for rollback.
    shutil.copyfile(tmp / "callback", tmp / "restore")
    subprocess.run(
        [
            old_python,
            "-I",
            "-c",
            'from elench import Engine\nwith Engine.local("restore") as db: assert db.get("total") == 302',
        ],
        cwd=tmp,
        check=True,
    )
    with Engine.local(tmp / "interrupt", strict=True) as db:
        db.ingest("orders", [{"id": "A", "price": 100}])
    for point, expected in (("before", 100), ("after", 200)):
        stop = subprocess.run(
            [sys.executable, "-I", "-c", INTERRUPT, point], cwd=tmp, check=False
        )
        assert stop.returncode == 73
        with Engine.local(tmp / "interrupt", strict=True) as db:
            assert db.field("orders", "A", "price") == expected
    print("rollback copy and two abrupt exits passed", flush=True)


def register(db):
    @db.derived(version="1")
    def choose(ctx, side):
        row = ctx.record("basket", "B")
        return row[row[side]]

    @db.derived(version="1")
    def net(ctx):
        return ctx.output("choose", "left") * 3 - ctx.output("choose", "right")

    db.sync_definitions()
    return net


def held_out(folder, seed):
    """Two independently switching selectors feed one noncommutative join."""
    rng = random.Random(seed)
    row = dict(left="x", right="z", x=7, y=7, z=0)
    path = folder / str(seed)
    db = Engine.local(path, strict=True)
    try:
        db.ingest("basket", [dict(id="B", **row)])
        net = register(db)
        assert net() == 21
        saved = [(db.head_generation(), row.copy())]
        for step in range(100):
            if step in (16, 33, 67, 90):
                generation, values = rng.choice(saved)
                db.rollback(generation)
                row = values.copy()
            else:
                if step % 13 == 0:
                    db.close()
                    db = Engine.local(path, strict=True)
                    register(db)
                key = rng.choice(list(row))
                value = (
                    rng.choice(["x", "y", "z"])
                    if key in ("left", "right")
                    else rng.randrange(-4, 9)
                )
                affected = {
                    side
                    for side in ("left", "right")
                    if key in (side, row[side]) and row[key] != value
                }
                row[key] = value
                db.patch("basket", "B", {key: value}, recompute=step % 2 == 0)
                if step % 2:
                    dirty = {k.get("arg") or k["name"] for k in db.dirty_derived()}
                    assert dirty == (affected | {"net"} if affected else set()), (
                        seed,
                        step,
                        dirty,
                    )
                    if dirty:
                        try:
                            db.get("net")
                        except RuntimeError as exc:
                            assert "recompute" in str(exc)
                        else:
                            raise AssertionError("stale read")
                    db.recompute_dirty()
                saved.append((db.head_generation(), row.copy()))
            expected = 3 * row[row["left"]] - row[row["right"]]
            assert not db.dirty_derived() and db.get("net") == expected, (seed, step)
            for side in ("left", "right"):
                assert db.get("choose", side) == row[row[side]]
                assert {k["field"] for k in db.manifest("choose", side)} == {
                    side,
                    row[side],
                }
            assert {k["arg"] for k in db.manifest("net")} == {"left", "right"}
            if step in (0, 31, 32, 33, 99):
                bundle = folder / f"snapshot-{seed}-{step}"
                key_list = [dict(kind="output", name="net")]
                lock = db.capture_context(bundle, keys=key_list)
                snapshot = db.rebuild(bundle, expect=lock)
                assert snapshot == db.replay(bundle, expect=lock)
                assert snapshot["active_nodes"][0]["value"] == expected
    finally:
        db.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin", type=Path)
    parser.add_argument("old_python", type=Path)
    parser.add_argument("old_mcp", type=Path)
    parser.add_argument("example", type=Path)
    args = parser.parse_args()
    with TemporaryDirectory() as folder:
        tmp = Path(folder)
        task = tmp / "task"
        ident = subprocess.check_output(
            [args.example, "capture", task], text=True
        ).strip()
        report = LocalEngine.replay_receipt(task, expect=ident)
        assert report == json.loads(cli(args.bin, "receipt", "replay", task, ident))
        assert report["result"]["answer"].strip() == "Facts:\n- The order fee is 5 EUR."
        delta = LocalEngine.diff_receipts(task, task, before_id=ident, after_id=ident)
        assert delta == json.loads(
            cli(args.bin, "receipt", "diff", task, ident, task, ident)
        )
        assert not delta["observations_changed"]
        assert (
            json.loads(cli(args.bin, "receipt", "replay", task, "0" * 64, code=2))[
                "status"
            ]
            == "invalid"
        )
        print("receipt replay, diff and wrong identity passed", flush=True)
        migration(args.bin, args.old_python.absolute(), args.old_mcp.absolute(), tmp)
        for seed in range(91001, 91021):
            held_out(tmp, seed)
            print(seed, "100 edits and 5 independent rebuilds passed", flush=True)


if __name__ == "__main__":
    main()
