"""Validate PR 07 against the original fixtures and print adjacent comparisons."""

import argparse
import json
from pathlib import Path
from statistics import median

from . import receipts
from .performance_report import collect
from .portable import RECEIPTS
from .portable_report import row, validate_performance
from .scalable_report import tables, validate
from .selection_report import labeled
from .stages import cases


def scenarios(rows, fixtures):
    expected = {
        (x["id"], arm, i): (x["kind"], i + 1 == len(x["updates"]))
        for x in fixtures
        for arm in ("full", "agent", "missing")
        for i in range(len(x["updates"]))
    }
    actual = {(r["id"], r["arm"], r["step"]): (r["kind"], r["last"]) for r in rows}
    if len(rows) != len(actual) or expected != actual:
        raise ValueError("incomplete DUNE experiment")
    if any(r["known_stale"] or not r["receipt"] for r in rows):
        raise ValueError("unresolved edge or missing receipt")
    result = {}
    for arm in ("full", "agent", "missing"):
        steps = [r for r in rows if r["arm"] == arm]
        final = [r for r in steps if r["last"]]
        changed = [r for r in final if "update" in r["kind"]]
        result[arm] = dict(
            steps=len(steps),
            correct_steps=sum(r["correct"] for r in steps),
            stale_nodes=sum(r["external_stale"] for r in steps),
            final=len(final),
            correct_final=sum(r["correct"] for r in final),
            changed=len(changed),
            correct_changed=sum(r["correct"] for r in changed),
            **{k: sum(r[k] for r in final) for k in ("hits", "gold", "declared")},
        )
    return result


def rules(path):
    traces = [json.loads(s[4:]) for s in path.read_text().splitlines() if s.startswith("E08 ")]
    expected = {"accepted", "rejected", "shorter", "ucb", "low", "high"}
    if len(traces) != len(expected) or {t["case"] for t in traces} != expected:
        raise ValueError("incomplete rule experiment")
    return sorted(traces, key=lambda t: t["case"])


def report(runs, logs):
    data = collect([runs / "p7-control" / s for s in RECEIPTS], RECEIPTS)
    data["cases"] = {s: cases(runs / ("p7-cases-" + s)) for s in RECEIPTS}
    if any(c != data["cases"]["base"] for c in data["cases"].values()):
        raise ValueError("strict results changed")
    data["portable"] = json.loads((runs / "p7-portable/portable.json").read_text())
    if data["portable"]["sha256"]["base"] != data["workers"]["base"]:
        raise ValueError("different setup binary")
    validate_performance(data["portable"]["series"], RECEIPTS)
    data["scalable"] = json.loads((runs / "p7-selection/scalable.json").read_text())
    validate(data["scalable"], RECEIPTS)
    data["calls"] = json.loads((runs / "p7-calls/calls.json").read_text())
    receipts.validate(data["calls"])
    data["paired"] = json.loads((runs / "p7-calls/paired.json").read_text())
    if len(data["paired"]) != 10 or any(set(pair) != {"base", "rules"} for pair in data["paired"]):
        raise ValueError("incomplete paired rechecks")
    data["memory"] = json.loads((runs / "p7-calls/memory.json").read_text())
    reference = data["scalable"]["series"]["1000000"]["base"][0]["export"]["full"]
    if len(data["memory"]) != 4 or any(
        pair[s]["full"]["id"] != reference["id"]
        or pair[s]["render"]["digest"] != reference["digest"]
        for pair in data["memory"]
        for s in ("base", "rules")
    ):
        raise ValueError("invalid paired memory series")
    data["e05"] = labeled(logs / "release.log")
    data["e08"] = rules(logs / "release.log")
    if data["e08"] != rules(logs / "e08.log"):
        raise ValueError("different gate history")
    if (logs / "dune.jsonl").read_bytes() != (logs / "dune-final.jsonl").read_bytes():
        raise ValueError("DUNE results changed")
    data["e07"] = [json.loads(s) for s in (logs / "dune.jsonl").read_text().splitlines()]
    fixtures = Path(__file__).resolve().parents[1] / "drm_gen.jsonl"
    data["summary"] = scenarios(
        data["e07"], [json.loads(s) for s in fixtures.read_text().splitlines()]
    )
    return data


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runs", type=Path)
    parser.add_argument("logs", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    data = report(args.runs, args.logs)
    args.out.write_text(json.dumps(data, sort_keys=True) + "\n")
    print("### Batched observations\n")
    print("| Items and operation | A | B | C |")
    print("| --- | ---: | ---: | ---: |")
    for n in receipts.SIZES:
        group = data["calls"]["series"][str(n)]
        for key, label in receipts.TIMES.items():
            row(f"{n:,} / {label}, ms", [median(t[key] for t in group[s]) for s in receipts.STAGES])
        row(f"{n:,} / Transfer, MiB", [group[s][0]["bytes"] / 2**20 for s in receipts.STAGES])
    print()
    tables(data, RECEIPTS)


if __name__ == "__main__":
    main()
