"""Run mixed and history workers on independent copies of one strict setup."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
from tempfile import TemporaryDirectory

if __package__ == "reproducibility":
    # Pytest adds the benchmarks directory to the module search path.
    import local_scale
else:
    from .. import local_scale


def trial(nodes):
    with TemporaryDirectory(prefix="elench-strict-") as folder:
        db = Path(folder) / "mixed.redb"
        history = db.with_name("history.redb")
        cold = db.with_name("cold.redb")

        def run(path, phase):
            return local_scale.worker(path, nodes, phase, "--atomic")

        setup = run(db, "setup")
        shutil.copyfile(db, cold)
        shutil.copyfile(db, history)
        mixed = [
            setup,
            run(cold, "manifest"),
            run(cold, "cold"),
            run(db, "edits"),
            run(db, "verify"),
        ]
        return mixed, [setup, run(history, "history"), run(history, "diagnose")]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("worker", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument("--trials", type=int, default=5)
    parser.add_argument("--nodes", type=int, nargs="+", default=[10_000, 100_000, 1_000_000])
    args = parser.parse_args()
    if (
        args.trials < 1
        or len(set(args.nodes)) != len(args.nodes)
        or any(n < 1000 or n % 5 for n in args.nodes)
    ):
        parser.error("use positive trials and distinct multiples of five at least 1000")
    os.environ["ELENCH_SCALE_STRICT"] = "1"
    local_scale.PROBE = args.worker.resolve(strict=True)
    args.out.mkdir(parents=True, exist_ok=False)
    details = dict(
        worker_sha256=hashlib.sha256(args.worker.read_bytes()).hexdigest(),
        platform=platform.platform(),
        rust=subprocess.check_output(["rustc", "--version"], text=True).strip(),
        trials=args.trials,
    )
    mixed = {n: [] for n in args.nodes}
    history = {n: [] for n in args.nodes}
    for i in range(args.trials):
        for n in args.nodes if i % 2 == 0 else args.nodes[::-1]:
            edits, writes = trial(n)
            mixed[n].append(edits)
            history[n].append(writes)
            print(
                i + 1,
                n,
                [(s["name"], round(s["ms"], 1)) for w in edits for s in w["stages"]],
                flush=True,
            )
            for name, runs in [("mixed", mixed), ("history", history)]:
                (args.out / (name + ".json")).write_text(json.dumps(runs) + "\n")
    for name, runs in [("mixed", mixed), ("history", history)]:
        summary = {n: local_scale.summarize(values, atomic=True) for n, values in runs.items()}
        (args.out / (name + "-summary.json")).write_text(
            json.dumps(dict(details, sizes=summary), indent=2) + "\n"
        )


if __name__ == "__main__":
    main()
