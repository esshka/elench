"""Compare portable locks on identical copies of strict application graphs."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory

if __package__ == "reproducibility":
    import local_scale
else:
    from .. import local_scale

STAGES = ("capture", "verify", "rebuild", "cli")
PERFORMANCE = ("base", "indexed", "packed", "shared", "incremental", "edits")
SELECTION = ("base", "solver", "render", "rebuild")
SCALABLE = ("base", "compact", "pages", "stream", "decision", "archive")
RECEIPTS = ("base", "observe", "task", "rules")
SIZES = (10_000, 100_000, 1_000_000)


def inventory(path):
    raw = (path / "context.lock").read_bytes()
    manifest = json.loads(raw)
    assert len(manifest["body"]["selected"]) == 10
    assert len(manifest["body"]["evidence"]) == 43
    objects = {k: v["bytes"] for k, v in manifest["body"]["objects"].items()}
    pack = path / "objects.pack"
    if pack.exists():
        with pack.open("rb") as f:
            assert f.read(4) == b"ELP1" and pack.stat().st_size == 4 + sum(objects.values())
    else:
        assert objects == {p.name: p.stat().st_size for p in (path / "objects").iterdir()}
    return manifest["id"], len(raw), objects


def damage_checks(cli, path, expected):
    """Use the final CLI to check each version after the source copy is gone."""
    manifest = json.loads((path / "context.lock").read_bytes())["body"]
    render = path / "objects.pack"
    start = 0
    if render.exists():
        start = 4 + sum(
            v["bytes"] for k, v in manifest["objects"].items() if k < manifest["render"]
        )
    else:
        render = path / "objects" / manifest["render"]
    original = render.read_bytes()
    expected_bytes = original[start : start + manifest["objects"][manifest["render"]]["bytes"]]
    altered = bytearray(original)
    altered[start] ^= 1
    checks = 0
    for replacement, status in [
        (None, "incomplete"),
        (original[:-1], "invalid"),
        (altered, "invalid"),
    ]:
        if replacement is None:
            render.unlink()
        else:
            render.write_bytes(replacement)
        for op in ["verify", "replay"]:
            out = subprocess.run(
                [cli, op, path, "--expect", expected], capture_output=True, timeout=30
            )
            assert out.returncode == 2 and not out.stdout
            assert json.loads(out.stderr)["status"] == status
            checks += 1
    render.write_bytes(original)
    replay = subprocess.check_output([cli, "replay", path, "--expect", expected], timeout=30)
    assert replay == expected_bytes
    return checks


def trial(worker, stage, graph, n):
    local_scale.PROBE = worker
    with TemporaryDirectory(prefix="portable-") as tmp:
        root = Path(tmp)
        db = root / "graph.redb"
        shutil.copyfile(graph, db)
        result = {}

        def run(phase):
            run = local_scale.worker(root, n, phase, None)
            result[phase + "_rss_mib"] = run["peak_mib"]
            result.update(run["stages"])

        run("capture")
        db.unlink()
        a, length, objects = inventory(root / "a")
        b, _, next_objects = inventory(root / "b")
        assert a == result["a"] and b == result["b"] and a != b
        result.update(
            manifest_bytes=length,
            object_bytes=sum(objects.values()),
            objects=len(objects),
            shared=len(objects.keys() & next_objects.keys()),
            new_bytes=sum(v for k, v in next_objects.items() if k not in objects),
        )
        if stage != "capture":
            run("verify")
            assert result.pop("id") == a
            run("replay")
        if stage in PERFORMANCE:
            result["open_create_ms"] = result["open_ms"] + result["create_ms"]
            result["files"] = sum(p.is_file() for p in (root / "a").rglob("*"))
            result["allocated"] = sum(
                p.stat().st_blocks * 512 for p in (root / "a").rglob("*") if p.is_file()
            )
            assert result["files"] == (87 if stage in ("base", "indexed") else 2)
        if stage in ("rebuild", "cli", *PERFORMANCE):
            run("rebuild")
        if stage in ("shared", "incremental", "edits"):
            shutil.copyfile(graph, db)
            run("archive")
            db.unlink()
            assert (result.pop("archive_a"), result.pop("archive_b")) == (a, b)
            assert result["added"]["bytes"] == result["new_bytes"]
            assert result["added"]["objects"] == result["objects"] - result["shared"]
            assert (root / "transfer/context.lock").read_bytes() == (
                root / "b/context.lock"
            ).read_bytes()
            assert (root / "transfer/objects.pack").read_bytes() == (
                root / "b/objects.pack"
            ).read_bytes()
        result["damage_checks"] = damage_checks(worker.parent / "elench", root / "a", a)
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("workers", type=Path)
    parser.add_argument("out", type=Path)
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--performance", action="store_true")
    group.add_argument("--selection", action="store_true")
    group.add_argument("--scalable", action="store_true")
    group.add_argument("--receipts", action="store_true")
    args = parser.parse_args()
    stages = PERFORMANCE if args.performance else STAGES
    if args.selection:
        stages = SELECTION
    if args.scalable:
        stages = SCALABLE
    if args.receipts:
        stages = RECEIPTS
    workers = args.workers.resolve(strict=True)
    os.environ["ELENCH_SCALE_STRICT"] = "1"
    report = {"series": {}, "sha256": {}}
    for name in ["base", "elench"] + [s + "-new" for s in stages]:
        report["sha256"][name] = hashlib.sha256((workers / name).read_bytes()).hexdigest()
    args.out.mkdir(parents=True, exist_ok=False)
    for n in SIZES:
        with TemporaryDirectory(prefix="portable-base-") as tmp:
            graph = Path(tmp) / "graph.redb"
            local_scale.PROBE = workers / "base"
            local_scale.worker(graph, n, "setup", "--atomic")
            expected = None
            results = report["series"][n] = {s: [] for s in stages}
            for i in range(5):
                for stage in stages[i % len(stages) :] + stages[: i % len(stages)]:
                    workload = (
                        "edits" if args.selection or args.scalable or args.receipts else stage
                    )
                    sample = trial(workers / (stage + "-new"), workload, graph, n)
                    pair = sample["a"], sample["b"]
                    if expected is None:
                        expected = pair
                    assert pair == expected, (stage, n, pair, expected)
                    results[stage].append(sample)
                    print(n, i + 1, stage, round(sample["create_ms"], 1), flush=True)
                    (args.out / "portable.json").write_text(
                        json.dumps(report, sort_keys=True) + "\n"
                    )


if __name__ == "__main__":
    main()
