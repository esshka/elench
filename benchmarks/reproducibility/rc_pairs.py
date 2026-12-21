"""Follow up the 100K manifest and 1M capture medians with alternating trials."""

import argparse
import json
import os
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory

from .performance import local_scale
from .rc_cost import digest
from .scalable import copy_fixture


def paired(paths, sample, count=20):
    trials = []
    for i in range(count):
        trials.append(
            {
                name: sample(name, paths[name])
                for name in list(paths)[:: 1 if i % 2 == 0 else -1]
            }
        )
    first, second = paths
    for name in paths:
        times = [r[name] for r in trials]
        print(name, "ms", median(times), min(times), max(times))
    print("Median paired difference, ms", median(r[second] - r[first] for r in trials))
    return trials


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("old", type=Path)
    parser.add_argument("release", type=Path)
    parser.add_argument("out", type=Path)
    parser.add_argument(
        "--original", action="store_true", help="Keep the original prefixed file layout"
    )
    args = parser.parse_args()
    examples = args.release / "examples"
    current = examples / "local_scale"
    capture = examples / "portable_scale"
    results = dict(
        sha256={p.as_posix(): digest(p) for p in [args.old, current, capture]}
    )
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        shared = root / "compatible"
        os.environ.pop("ELENCH_SCALE_STRICT", None)
        local_scale.PROBE = args.old
        local_scale.worker(shared, 100000, "setup", "--atomic")

        def manifest(_name, worker):
            local_scale.PROBE = worker
            with TemporaryDirectory(dir=tmp) as trial:
                graph = Path(trial) / "graph.redb"
                copy_fixture(shared, graph)
                return local_scale.worker(graph, 100000, "manifest", "--atomic")[
                    "stages"
                ][0]["ms"]

        results["manifest"] = paired(
            dict(released=args.old, compatible=current), manifest
        )
        prefixed = root / "strict"
        legacy = root / "preview"
        os.environ["ELENCH_SCALE_STRICT"] = "1"
        local_scale.PROBE = current
        local_scale.worker(prefixed, 1000000, "setup", "--atomic")
        # Only the synthetic fixture is used here. The redb pages stay identical.
        # Rewrite both copies in the same pattern. The initial database can
        # have sparse pages and a different physical layout from a file copy.
        rewritten = root / "rewritten"
        with (
            prefixed.open("rb") as src,
            legacy.open("xb") as dst,
            rewritten.open("xb") as other,
        ):
            prefix = src.read(4096)
            assert prefix.startswith(b"ELENCH-STRICT-01")
            if not args.original:
                other.write(prefix)
            while chunk := src.read(1024 * 1024):
                dst.write(chunk)
                if not args.original:
                    other.write(chunk)
        local_scale.PROBE = capture
        ids = set()

        def lock(_name, source):
            with TemporaryDirectory(dir=tmp) as trial:
                folder = Path(trial)
                copy_fixture(source, folder / "graph.redb")
                values = local_scale.worker(folder, 1000000, "capture", None)["stages"]
                ids.add((values["a"], values["b"]))
                return values["open_ms"] + values["create_ms"]

        results["capture"] = paired(
            dict(preview=legacy, prefixed=prefixed if args.original else rewritten),
            lock,
        )
        assert len(ids) == 1
        results["ids"] = ids.pop()
        args.out.write_text(json.dumps(results, indent=2) + "\n")


if __name__ == "__main__":
    main()
