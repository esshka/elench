"""Compare the same ordered model inputs across builds with receipt support."""

import argparse
import hashlib
import json
import os
from tempfile import TemporaryDirectory
from pathlib import Path
import subprocess

from .portable import RECEIPTS, SIZES, local_scale, trial
from .scalable import copy_fixture
from .selection import measure

STAGES = RECEIPTS[1:]
TIMES = {
    "normal_ms": "Direct mock",
    "capture_ms": "Mock and recording",
    "save_ms": "Save",
    "open_ms": "Open and verify",
    "replay_ms": "Replay and compare",
}


def validate(data):
    if set(data["series"]) != {str(n) for n in SIZES} or set(data["workers"]) != set(STAGES):
        raise ValueError("missing calls worker or size")
    for n, group in data["series"].items():
        ids = set()
        if set(group) != set(STAGES):
            raise ValueError("missing receipt stage")
        for trials in group.values():
            if len(trials) != 5:
                raise ValueError("incomplete repetitions")
            for item in trials:
                if item["items"] != int(n) or any(item[k] <= 0 for k in (*TIMES, "bytes")):
                    raise ValueError("invalid calls trial")
                ids.add((item["id"], item["digest"], item["bytes"]))
        if len(ids) != 1:
            raise ValueError("recording or output changed")


def paired(workers, out):
    """Repeat the three original store operations above the investigation threshold."""
    os.environ["ELENCH_SCALE_STRICT"] = "1"
    path = out / "paired.json"
    if path.exists():
        raise FileExistsError(path)
    data = []
    for i in range(10):
        pair = {}
        for stage in ("base", "rules") if i % 2 == 0 else ("rules", "base"):
            source = workers / "1000000.redb"
            with TemporaryDirectory(prefix="p7-pair-") as tmp:
                db = Path(tmp) / "graph.redb"
                copy_fixture(source, db)
                local_scale.PROBE = workers / stage
                first = local_scale.worker(db, 1000000, "manifest", "--atomic")["stages"][0]
                assert first["name"] == "cold_manifest"
            worker = workers / (stage + "-new")
            small = trial(worker, "edits", workers / "100000.redb", 100000)
            large = trial(worker, "edits", source, 1000000)
            pair[stage] = dict(
                manifest_1m=first["ms"], export_100k=small["export_ms"], open_1m=large["open_ms"]
            )
        data.append(pair)
        print(i + 1, pair, flush=True)
        path.write_text(json.dumps(data) + "\n")


def memory(workers, out):
    """Keep the exact same source and the same verified pack for both builds."""
    n = 1_000_000
    path = out / "memory.json"
    if path.exists():
        raise FileExistsError(path)
    source = workers / f"{n}.redb"
    samples = []
    with TemporaryDirectory(prefix="p7-memory-") as tmp:
        db = Path(tmp) / "producer.redb"
        copy_fixture(source, db)
        saved = measure(workers / "base-select", db, n, "export")
        db.unlink()
        for i in range(4):
            pair = {}
            for stage in ("base", "rules") if i % 2 == 0 else ("rules", "base"):
                worker = workers / (stage + "-select")
                render = measure(worker, source, n, "render")
                rebuilt = measure(worker, db.with_suffix(".bundle"), n, "full")
                if rebuilt["id"] != saved["id"] or rebuilt["digest"] != render["digest"]:
                    raise ValueError("the repeated rebuild changed")
                pair[stage] = dict(render=render, full=rebuilt)
            samples.append(pair)
            print(
                i + 1,
                [(s, v["render"]["peak_mib"], v["full"]["peak_mib"]) for s, v in pair.items()],
                flush=True,
            )
            path.write_text(json.dumps(samples) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("workers", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--paired", action="store_true")
    parser.add_argument("--memory", action="store_true")
    args = parser.parse_args()
    if args.memory:
        memory(args.workers.resolve(), args.out)
        return
    if args.paired:
        paired(args.workers.resolve(), args.out)
        return
    workers = {s: args.workers / (s + "-calls") for s in STAGES}
    data = {
        "workers": {s: hashlib.sha256(p.read_bytes()).hexdigest() for s, p in workers.items()},
        "series": {},
    }
    args.out.mkdir(parents=True, exist_ok=False)
    for n in SIZES:
        group = data["series"][str(n)] = {s: [] for s in STAGES}
        for i in range(5):
            k = i % len(STAGES)
            for stage in STAGES[k:] + STAGES[:k]:
                sample = json.loads(subprocess.check_output([workers[stage], str(n)], timeout=120))
                group[stage].append(sample)
                (args.out / "calls.json").write_text(json.dumps(data, sort_keys=True) + "\n")
                print(n, i + 1, stage, sample["bytes"], flush=True)
    validate(data)


if __name__ == "__main__":
    main()
