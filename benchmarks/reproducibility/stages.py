"""Collect compact samples for the PR 03 and PR 04 comparison."""

import argparse
import json
from pathlib import Path


def cases(folder):
    counts = {}
    for change in ("code", "closure"):
        lines = (folder / change / "results.jsonl").read_text().splitlines()
        for line in lines:
            row = json.loads(line)
            name = row["case"]
            if name == "B1":
                name += "-" + row["change"]
            counter = counts.setdefault(
                name, dict(trials=0, wrong_value=0, blocked=0, wrong_reads=0)
            )
            counter["trials"] += 1
            counter["wrong_value"] += bool(row["value_mismatches"])
            counter["wrong_reads"] += row["reads"] != [step["reads"] for step in row["reference"]]
            counter["blocked"] += row.get("blocked_before_sync", False)
            if not row.get("matches_expected", row["matches_baseline"]):
                raise ValueError("unexpected case result")
    if set(counts) != {"B1-code", "B1-closure", "B2", "B3"} or any(
        entry["trials"] != 30 for entry in counts.values()
    ):
        raise ValueError("incomplete suite")
    return counts


def samples(trials, history):
    if len(trials) != 5:
        raise ValueError("expected five trials")
    result = {}
    for trial in trials:
        stages = {stage["name"]: stage for worker in trial for stage in worker["stages"]}
        for worker in trial:
            result.setdefault("peak_" + worker["phase"] + "_mib", []).append(worker["peak_mib"])
        for name, stage in stages.items():
            label = "write" if name.startswith("write_") else name
            result.setdefault(label + "_ms", []).append(round(stage["ms"], 4))
        for label, names in [
            ("initial", ("load", "derive")),
            ("reopen_to_graph", ("reopen", "reopen_first", "reopen_graph")),
        ]:
            total = sum(stages[name]["ms"] for name in names)
            result.setdefault(label + "_ms", []).append(round(total, 4))
        for key in ("compute_ms", "commit_ms"):
            result.setdefault("derive_" + key, []).append(round(stages["derive"][key], 4))
        result.setdefault("allocated_mib", []).append(
            round(stages["shared"]["allocated_bytes"] / 2**20, 4)
        )
        if history and len([k for k in stages if k.startswith("write_")]) != 20:
            raise ValueError("incomplete write series")
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folders", type=Path, nargs=3, help="baseline, strict store, derivations")
    parser.add_argument("--strict-cases", type=Path)
    args = parser.parse_args()
    result = {}
    for label, path in zip(("baseline", "store", "derivations"), args.folders, strict=True):
        source = args.strict_cases if label == "derivations" and args.strict_cases else path
        result[label] = {"cases": cases(source)}
        for name in ("mixed", "history"):
            folder = path / "atomic"
            if name == "history":
                folder /= "history"
            sizes = json.loads((folder / "samples.json").read_text())
            if set(sizes) != {"10000", "100000", "1000000"}:
                raise ValueError("missing graph size")
            result[label][name] = {k: samples(v, name == "history") for k, v in sizes.items()}
    print(json.dumps(result, sort_keys=True))


if __name__ == "__main__":
    main()
