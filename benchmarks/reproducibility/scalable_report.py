"""Check all PR 06.5 trials and compare adjacent revisions."""

import argparse
import json
from pathlib import Path
import re
from statistics import median

from .performance_report import METRICS, SIZES, collect
from .portable import RECEIPTS, SCALABLE
from .portable_report import EXTRA, PORTABLE, row, validate_performance
from .scalable import LIMIT, MODES, check
from .selection_report import labeled
from .stages import cases


def profile(path):
    text = path.read_text().split("Total number in stack")[0]
    symbols = ("capture_selection", "snapshot_with", "select", "trace_context", "solve_inner")
    return {
        key: sum(int(v) for v in re.findall(r" (\d+) [^\s]*::" + key + "::h", text))
        for key in symbols
    }


def validate(data, stages=SCALABLE):
    if set(data["series"]) != set(SIZES) or data["limit_s"] != LIMIT:
        raise ValueError("wrong sizes or time limit")
    hashes = data["sha256"]
    if set(hashes) != set(stages) or len(set(hashes.values())) != len(stages):
        raise ValueError("missing or duplicate binary")
    for n, group in data["series"].items():
        if set(group) != set(stages):
            raise ValueError("incomplete stage matrix")
        outputs = {}
        for stage, trials in group.items():
            if len(trials) != 5:
                raise ValueError("incomplete trials")
            for trial in trials:
                check(trial, int(n), "archive" if stages == RECEIPTS else stage)
                outputs.setdefault("normal", set()).add(
                    (trial["off"]["bytes"], trial["off"]["digest"])
                )
                for mode in ("export", "thin", "archive"):
                    if mode in trial:
                        sample = trial[mode]
                        key = stage if stages == SCALABLE and stage in ("base", "compact") else mode
                        values = (sample["save"]["id"], sample["bytes"])
                        outputs.setdefault(key, set()).add(values)
        if any(len(items) != 1 for items in outputs.values()):
            raise ValueError("package identity or render changed")


def report(runs, logs):
    data = collect([runs / "p65-control" / s for s in SCALABLE], SCALABLE)
    data["cases"] = {s: cases(runs / ("p65-cases-" + s)) for s in SCALABLE}
    if any(result != data["cases"]["base"] for result in data["cases"].values()):
        raise ValueError("strict results changed")
    data["portable"] = json.loads((runs / "p65-portable/portable.json").read_text())
    if data["portable"]["sha256"]["base"] != data["workers"]["base"]:
        raise ValueError("different setup worker")
    validate_performance(data["portable"]["series"], SCALABLE)
    data["scalable"] = json.loads((runs / "p65-selection/scalable.json").read_text())
    validate(data["scalable"])
    data["e05"] = labeled(logs / "debug.log")
    if data["e05"] != labeled(logs / "release.log"):
        raise ValueError("debug and release differ")
    data["paired"] = json.loads((runs / "p65-selection/paired.json").read_text())
    for key in ("small", "cold_manifest"):
        pairs = data["paired"][key]
        if len(pairs) != 6 or any(set(pair) != {"base", "archive"} for pair in pairs):
            raise ValueError("incomplete paired controls")
    data["profile"] = {n: profile(logs / (n + ".sample")) for n in SIZES}
    return data


def heading(label, stages):
    base = "PR 06.5" if stages == RECEIPTS else "PR 06"
    print("| " + label + " | " + base + " | " + " | ".join("ABCDE"[: len(stages) - 1]) + " |")
    print("| --- |" + " ---: |" * len(stages))


def samples(trial):
    for mode in MODES:
        for metric, label in [
            ("open_ms", "Open"),
            ("select_ms", "Select and render"),
            ("peak_mib", "Peak RSS"),
        ]:
            unit = "MiB" if metric == "peak_mib" else "ms"
            yield f"{label} ({mode}), {unit}", trial[mode][metric]
    if "limit" in trial:
        yield "Rejected export RSS, MiB", trial["limit"]["save"]["peak_mib"]
        return
    for mode, name in [("export", "Full"), ("thin", "Decision only")]:
        if mode not in trial:
            continue
        sample = trial[mode]
        yield name + " size, MiB", sample["bytes"] / 2**20
        yield name + " capture, ms", sample["save"]["save_ms"]
        yield name + " capture RSS, MiB", sample["save"]["peak_mib"]
        for scope in ("decision", "full"):
            if scope not in sample:
                continue
            result = sample[scope]
            if scope == "decision":
                yield name + " verification, ms", result["verify_ms"]
            yield f"{name} / {scope} rebuild, ms", result["rebuild_ms"]
            yield f"{name} / {scope} with verify, ms", result["verify_ms"] + result["rebuild_ms"]
            yield f"{name} / {scope} RSS, MiB", result["peak_mib"]
    if "archive" in trial:
        archive = trial["archive"]
        latest = archive["save"]
        for key in ("save", "update", "repeat", "export"):
            yield "Archive " + key + ", ms", latest[key + "_ms"]
        yield "Archive process RSS, MiB", latest["peak_mib"]
        yield "Initial objects, MiB", latest["initial"]["bytes"] / 2**20
        yield "New objects, MiB", latest["added"]["bytes"] / 2**20
        yield "Repeat objects, MiB", latest["repeat"]["bytes"] / 2**20
        yield "Edited export, MiB", archive["bytes"] / 2**20
        yield "Edited full rebuild, ms", archive["full"]["rebuild_ms"]


def tables(data, stages=SCALABLE):
    for n, label in zip(SIZES, ("10K", "100K", "1M"), strict=True):
        print(f"### {label} application nodes\n")
        heading("All current nodes", stages)
        summary = {}
        for s in stages:
            for trial in data["scalable"]["series"][n][s]:
                for key, value in samples(trial):
                    summary.setdefault(key, {}).setdefault(s, []).append(value)
        for key, group in summary.items():
            row(key, [median(group[s]) if s in group else None for s in stages])
        print()
        heading("Strict store", stages)
        for group, metrics in METRICS.items():
            for metric, desc in metrics.items():
                values = [median(data["series"][s][group][n][metric]) for s in stages]
                row(desc + (", ms" if metric.endswith("_ms") else ", MiB"), values)
        print()
        heading("Explicit selection of 10 bills", stages)
        series = data["portable"]["series"][n]
        for metric, desc in {**PORTABLE, **EXTRA}.items():
            row(desc, [median(t[metric] for t in series[s]) for s in stages])
        print()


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
