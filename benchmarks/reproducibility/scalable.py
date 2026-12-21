"""Measure strict all-current packages in new processes at each PR 06.5 revision."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

from .portable import RECEIPTS, SCALABLE, SIZES, local_scale
from .selection import LIMIT, MODES, measure


def copy_fixture(source, db):
    if sys.platform == "darwin":
        subprocess.run(["cp", "-c", source, db], check=True)
    else:
        shutil.copyfile(source, db)


def transfer(worker, source, n, mode):
    with TemporaryDirectory(prefix="elench-lock-") as tmp:
        db = Path(tmp) / "source.redb"
        copy_fixture(source, db)
        result = {"save": measure(worker, db, n, mode)}
        db.unlink()
        archive = db.with_suffix(".archive")
        if archive.exists():
            archive.unlink()
        if mode == "limit" or "timeout_s" in result["save"]:
            return result
        path = db.with_suffix(".bundle")
        result["manifest"] = (path / "context.lock").stat().st_size
        result["pack"] = (path / "objects.pack").stat().st_size
        result["bytes"] = result["pack"] + result["manifest"]
        scopes = {"thin": ["decision"], "archive": ["full"], "export": ["decision", "full"]}
        for scope in scopes[mode]:
            result[scope] = measure(worker, path, n, scope)
        return result


def modes(n, stage):
    if n > 10000 and stage == "base" or n == 1000000 and stage == "compact":
        return ["limit"]
    result = ["export"]
    if stage in ("decision", "archive"):
        result.append("thin")
    if stage == "archive":
        result.append("archive")
    return result


def check(sample, n, stage):
    if set(sample) != set(MODES) | set(modes(n, stage)):
        raise ValueError("wrong stage coverage")
    expected = sample["off"]["digest"]
    for mode in MODES:
        row = sample[mode]
        if (
            row["digest"] != expected
            or row["bytes"] != sample["off"]["bytes"]
            or row["selected"] != n
            or min(row[k] for k in ("open_ms", "select_ms", "peak_mib")) <= 0
        ):
            raise ValueError("selection mismatch")
    for mode in modes(n, stage):
        package = sample[mode]
        save = package["save"]
        if mode == "limit":
            if "limit" not in save.get("refused", ""):
                raise ValueError("expected an explicit refusal")
            continue
        if package["bytes"] != package["pack"] + package["manifest"] or package["pack"] <= 4:
            raise ValueError("invalid package size")
        if mode == "archive":
            if (
                save["a"] != sample["export"]["save"]["id"]
                or save["id"] == save["a"]
                or save["digest"] == expected
                or save["repeat"] != dict(bytes=0, objects=0)
                or not 0 < save["added"]["bytes"] < save["initial"]["bytes"]
            ):
                raise ValueError("archive did not reuse evidence")
        if mode == "thin" and package["bytes"] >= sample["export"]["bytes"]:
            raise ValueError("decision package did not shrink")
        for scope in ("decision", "full"):
            if (scope, mode) in (("full", "thin"), ("decision", "archive")):
                continue
            replay = package[scope]
            if replay["id"] != save["id"] or replay["digest"] != save.get("digest", expected):
                raise ValueError("offline mismatch")


def repeat_controls(root, out, last="archive"):
    path = out / "paired.json"
    if path.exists():
        raise FileExistsError(path)
    result = {}
    for n, phase, key in [(100000, "manifest", "cold_manifest"), (1000000, "edits", "small")]:
        samples = result[key] = []
        for i in range(6):
            pair = {}
            for stage in ("base", "archive") if i % 2 == 0 else ("archive", "base"):
                local_scale.PROBE = root / stage
                with TemporaryDirectory(prefix="elench-pair-") as tmp:
                    db = Path(tmp) / "copy.redb"
                    copy_fixture(root / f"{n}.redb", db)
                    run = local_scale.worker(db, n, phase, "--atomic")
                    pair[stage] = next(r["ms"] for r in run["stages"] if r["name"] == key)
            samples.append(pair)
            print(key, i + 1, pair, flush=True)
            path.write_text(json.dumps(result) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("workers", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--resume", action="store_true")
    parser.add_argument("--paired", action="store_true")
    parser.add_argument("--receipts", action="store_true")
    args = parser.parse_args()
    root = args.workers.resolve(strict=True)
    stages = RECEIPTS if args.receipts else SCALABLE
    workers = {s: root / (s + "-select") for s in stages}
    hashes = {s: hashlib.sha256(p.read_bytes()).hexdigest() for s, p in workers.items()}
    os.environ["ELENCH_SCALE_STRICT"] = "1"
    local_scale.PROBE = root / "base"
    if args.paired:
        repeat_controls(root, args.out, stages[-1])
        return
    args.out.mkdir(parents=True, exist_ok=args.resume)
    path = args.out / "scalable.json"
    data = dict(sha256=hashes, series={}, limit_s=LIMIT)
    if args.resume:
        data = json.loads(path.read_text())
        if data["sha256"] != hashes or data["limit_s"] != LIMIT:
            raise ValueError("changed workers or limits")
    for n in SIZES:
        source = root / f"{n}.redb"
        if not source.exists():
            local_scale.worker(source, n, "setup", "--atomic")
        group = data["series"].setdefault(str(n), {s: [] for s in stages})
        for i in range(5):
            for stage in stages[i:] + stages[:i]:
                workload = "archive" if args.receipts else stage
                trials = group[stage]
                if len(trials) > i:
                    check(trials[i], n, workload)
                    continue
                worker = workers[stage]
                sample = {}
                for mode in (*MODES, *modes(n, workload)):
                    print(n, i + 1, stage, mode, flush=True)
                    if mode in MODES:
                        sample[mode] = measure(worker, source, n, mode)
                    else:
                        sample[mode] = transfer(worker, source, n, mode)
                trials.append(sample)
                pending = path.with_suffix(".tmp")
                pending.write_text(json.dumps(data, sort_keys=True) + "\n")
                pending.replace(path)
                check(sample, n, workload)


if __name__ == "__main__":
    main()
