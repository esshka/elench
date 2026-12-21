"""Exchange the synthetic order across CLI, wheel and both strict MCP servers."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from elench import Engine, LocalEngine

from .portable_identity import EXPECTED, ORDER


def binary(root, name):
    return root / (name + (".exe" if os.name == "nt" else ""))


def rpc(command, store, operations, *, strict=True):
    requests = [
        {
            "id": i,
            "jsonrpc": "2.0",
            "method": "tools/call",
            "params": {"name": "elench_" + name, "arguments": args},
        }
        for i, (name, args) in enumerate(operations, 1)
    ]
    flags = ["--local", "--store", str(store)]
    if strict:
        flags.append("--strict")
    data = "".join(json.dumps(r) + "\n" for r in requests).encode()
    output = subprocess.check_output(
        [*command, *flags], input=data, timeout=60, stderr=subprocess.PIPE
    )
    replies = [json.loads(line) for line in output.splitlines()]
    assert [r["id"] for r in replies] == [r["id"] for r in requests]
    return [r["result"].get("structuredContent", r["result"]) for r in replies]


FIELD = dict(op="field", document="orders", record="A", field="price")
FORMULA = dict(op="multiply", left=FIELD, right=dict(op="literal", value=2))
KEYS = [dict(kind="output", name="total")]
SETUP = [
    ("ingest_document", dict(document="orders", records=[dict(id="A", price=100)])),
    ("define", dict(name="total", formula=FORMULA)),
]


def cli(root, *args, code=0):
    result = subprocess.run(
        [binary(root, "elench"), *args], capture_output=True, timeout=60
    )
    assert result.returncode == code, (args, result.stderr[:300], result.returncode)
    return result.stdout if code != 2 else result.stderr


def produce(root, destination):
    destination.mkdir()
    reference = None
    for name, command in [
        ("rust", [binary(root, "elench-mcp")]),
        ("python", [sys.executable, "-I", root / "elench_mcp.py"]),
    ]:
        with TemporaryDirectory() as temp:
            db = Path(temp) / "orders.redb"
            capture = ("capture_context", dict(keys=KEYS))
            first = rpc(command, db, [*SETUP, capture])[-1]
            assert first["id"] == EXPECTED
            lock = dict(id=EXPECTED)
            reports = rpc(
                command,
                db,
                [
                    ("verify_lock", lock),
                    ("redact_lock", lock),
                    ("why", dict(lock, name="total")),
                    ("check_current", lock),
                    ("replay_lock", lock),
                    ("rebuild_lock", dict(lock, scope="local")),
                ],
            )
            out = destination / name
            cli(root, "export", "--store", db, "--out", out, "--expect", EXPECTED)
            assert reports[0] == LocalEngine.inspect_lock(out)
            assert reports[1] == LocalEngine.inspect_lock(out, redact=True)
            assert reports[2] == LocalEngine.why(out, "total")
            assert reports[4] == reports[5]
            assert reports[4]["text"].encode() == cli(root, "replay", out)
            with Engine.local(db, strict=True) as local:
                assert local.capture_context(Path(temp) / "py", keys=KEYS) == EXPECTED
                assert local.check_current(out) == reports[3]
            assert (
                json.loads(
                    cli(
                        root,
                        "create",
                        "--store",
                        db,
                        "--out",
                        Path(temp) / "cli",
                        "--select",
                        json.dumps(KEYS),
                    )
                )["id"]
                == EXPECTED
            )
            patch = (
                "patch",
                dict(document="orders", record="A", fields=dict(price=104)),
            )
            changed = rpc(command, db, [patch, ("why_dirty", dict(name="total"))])
            assert changed[1] == json.loads(
                cli(root, "why-dirty", "total", "--store", db)
            )
            new = rpc(command, db, [("recompute_dirty", {}), capture])[-1]["id"]
            after = Path(temp) / "updated"
            cli(root, "export", "--store", db, "--out", after, "--expect", new)
            delta, why, stale = rpc(
                command,
                db,
                [
                    ("diff_locks", dict(before=EXPECTED, after=new)),
                    ("why", dict(name="total", id=new, before=EXPECTED)),
                    ("check_current", lock),
                ],
            )
            assert (
                delta
                == LocalEngine.diff(out, after)
                == json.loads(cli(root, "diff", out, after))
            )
            assert why == LocalEngine.why(after, "total", before=out)
            assert why == json.loads(
                cli(root, "why", "total", "--lock", after, "--before", out)
            )
            assert why["path"][0]["field"] == "price" and why["reason"] == "source"
            assert stale == json.loads(
                cli(root, "check-current", out, "--store", db, code=1)
            )
            assert (
                not stale["current"]
                and LocalEngine.replay(out)["active_nodes"][0]["value"] == 200
            )
            other = rpc(command, Path(temp) / "empty", [("verify_lock", lock)])[0]
            assert other["isError"]
            if reference is not None:
                assert reference == (reports, delta, why, stale)
            reference = reports, delta, why, stale
    for part in ("objects.pack", "context.lock"):
        assert (destination / "rust" / part).read_bytes() == (
            destination / "python" / part
        ).read_bytes()


def consume(root, directory):
    expected = cli(root, "replay", ORDER, "--expect", EXPECTED)
    for name in ("rust", "python"):
        path = directory / name
        assert (path / "context.lock").read_bytes() == (
            ORDER / "context.lock"
        ).read_bytes()
        for op in ("verify", "redact"):
            report = json.loads(cli(root, op, path, "--expect", EXPECTED))
            assert report == LocalEngine.inspect_lock(
                path, expect=EXPECTED, redact=op == "redact"
            )
        assert cli(root, "replay", path, "--expect", EXPECTED) == expected
        assert cli(root, "rebuild", path, "--expect", EXPECTED) == expected
        assert LocalEngine.replay(path, expect=EXPECTED) == json.loads(expected)
        with (
            TemporaryDirectory() as folder,
            Engine.local(Path(folder) / "empty", strict=True) as db,
        ):
            assert db.rebuild(path, expect=EXPECTED) == json.loads(expected)
            assert db.head_generation() is None


def damage(root, directory):
    source = directory / "rust"
    manifest = (source / "context.lock").read_bytes()
    data = (source / "objects.pack").read_bytes()
    start = 4
    cases = [
        ("missing", manifest, None, "incomplete"),
        ("duplicate", b'{"id":"private-marker",' + manifest[1:], data, "invalid"),
        (
            "version",
            manifest.replace(b"elench.local.v1", b"elench.local.v9"),
            data,
            "invalid",
        ),
        ("depth", b"[" * 150 + b"]" * 150, data, "invalid"),
        ("extra", manifest, data + b"private-marker", "invalid"),
    ]
    for i, item in enumerate(json.loads(manifest)["body"]["objects"].values()):
        changed = bytearray(data)
        changed[start] ^= 1
        cases.append((f"flip-{i}", manifest, changed, "invalid"))
        cases.append(
            (
                f"drop-{i}",
                manifest,
                data[:start] + data[start + item["bytes"] :],
                "invalid",
            )
        )
        start += item["bytes"]
    assert start == len(data)
    with TemporaryDirectory() as temp:
        for name, raw, packed, status in cases:
            path = Path(temp) / name
            path.mkdir()
            (path / "context.lock").write_bytes(raw)
            if packed is not None:
                (path / "objects.pack").write_bytes(packed)
            for op in ("verify", "replay", "rebuild", "redact"):
                err = cli(root, op, path, "--expect", EXPECTED, code=2)
                assert (
                    json.loads(err)["status"] == status and b"private-marker" not in err
                )
            for api in (
                LocalEngine.inspect_lock,
                LocalEngine.verify,
                LocalEngine.replay,
            ):
                try:
                    api(path, expect=EXPECTED)
                except RuntimeError as error:
                    assert json.loads(str(error))[
                        "status"
                    ] == status and "private-marker" not in str(error)
                else:
                    raise AssertionError(name)
    print(len(cases), "damaged packages rejected by four CLI operations and the wheel")


def repeat(root, log):
    """Exchange in 30 fresh producer and consumer processes with different hash seeds."""
    zones = ["UTC", "America/New_York", "Asia/Tokyo"]
    source = str(Path(__file__).resolve().parents[2])
    with log.open("x") as stream:
        for i in range(30):
            with TemporaryDirectory() as tmp:
                folder = Path(tmp) / "order"
                env = dict(
                    os.environ,
                    TZ=zones[i % 3],
                    PYTHONHASHSEED=str(i),
                    PYTHONPATH=source,
                )
                for op in ("produce", "consume"):
                    subprocess.run(
                        [
                            sys.executable,
                            "-m",
                            "benchmarks.reproducibility.interfaces",
                            root,
                            op,
                            folder,
                        ],
                        cwd=tmp,
                        env=env,
                        timeout=120,
                        check=True,
                    )

                def digest(name):
                    return hashlib.sha256(
                        (folder / "rust" / name).read_bytes()
                    ).hexdigest()

                row = dict(
                    trial=i,
                    zone=env["TZ"],
                    pack=digest("objects.pack"),
                    manifest=digest("context.lock"),
                )
                if i == 0:
                    expected = row
                assert (
                    row["pack"] == expected["pack"]
                    and row["manifest"] == expected["manifest"]
                )
                print(json.dumps(row), file=stream, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bin", type=Path)
    parser.add_argument("mode", choices=["produce", "consume", "check", "repeat"])
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    root = args.bin.resolve()
    if args.mode == "repeat":
        return repeat(root, args.directory)
    if args.mode != "consume":
        produce(root, args.directory)
    if args.mode != "produce":
        consume(root, args.directory)
    if args.mode == "check":
        damage(root, args.directory)
    print(args.mode, EXPECTED, "ok")


if __name__ == "__main__":
    main()
