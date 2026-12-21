"""Rotate the old workload workers to balance run order across trials."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess

from .performance import local_scale, trial
from .portable import PERFORMANCE, RECEIPTS, SCALABLE, SELECTION, SIZES, STAGES


def order(index, stages=("base", *STAGES)):
    return stages[index:] + stages[:index]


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
    stages = PERFORMANCE if args.performance else order(0)
    if args.selection:
        stages = SELECTION
    if args.scalable:
        stages = SCALABLE
    if args.receipts:
        stages = RECEIPTS
    args.out.mkdir(parents=True, exist_ok=False)
    os.environ["ELENCH_SCALE_STRICT"] = "1"
    folders = {s: args.out / s for s in stages}
    groups = ("mixed", "history")
    data = {s: {g: {n: [] for n in SIZES} for g in groups} for s in folders}
    workers = {s: (args.workers / s).resolve(strict=True) for s in folders}
    hashes = {s: hashlib.sha256(p.read_bytes()).hexdigest() for s, p in workers.items()}
    if len(set(hashes.values())) != len(workers):
        raise ValueError("duplicate control binary")
    for folder in folders.values():
        folder.mkdir()
    for i in range(5):
        for n in SIZES if i % 2 == 0 else SIZES[::-1]:
            for stage in order(i, stages):
                local_scale.PROBE = workers[stage]
                runs = trial(n)
                for group, values in zip(groups, runs, strict=True):
                    series = data[stage][group]
                    series[n].append(values)
                    (folders[stage] / (group + ".json")).write_text(json.dumps(series) + "\n")
                print(i + 1, n, stage, flush=True)
    rust = subprocess.check_output(["rustc", "--version"], text=True).strip()
    for stage, folder in folders.items():
        for group, series in data[stage].items():
            sizes = {n: local_scale.summarize(rows, atomic=True) for n, rows in series.items()}
            report = dict(
                worker_sha256=hashes[stage],
                platform=platform.platform(),
                rust=rust,
                trials=5,
                sizes=sizes,
            )
            (folder / (group + "-summary.json")).write_text(json.dumps(report) + "\n")


if __name__ == "__main__":
    main()
