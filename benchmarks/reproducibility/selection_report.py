"""Validate the PR 06 evidence and print the adjacent stage comparisons."""

import argparse
import json
from pathlib import Path
from statistics import median

from .performance_report import METRICS, SIZES, collect
from .portable import SELECTION
from .portable_report import EXTRA, PORTABLE, row, validate_performance
from .selection import ARMS, LIMIT, MODES
from .stages import cases


def labeled(log):
    rows = [json.loads(s[4:]) for s in log.read_text().splitlines() if s.startswith("E05 ")]
    rows.sort(key=lambda r: r["case"])
    if (
        [r["case"] for r in rows] != list(range(100))
        or any(r["status"] != "pass" for r in rows)
        or len({r["id"] for r in rows}) != 100
    ):
        raise ValueError(f"incomplete labeled suite in {log}")
    return rows


def validate_selection(data):
    if set(data["series"]) != set(SIZES) or data["limit_s"] != LIMIT:
        raise ValueError("wrong sizes or time limit")
    hashes = data["sha256"]
    if set(hashes) != set(SELECTION) or len(set(hashes.values())) != len(SELECTION):
        raise ValueError("missing or duplicate selection binary")
    for n, stages in data["series"].items():
        if {(s, m) for s in stages for m in stages[s]} != set(ARMS):
            raise ValueError("incomplete comparison")
        outputs = set()
        for s, m in ARMS:
            trials = stages[s][m]
            if len(trials) != 5:
                raise ValueError("incomplete trial series")
            for trial in trials:
                if "timeout_s" in trial:
                    raise ValueError(f"timeout at {n}/{s}/{m}: {trial}")
                if (
                    trial["selected"] != int(n)
                    or min(trial[k] for k in ("open_ms", "select_ms", "peak_mib", "bytes")) <= 0
                ):
                    raise ValueError("invalid selection")
                outputs.add((trial["bytes"], trial["digest"]))
        if len(outputs) != 1:
            raise ValueError(f"render changed at size {n}")
    digest = data["series"][SIZES[0]]["base"]["off"][0]["digest"]
    transfers = data["transfers"]
    if len(transfers) != 5 or len({(t["export"]["id"], t["bytes"]) for t in transfers}) != 1:
        raise ValueError("inconsistent transfers")
    for trial in transfers:
        for mode in ("decision", "full"):
            result = trial[mode]
            if result["id"] != trial["export"]["id"] or result["digest"] != digest:
                raise ValueError("offline rebuild changed")


def validate_snapshots(data, selection):
    if set(data["series"]) != set(SIZES) or set(data["limits"]) != set(SIZES[1:]):
        raise ValueError("missing snapshot sizes")
    if not all(r.get("refused") for r in data["limits"].values()):
        raise ValueError("unexpected export result")
    for n, rows in data["series"].items():
        reference = selection["series"][n]["base"]["off"][0]
        if len(rows) != 5 or any(
            r.get("digest") != reference["digest"]
            or r.get("selected") != int(n)
            or min(r["full_ms"], r["decision_ms"], r["peak_mib"]) <= 0
            for r in rows
        ):
            raise ValueError(f"snapshot repeat failed at {n}")


def report(runs, logs):
    data = collect([runs / "p6-control" / s for s in SELECTION], SELECTION)
    data["cases"] = {s: cases(runs / ("p6-cases-" + s)) for s in SELECTION}
    if any(result != data["cases"]["base"] for result in data["cases"].values()):
        raise ValueError("strict cases changed")
    data["portable"] = json.loads((runs / "p6-portable/portable.json").read_text())
    if data["portable"]["sha256"]["base"] != data["workers"]["base"]:
        raise ValueError("different setup worker")
    validate_performance(data["portable"]["series"], SELECTION)
    data["selection"] = json.loads((runs / "p6-selection/selection.json").read_text())
    validate_selection(data["selection"])
    data["snapshots"] = json.loads((runs / "p6-selection/snapshots.json").read_text())
    validate_snapshots(data["snapshots"], data["selection"])
    data["e05"] = labeled(logs / "ctest.log")
    if data["e05"] != labeled(logs / "release-e05.log"):
        raise ValueError("debug and release differ")
    return data


def heading(label):
    print(f"| {label} | PR 05.5 | A | B | C |")
    print("| --- | ---: | ---: | ---: | ---: |")


def tables(data):
    for n, label in zip(SIZES, ("10K", "100K", "1M"), strict=True):
        selection = data["selection"]["series"][n]
        example = selection["base"]["off"][0]
        print(f"### {label} application nodes\n")
        print(f"All 45 runs returned {int(n):,} public nodes and {example['bytes']:,} bytes.\n")
        heading("All current nodes")
        for mode in MODES:
            for metric, label in [
                ("open_ms", "Open, ms"),
                ("select_ms", "Select and render, ms"),
                ("peak_mib", "Peak RSS, MiB"),
            ]:
                row(
                    f"{label} ({mode})",
                    [
                        median(t[metric] for t in selection[s][mode])
                        if mode in selection[s]
                        else None
                        for s in SELECTION
                    ],
                )
        print()
        heading("Strict store")
        for group, metrics in METRICS.items():
            for metric, desc in metrics.items():
                values = [median(data["series"][s][group][n][metric]) for s in SELECTION]
                row(desc + (", ms" if metric.endswith("_ms") else ", MiB"), values)
        print()
        heading("Explicit selection of 10 bills")
        series = data["portable"]["series"][n]
        for metric, desc in {**PORTABLE, **EXTRA}.items():
            row(desc, [median(t[metric] for t in series[s]) for s in SELECTION])
        print()
    print("### Repeat from a snapshot in memory, C only\n")
    print("| Nodes | Frozen weights, ms | Recreate candidates, ms | Process peak RSS, MiB |")
    print("| --- | ---: | ---: | ---: |")
    for n in SIZES:
        trials = data["snapshots"]["series"][n]
        cells = [
            f"{median(t[k] for t in trials):,.1f}" for k in ("decision_ms", "full_ms", "peak_mib")
        ]
        print(f"| {int(n):,} | " + " | ".join(cells) + " |")
    print()
    print("### Offline all-current transfer at 10K\n")
    print("| Operation | Median, ms | Range, ms | Process peak RSS, MiB |")
    print("| --- | ---: | ---: | ---: |")
    for mode in ("export", "decision", "full"):
        results = [x[mode] for x in data["selection"]["transfers"]]
        keys = ("save_ms",) if mode == "export" else ("verify_ms", "rebuild_ms")
        rss = median(t["peak_mib"] for t in results)
        for key in keys:
            times = [t[key] for t in results]
            title = mode + " / " + key.removesuffix("_ms")
            print(
                f"| {title} | {median(times):.1f} | {min(times):.1f}–{max(times):.1f} | {rss:.1f} |"
            )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", type=Path)
    parser.add_argument("logs", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    data = report(args.runs, args.logs)
    args.out.write_text(json.dumps(data, sort_keys=True) + "\n")
    tables(data)


if __name__ == "__main__":
    main()
