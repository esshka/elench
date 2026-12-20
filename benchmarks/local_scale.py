"""Time native local writes and measure peak RSS in isolated macOS or Linux workers."""

import argparse
import json
import os
import pathlib
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent
PROBE = ROOT.parent / "target/release/examples/local_scale"
MIB = 1024**2


def worker(path, nodes, phase, mode):
    with tempfile.TemporaryFile() as output:
        actions = [(os.POSIX_SPAWN_DUP2, output.fileno(), 1)]
        args = [str(PROBE), str(path), str(nodes), phase]
        if mode:
            args.append(mode)
        pid = os.posix_spawn(args[0], args, os.environ, file_actions=actions)
        _, status, usage = os.wait4(pid, 0)
        if status:
            raise RuntimeError(f"{phase} worker failed with status {status}")
        output.seek(0)
        stages = json.load(output)
    # Darwin reports bytes. Linux reports KiB.
    peak = usage.ru_maxrss / (MIB if sys.platform == "darwin" else 1024)
    return dict(phase=phase, peak_mib=round(peak, 2), stages=stages)


def run(nodes, history, mode):
    phases = ("setup", "history", "diagnose") if history else ("setup", "edits", "verify")
    with tempfile.TemporaryDirectory(prefix="elench-scale-") as folder:
        path = pathlib.Path(folder) / "graph.redb"
        workers = [worker(path, nodes, "setup", mode)]
        if not history and mode == "--atomic":
            copy = path.with_name("cold.redb")
            shutil.copyfile(path, copy)
            for phase in ("manifest", "cold"):
                workers.append(worker(copy, nodes, phase, mode))
        workers.extend(worker(path, nodes, phase, mode) for phase in phases[1:])
        return workers


def summarize(trials, *, atomic=False):
    def median(values):
        return round(statistics.median(values), 2)

    medians = {}
    peaks = {}
    totals = {}
    for workers in zip(*trials, strict=True):
        peaks[workers[0]["phase"]] = median(w["peak_mib"] for w in workers)
        for samples in zip(*(w["stages"] for w in workers), strict=True):
            first = samples[0]
            name = first["name"]
            assert all(item["name"] == name and item["nodes"] == first["nodes"] for item in samples)
            times = [s["ms"] for s in samples]
            medians[name] = dict(
                ms=median(times),
                min_ms=round(min(times), 2),
                max_ms=round(max(times), 2),
                rss_mib=median(s["rss_kib"] / 1024 for s in samples)
                if all(s["rss_kib"] for s in samples)
                else None,
                file_mib=median(s["file_bytes"] / MIB for s in samples),
                allocated_mib=median(s["allocated_bytes"] / MIB for s in samples),
                nodes=first["nodes"],
                generation=first["generation"],
            )
            for k in ("clone_ms", "compute_ms", "commit_ms"):
                if k in first:
                    medians[name][k] = median(s[k] for s in samples)
    by_trial = [{s["name"]: s["ms"] for w in trial for s in w["stages"]} for trial in trials]
    result = dict(stages=medians, peak_mib=peaks)
    result["initial_ms"] = median(t["load"] + t["derive"] for t in by_trial)
    for name in ("open", "reopen"):
        if name + "_graph" in medians:
            result[name + "_to_read_ms"] = median(t[name] + t[name + "_first"] for t in by_trial)
            result[name + "_to_graph_ms"] = median(
                t[name] + t[name + "_first"] + t[name + "_graph"] for t in by_trial
            )
    if "write_1" in medians:
        result["history_write_ms"] = median(t[f"write_{i}"] for t in by_trial for i in range(1, 21))
    else:
        for name in ("one", "bulk", "shared"):
            totals[name] = median(
                t[name] if atomic else t[name] + t[name + "_refresh"] for t in by_trial
            )
        result["edit_and_refresh_ms"] = totals
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--nodes", type=int, nargs="+", default=[10000, 100000])
    parser.add_argument("--trials", type=int, default=5)
    parser.add_argument("--run", default="local-scale")
    parser.add_argument(
        "--history", action="store_true", help="time 20 small writes and the shared dependency walk"
    )
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--atomic", action="store_true", help="commit patches and refresh together")
    modes.add_argument("--patch", action="store_true", help="apply the same edits as partial updates")
    args = parser.parse_args()
    if sys.platform not in ("darwin", "linux"):
        parser.error("use macOS or Linux for wait4 RSS measurements")
    if (
        args.trials < 1
        or any(n < 1000 or n % 5 for n in args.nodes)
        or len(set(args.nodes)) != len(args.nodes)
    ):
        parser.error("use positive trials and distinct multiples of five at least 1000")
    folder = ROOT / "runs" / args.run
    mode = "--atomic" if args.atomic else "--patch" if args.patch else None
    if mode:
        folder = folder / mode.removeprefix("--")
    if args.history:
        folder = folder / "history"
    folder.mkdir(parents=True, exist_ok=True)
    report = dict(
        system=platform.system(),
        arch=platform.machine(),
        release=platform.release(),
        rust=subprocess.check_output(["rustc", "--version"], text=True).strip(),
        trials=args.trials,
        patch=args.patch or args.atomic,
        atomic=args.atomic,
    )
    results = {n: [] for n in args.nodes}
    for i in range(args.trials):
        for n in args.nodes if i % 2 == 0 else args.nodes[::-1]:
            trial = run(n, args.history, mode)
            results[n].append(trial)
            print(
                i + 1,
                n,
                [(s["name"], round(s["ms"], 1)) for w in trial for s in w["stages"]],
                [w["peak_mib"] for w in trial],
                flush=True,
            )
            (folder / "samples.json").write_text(json.dumps(results, indent=2, sort_keys=True) + "\n")
    report["sizes"] = {n: summarize(runs, atomic=args.atomic) for n, runs in results.items()}
    (folder / "summary.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")


if __name__ == "__main__":
    main()
