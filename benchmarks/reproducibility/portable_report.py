"""Check the complete PR 05 matrix and print the comparison tables."""

import argparse
import json
from pathlib import Path
from statistics import median

from .performance_report import METRICS, SIZES, collect
from .portable import PERFORMANCE, SELECTION, STAGES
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


ARCHIVE = {
    "save_ms": "Archive A, ms",
    "update_ms": "Archive B, ms",
    "repeat_ms": "Repeat B, ms",
    "export_ms": "Export archived B, ms",
    "archive_rss_mib": "Archive process RSS, MiB",
}
EXTRA = {"open_create_ms": "Open plus capture A, ms", **ARCHIVE}


def validate_performance(series, stages=PERFORMANCE):
    if set(series) != set(SIZES):
        raise ValueError("missing graph size")
    for group in series.values():
        if set(group) != set(stages):
            raise ValueError("missing stage")
        ids = set()
        for name, samples in group.items():
            if len(samples) != 5:
                raise ValueError("incomplete trial series")
            for sample in samples:
                ids.add((sample["a"], sample["b"]))
                if sample["a"] == sample["b"] or sample["damage_checks"] != 6:
                    raise ValueError("missing edit or damage check")
                if any(sample[k] < 0 for k in (*PORTABLE, "open_create_ms")):
                    raise ValueError("invalid measurement")
                loose = stages == PERFORMANCE and name in ("base", "indexed")
                if sample["files"] != (87 if loose else 2):
                    raise ValueError("unexpected object layout")
                if (
                    sample["objects"],
                    sample["shared"],
                    sample["manifest_bytes"],
                    sample["object_bytes"],
                    sample["new_bytes"],
                ) != (86, 78, 25383, 28214, 5011):
                    raise ValueError("unexpected selection")
                enabled = stages == SELECTION or name in PERFORMANCE[3:]
                if any((k in sample) != enabled for k in ARCHIVE):
                    raise ValueError("incorrect archive scope")
                if enabled and (
                    sample["added"] != {"bytes": 5011, "objects": 8}
                    or sample["initial"] != {"bytes": 28214, "objects": 86}
                ):
                    raise ValueError("incorrect object reuse")
        if len(ids) != 1:
            raise ValueError("non-deterministic lock")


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


def tables(data, performance=False):
    stages = PERFORMANCE if performance else ALL
    portable_stages = PERFORMANCE if performance else STAGES
    measures = {**PORTABLE, **EXTRA} if performance else PORTABLE
    names = (
        ["PR 05", "A", "B", "C", "D", "E"]
        if performance
        else ["PR 04.1", "PR 05.1", "PR 05.2", "PR 05.3", "PR 05.4"]
    )

    def heading(title, cols):
        print("| " + title + " | " + " | ".join(cols) + " |")
        print("| --- |" + " ---: |" * len(cols))

    for n, label in zip(SIZES, ("10K", "100K", "1M"), strict=True):
        print(f"### {label} application nodes\n")
        heading("Measure", names)
        for group, metrics in METRICS.items():
            for metric, desc in metrics.items():
                values = [median(data["series"][s][group][n][metric]) for s in stages]
                row(desc + (", ms" if metric.endswith("_ms") else ", MiB"), values)
        print()
        heading("Portable operation", names if performance else names[1:])
        series = data["portable"]["series"][n]
        for metric, desc in measures.items():
            row(
                desc,
                [
                    median(x[metric] for x in series[s]) if metric in series[s][0] else None
                    for s in portable_stages
                ],
            )
        print()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", type=Path)
    parser.add_argument("out", type=Path)
    flags = parser.add_mutually_exclusive_group()
    flags.add_argument("--pilot", action="store_true")
    flags.add_argument("--performance", action="store_true")
    args = parser.parse_args()
    prefix = "p55" if args.performance else "p5"
    stages = PERFORMANCE if args.performance else ALL
    data = collect([args.runs / (prefix + "-control") / s for s in stages], stages)
    if args.pilot:
        pilot = collect([args.runs / ("p5-" + s) for s in ALL], ALL)
        if pilot["workers"] != data["workers"]:
            raise ValueError("the pilot used different binaries")
        data["excluded_pilot"] = pilot["series"]
    data["cases"] = {s: cases(args.runs / (prefix + "-cases-" + s)) for s in stages}
    data["portable"] = json.loads((args.runs / (prefix + "-portable/portable.json")).read_text())
    if data["portable"]["sha256"]["base"] != data["workers"]["base"]:
        raise ValueError("different setup worker")
    check = validate_performance if args.performance else validate
    check(data["portable"]["series"])
    args.out.write_text(json.dumps(data, sort_keys=True) + "\n")
    tables(data, args.performance)


if __name__ == "__main__":
    main()
