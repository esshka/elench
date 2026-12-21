"""E11. Rotate the released, compatible, strict and capture workers."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
from tempfile import TemporaryDirectory

from . import performance, portable, scalable, selection


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def captures(graph, size, workers):
    worker = workers["portable"]
    result = portable.trial(worker, "edits", graph, size)
    with TemporaryDirectory() as tmp:
        path = Path(tmp)
        scalable.copy_fixture(graph, path / "graph.redb")
        performance.local_scale.PROBE = worker
        repeated = performance.local_scale.worker(path, size, "repeated", None)
        result["repeat"] = repeated["stages"]
        result["repeat_peak_mib"] = repeated["peak_mib"]
    render = selection.measure(workers["selection"], graph, size, "render")
    full = scalable.transfer(workers["selection"], graph, size, "export")
    result.update(render=render, full=full)
    if "timeout_s" not in render and "timeout_s" not in full["save"]:
        assert render["selected"] == size
        for scope in ("decision", "full"):
            check = full[scope]
            if "timeout_s" not in check:
                assert check["digest"] == render["digest"]
                assert check["id"] == full["save"]["id"]
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("release", type=Path)
    parser.add_argument("out", type=Path)
    args = parser.parse_args()
    args.out.mkdir(parents=True, exist_ok=True)
    examples = args.release / "examples"
    workers = dict(
        old=args.old,
        current=examples / "local_scale",
        cli=args.release / "elench",
        selection=examples / "selection_scale",
        portable=examples / "portable_scale",
    )
    hashes = {name: digest(path) for name, path in workers.items()}
    config = args.out / "config.json"
    if config.exists():
        assert json.loads(config.read_text())["sha256"] == hashes
    else:
        config.write_text(
            json.dumps(
                dict(
                    platform=platform.platform(),
                    sha256=hashes,
                    rust=subprocess.check_output(
                        ["rustc", "--version"], text=True
                    ).strip(),
                    timeout_s=selection.LIMIT,
                    trials=5,
                ),
                indent=2,
            )
            + "\n"
        )
    # The damage checks in portable.trial use the CLI next to the worker.
    with TemporaryDirectory() as tmp:
        folder = Path(tmp)
        for name in ("cli", "portable"):
            alias = folder / workers[name].name
            alias.symlink_to(workers[name].resolve())
            workers[name] = alias
        graphs = {}
        for i in range(5):
            for size in portable.SIZES[:: 1 if i % 2 == 0 else -1]:
                order = "ABCD"
                shift = i % len(order)
                for arm in order[shift:] + order[:shift]:
                    path = args.out / f"{size}-{arm}-{i}.json"
                    if path.exists():
                        json.loads(path.read_text())
                        continue
                    os.environ.pop("ELENCH_SCALE_STRICT", None)
                    if arm in "CD":
                        os.environ["ELENCH_SCALE_STRICT"] = "1"
                    probe = performance.local_scale
                    probe.PROBE = workers["old" if arm == "A" else "current"].resolve()
                    if arm == "D":
                        if size not in graphs:
                            graphs[size] = folder / f"{size}.redb"
                            probe.worker(graphs[size], size, "setup", "--atomic")
                        sample = captures(graphs[size], size, workers)
                    else:
                        edits, writes = performance.trial(size)
                        sample = dict(mixed=edits, history=writes)
                    temp = path.with_suffix(".tmp")
                    temp.write_text(json.dumps(sample) + "\n")
                    temp.replace(path)
                    print(path.name, flush=True)


if __name__ == "__main__":
    main()
