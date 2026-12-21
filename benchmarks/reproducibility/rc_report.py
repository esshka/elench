"""Check the five paired series. Keep individual measurements and budget decisions."""

import argparse
import json
from pathlib import Path
from statistics import median

from .portable import SIZES


def stats(values):
    return [round(f(values), 3) for f in (median, min, max)]


def summarize(folder):
    output = {"config": json.loads((folder / "config.json").read_text()), "sizes": {}}
    output["samples"] = {}
    for size in SIZES:
        series = {}
        for arm in "ABCD":
            samples = [
                json.loads((folder / f"{size}-{arm}-{i}.json").read_text())
                for i in range(5)
            ]
            output["samples"][f"{size}-{arm}"] = samples
            metrics = []
            for r in samples:
                if arm == "D":
                    assert (
                        r["damage_checks"] == 6
                        and r["shared"] == 78
                        and r["new_bytes"] == 5011
                    )
                    assert not r["repeat"]["loaded"]
                    assert r["render"]["selected"] == size
                    full = r["full"]
                    assert (
                        full["full"]["digest"]
                        == full["decision"]["digest"]
                        == r["render"]["digest"]
                    )
                    metrics.append(
                        dict(
                            create=r["create_ms"],
                            cold_capture=r["open_create_ms"],
                            capture_peak=r["capture_rss_mib"],
                            verify=r["verify_ms"],
                            replay=r["replay_ms"],
                            rebuild=r["rebuild_ms"],
                            current=r["current_ms"],
                            diff=r["diff_ms"],
                            incremental=r["update_ms"],
                            export=r["export_ms"],
                            allocated=r["allocated"],
                            repeated=r["repeat"]["repeat_100_ms"],
                            render=r["render"]["select_ms"],
                            trace_peak=r["render"]["peak_mib"],
                            full_export=full["save"]["save_ms"],
                            full_bytes=full["bytes"],
                            decision=full["decision"]["verify_ms"]
                            + full["decision"]["rebuild_ms"],
                            full=full["full"]["verify_ms"] + full["full"]["rebuild_ms"],
                            full_peak=full["full"]["peak_mib"],
                        )
                    )
                else:
                    stages = {
                        s["name"]: s for phase in r["mixed"] for s in phase["stages"]
                    }
                    peaks = {phase["phase"]: phase["peak_mib"] for phase in r["mixed"]}
                    assert stages["derive"]["nodes"] == size + 2 * (arm == "C")
                    writes = [
                        s["ms"]
                        for phase in r["history"]
                        for s in phase["stages"]
                        if s["name"].startswith("write_")
                    ]
                    assert len(writes) == 20
                    metrics.append(
                        {
                            **{k: v["ms"] for k, v in stages.items()},
                            "cold_peak": peaks["cold"],
                            "setup_peak": peaks["setup"],
                            "edits_peak": peaks["edits"],
                            "write": median(writes),
                        }
                    )
            series[arm] = {k: stats([s[k] for s in metrics]) for k in metrics[0]}

        def ratio(arm, op):
            return series[arm][op][0] / max(series["A"][op][0], 0.001)

        flags = []
        for op in (
            "cold_manifest",
            "cold_one",
            "open",
            "open_first",
            "noop",
            "small",
            "one",
            "write",
        ):
            if ratio("B", op) > 1.10 and series["B"][op][0] - series["A"][op][0] > 2:
                flags.append("B." + op)
        for op, limit in [("cold_one", 1.25), ("cold_peak", 1.20)]:
            if ratio("C", op) > limit:
                flags.append("C." + op)
        output["sizes"][size] = dict(arms=series, investigate=flags)
    return output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path)
    parser.add_argument("report", type=Path)
    args = parser.parse_args()
    data = summarize(args.input)
    args.report.write_text(json.dumps(data, sort_keys=True, indent=2) + "\n")
    for size, sample in data["sizes"].items():
        print(size, "review", sample["investigate"])
        for arm, row in sample["arms"].items():
            names = (
                ("open", "cold_one", "cold_peak", "one", "bulk", "shared", "write")
                if arm != "D"
                else tuple(row)
            )
            print(arm, " ".join(f"{key}={row[key][0]}" for key in names))


if __name__ == "__main__":
    main()
