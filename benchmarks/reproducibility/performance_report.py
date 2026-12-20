"""Validate the six stage runs, retain the raw series and print comparisons."""

import argparse
import json
from pathlib import Path
from statistics import median

from .stages import samples

STAGES = ("base", "encode", "reader", "packed", "paged", "chunked")
SIZES = ("10000", "100000", "1000000")
METRICS = {
    "mixed": {
        "initial_ms": "Initial build",
        "derive_compute_ms": "Compute outputs",
        "derive_commit_ms": "Commit outputs",
        "cold_manifest_ms": "First manifest",
        "cold_one_ms": "First patch",
        "noop_ms": "No change",
        "small_ms": "First unrelated edit",
        "one_ms": "Warm patch",
        "bulk_ms": "1% batch",
        "shared_ms": "Shared fee",
        "reopen_to_graph_ms": "Full reopen",
        "peak_setup_mib": "Setup RSS",
        "peak_cold_mib": "First patch RSS",
        "peak_edits_mib": "Mixed edits RSS",
        "allocated_mib": "Disk allocation",
    },
    "history": {
        "write_ms": "Small write",
        "shared_ms": "Deferred fee",
        "order_ms": "Dirty order",
        "reopen_to_graph_ms": "History reopen",
    },
}


def collect(folders, stages=STAGES):
    report = {"workers": {}, "series": {}}
    for stage, folder in zip(stages, folders, strict=True):
        runs = {}
        for name in METRICS:
            stats = json.loads((folder / f"{name}-summary.json").read_text())
            environment = {k: stats[k] for k in ("platform", "rust", "trials")}
            if report.setdefault("environment", environment) != environment:
                raise ValueError(f"{folder}: environment changed")
            worker = stats["worker_sha256"]
            if report["workers"].setdefault(stage, worker) != worker:
                raise ValueError(f"{folder}: different binaries")
            runs[name] = json.loads((folder / f"{name}.json").read_text())
            if set(runs[name]) != set(SIZES):
                raise ValueError(f"{folder}: missing size")
        for size in SIZES:
            for a, b in zip(runs["mixed"][size], runs["history"][size], strict=True):
                if a[0] != b[0] or a[0]["stages"][-1]["nodes"] != int(size) + 2:
                    raise ValueError(f"{folder}: different initial states")
        report["series"][stage] = {
            name: {n: samples(trials, name == "history") for n, trials in run.items()}
            for name, run in runs.items()
        }
    if len(set(report["workers"].values())) != len(stages):
        raise ValueError("a binary was used for two stages")
    return report


def tables(report):
    for size, label in zip(SIZES, ("10K", "100K", "1M"), strict=True):
        print(f"### {label} application nodes\n")
        print("| Measure | PR 04 | A | B | C | D | E | Total change |")
        print("| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
        for name, measures in METRICS.items():
            for key, desc in measures.items():
                values = [median(report["series"][stage][name][size][key]) for stage in STAGES]
                unit = "ms" if key.endswith("_ms") else "MiB"
                cells = [f"{desc}, {unit}", f"{values[0]:,.2f}"]
                for previous, value in zip(values, values[1:]):
                    cells.append(f"{value:,.2f} ({value / previous - 1:+.1%})")
                cells.append(f"{values[-1] / values[0] - 1:+.1%}")
                print("| " + " | ".join(cells) + " |")
        print()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "folders",
        type=Path,
        nargs=len(STAGES),
        help="base, encode, reader, packed, paged and chunked folders",
    )
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    report = collect(args.folders)
    args.out.write_text(json.dumps(report, sort_keys=True) + "\n")
    tables(report)


if __name__ == "__main__":
    main()
