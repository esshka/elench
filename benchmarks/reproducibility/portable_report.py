"""Check the complete PR 05 matrix and print the comparison tables."""

import argparse
import json
from pathlib import Path
from statistics import median

from .performance_report import METRICS, SIZES, collect
from .portable import STAGES
from .stages import cases

ALL = ("base", *STAGES)
PORTABLE = {
    "open_ms": "Open graph, ms",
    "create_ms": "Capture A, ms",
    "next_ms": "Capture B, ms",
    "capture_rss_mib": "Capture process RSS, MiB",
    "verify_ms": "Verify, ms",
    "replay_ms": "Replay, ms",
    "rebuild_ms": "Rebuild, ms",
    "diff_ms": "Diff, ms",
    "current_ms": "Check current, ms",
    "verify_rss_mib": "Verify RSS, MiB",
    "replay_rss_mib": "Replay RSS, MiB",
    "rebuild_rss_mib": "Rebuild RSS, MiB",
}


def validate(series):
    if set(series) != set(SIZES):
        raise ValueError("missing graph size")
    for group in series.values():
        if set(group) != set(STAGES):
            raise ValueError("missing stage")
        ids = set()
        for name, samples in group.items():
            if len(samples) != 5:
                raise ValueError("incomplete trial series")
            for sample in samples:
                ids.add((sample["a"], sample["b"]))
                if sample["a"] == sample["b"] or sample["damage_checks"] != 6:
                    raise ValueError("missing edit or damage check")
                for metric in PORTABLE:
                    first = 0
                    if metric.startswith(("verify", "replay")):
                        first = 1
                    elif metric.startswith(("rebuild", "diff", "current")):
                        first = 2
                    if (metric in sample) != (STAGES.index(name) >= first):
                        raise ValueError(f"{name} has incorrect scope for {metric}")
        if len(ids) != 1:
            raise ValueError("non-deterministic lock")


def row(label, values):
    previous = None
    cells = [label]
    for value in values:
        if value is None:
            cells.append("—")
            continue
        cell = f"{value:,.3f}" if value < 1 else f"{value:,.2f}"
        if previous:
            cell += f" ({value / previous - 1:+.1%})"
        previous = value
        cells.append(cell)
    print("| " + " | ".join(cells) + " |")


def tables(data):
    for n, label in zip(SIZES, ("10K", "100K", "1M"), strict=True):
        print(f"### {label} application nodes\n")
        print("| Measure | PR 04.1 | PR 05.1 | PR 05.2 | PR 05.3 | PR 05.4 |")
        print("| --- | ---: | ---: | ---: | ---: | ---: |")
        for group, metrics in METRICS.items():
            for metric, desc in metrics.items():
                values = [median(data["series"][s][group][n][metric]) for s in ALL]
                row(desc + (", ms" if metric.endswith("_ms") else ", MiB"), values)
        print("\n| Portable operation | PR 05.1 | PR 05.2 | PR 05.3 | PR 05.4 |")
        print("| --- | ---: | ---: | ---: | ---: |")
        series = data["portable"]["series"][n]
        for metric, desc in PORTABLE.items():
            row(
                desc,
                [
                    median(x[metric] for x in series[s]) if metric in series[s][0] else None
                    for s in STAGES
                ],
            )
        print()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--pilot", action="store_true")
    args = parser.parse_args()
    data = collect([args.runs / "p5-control" / s for s in ALL], ALL)
    if args.pilot:
        pilot = collect([args.runs / ("p5-" + s) for s in ALL], ALL)
        if pilot["workers"] != data["workers"]:
            raise ValueError("the pilot used different binaries")
        data["excluded_pilot"] = pilot["series"]
    data["cases"] = {s: cases(args.runs / ("p5-cases-" + s)) for s in ALL}
    data["portable"] = json.loads((args.runs / "p5-portable/portable.json").read_text())
    if data["portable"]["sha256"]["base"] != data["workers"]["base"]:
        raise ValueError("different setup worker")
    validate(data["portable"]["series"])
    args.out.write_text(json.dumps(data, sort_keys=True) + "\n")
    tables(data)


if __name__ == "__main__":
    main()
