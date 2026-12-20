"""Run the identity part of E04 on a single host in fresh processes."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
from tempfile import TemporaryDirectory

from .vectors import GOLDEN, check


def rust_tests():
    command = [
        "cargo",
        "test",
        "--locked",
        "-p",
        "elench-core",
        "--lib",
        "--no-run",
        "--message-format=json",
    ]
    lines = subprocess.check_output(command, text=True).splitlines()
    for artifact in map(json.loads, lines):
        if artifact.get("executable") and artifact["target"]["name"] == "elench_core":
            return artifact["executable"]
    raise RuntimeError("No elench-core test binary")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repeat", type=int, default=30)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    if args.repeat < 1:
        parser.error("repeat must be positive")
    binary = rust_tests()
    reader = Path(__file__).resolve().with_name("vectors.py")
    valid, invalid = check()
    header = dict(
        platform=platform.platform(),
        python=platform.python_version(),
        rust=subprocess.check_output(["rustc", "--version"], text=True).strip(),
        vectors_sha256=hashlib.sha256(GOLDEN.read_bytes()).hexdigest(),
    )
    args.out.parent.mkdir(parents=True, exist_ok=True)
    with args.out.open("x") as log:
        for trial in range(args.repeat):
            zone = ["UTC", "America/New_York", "Asia/Tokyo"][trial % 3]
            threads = 1 + trial % 4
            env = dict(
                os.environ, TZ=zone, PYTHONHASHSEED=str(trial), RUST_TEST_THREADS=str(threads)
            )
            with TemporaryDirectory() as directory:

                def run(command):
                    return subprocess.check_output(
                        command, env=env, cwd=directory, text=True, timeout=60
                    )

                result = run([binary, "derivation::tests::"])
                if (
                    "portable_vectors_and_every_truncated_prefix ... ok" not in result
                    or "typed_pipeline_matches_the_independent_fixture ... ok" not in result
                ):
                    raise RuntimeError(result)
                counts = run([sys.executable, str(reader)]).strip()
                if counts != str((valid, invalid)):
                    raise RuntimeError(counts)
                row = dict(
                    header, trial=trial, zone=zone, threads=threads, valid=valid, invalid=invalid
                )
                print(json.dumps(row, sort_keys=True), file=log, flush=True)
    print(
        f"{args.repeat} Rust/Python pairs passed on {header['platform']}. Vectors per reader: {valid} valid, {invalid} malformed."
    )


if __name__ == "__main__":
    main()
