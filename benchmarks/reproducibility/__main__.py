"""Run the offline baseline in isolated processes."""

import argparse
import hashlib
import json
import platform
from pathlib import Path
import sys

from .baseline import FIXTURES, ROOT, run_case


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["run"])
    parser.add_argument("--case", choices=[*FIXTURES["cases"], "all"], default="all")
    parser.add_argument(
        "--mode", choices=["baseline", "strict-store", "strict"], default="baseline"
    )
    parser.add_argument("--b1-change", choices=["code", "closure"], default="code")
    parser.add_argument("--version", default=FIXTURES["version"])
    parser.add_argument("--python", default=sys.executable)
    parser.add_argument("--mcp", default="elench-mcp")
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.repeat < 1:
        parser.error("repeat must be positive")
    if args.mode == "baseline" and args.version != FIXTURES["version"]:
        parser.error("the baseline requires its frozen package version")
    names = FIXTURES["cases"] if args.case == "all" else [args.case]
    args.out.mkdir(parents=True, exist_ok=False)
    config = dict(
        version=args.version,
        mode=args.mode,
        b1_change=args.b1_change,
        platform=platform.platform(),
        argv=sys.argv[1:],
        fixtures_sha256=hashlib.sha256((ROOT / "cases.json").read_bytes()).hexdigest(),
    )
    (args.out / "config.json").write_text(json.dumps(config, indent=2) + "\n")
    failures = 0
    with (args.out / "results.jsonl").open("w") as log:
        for trial in range(args.repeat):
            for name in names:
                result = run_case(name, args.python, args.mcp, args.b1_change, args.mode, args.version)
                failures += not result["matches_expected"]
                print(json.dumps(dict(result, trial=trial), sort_keys=True), file=log, flush=True)
    print(
        f"{args.repeat * len(names)} cases, {failures} deviations from {args.mode} expectations. See {args.out}"
    )
    return int(failures != 0)


if __name__ == "__main__":
    sys.exit(main())
