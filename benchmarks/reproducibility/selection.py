"""Run each all-current selection in a new process. Use the same strict graph."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import sys
from tempfile import TemporaryDirectory, TemporaryFile
import time

from .portable import SELECTION, SIZES, local_scale

MODES = ("off", "solver", "render")
ARMS = [(s, mode) for i, s in enumerate(SELECTION) for mode in MODES[: i + 1]]
LIMIT = 120


def measure(worker, path, n, phase):
    args = [str(worker), str(path), str(n), phase]
    with TemporaryFile() as stdout:
        actions = [(os.POSIX_SPAWN_DUP2, stdout.fileno(), 1)]
        pid = os.posix_spawn(args[0], args, os.environ, file_actions=actions)
        deadline = time.monotonic() + LIMIT
        timeout = False
        while True:
            done, status, usage = os.wait4(pid, os.WNOHANG)
            if done:
                break
            if time.monotonic() >= deadline:
                os.kill(pid, signal.SIGKILL)
                _, status, usage = os.wait4(pid, 0)
                timeout = True
                break
            time.sleep(0.02)
        peak = usage.ru_maxrss / (2**20 if sys.platform == "darwin" else 1024)
        if timeout:
            return dict(timeout_s=LIMIT, peak_mib=peak)
        if status:
            raise RuntimeError(f"{args} failed with status {status}, peak {peak} MiB")
        stdout.seek(0)
        return dict(json.load(stdout), peak_mib=peak)


def transfer(worker, source, n):
    with TemporaryDirectory(prefix="elench-selection-") as folder:
        db = Path(folder) / "source.redb"
        shutil.copyfile(source, db)
        result = {"export": measure(worker, db, n, "export")}
        db.unlink()
        if "timeout_s" in result["export"]:
            return result
        path = db.with_suffix(".bundle")
        result["bytes"] = sum(p.stat().st_size for p in path.iterdir())
        for scope in ("decision", "full"):
            result[scope] = measure(worker, path, n, scope)
        return result


def snapshots(root, out):
    worker = root / "repeat-select"
    result = {"sha256": hashlib.sha256(worker.read_bytes()).hexdigest(), "series": {}, "limits": {}}
    path = out / "snapshots.json"
    if path.exists():
        raise FileExistsError(path)
    for n in SIZES:
        source = root / f"{n}.redb"
        trials = result["series"][n] = []
        for i in range(5):
            row = measure(worker, source, n, "reverse" if i % 2 else "repeat")
            trials.append(row)
            print(n, i + 1, row, flush=True)
            path.write_text(json.dumps(result, sort_keys=True) + "\n")
        if n != SIZES[0]:
            result["limits"][n] = measure(worker, source, n, "limit")
            path.write_text(json.dumps(result, sort_keys=True) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("workers", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--snapshots", action="store_true")
    args = parser.parse_args()
    root = args.workers.resolve(strict=True)
    if args.snapshots:
        snapshots(root, args.out)
        return
    workers = {s: root / (s + "-select") for s in SELECTION}
    os.environ["ELENCH_SCALE_STRICT"] = "1"
    local_scale.PROBE = root / "base"
    args.out.mkdir(parents=True, exist_ok=False)
    report = {
        "sha256": {s: hashlib.sha256(p.read_bytes()).hexdigest() for s, p in workers.items()},
        "series": {},
        "transfers": [],
        "limit_s": LIMIT,
    }

    def save():
        (args.out / "selection.json").write_text(json.dumps(report, sort_keys=True) + "\n")

    for n in SIZES:
        source = root / f"{n}.redb"
        if not source.exists():
            local_scale.worker(source, n, "setup", "--atomic")
        runs = report["series"][n] = {s: {} for s in SELECTION}
        for i in range(5):
            start = i * 2
            for stage, mode in ARMS[start:] + ARMS[:start]:
                record = measure(workers[stage], source, n, mode)
                runs[stage].setdefault(mode, []).append(record)
                save()
                print(n, i + 1, stage, mode, record, flush=True)
            if n == SIZES[0]:
                report["transfers"].append(transfer(workers["rebuild"], source, n))
                save()


if __name__ == "__main__":
    main()
