"""Transfer checked synthetic MCP outputs when the macOS runner is unavailable."""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path

from .portable_identity import ORDER


def checked(data):
    manifest = (ORDER / "context.lock").read_bytes()
    objects = json.loads(manifest)["body"]["objects"]
    pack = b"ELP1" + b"".join(
        (ORDER / "objects" / key).read_bytes() for key in sorted(objects)
    )
    if set(data) != {"rust", "python"}:
        raise ValueError("expected two MCP outputs")
    for files in data.values():
        if files != {"context.lock": manifest, "objects.pack": pack}:
            raise ValueError("only the synthetic golden order can be transferred")
    return data


def encode(folder):
    data = checked(
        {
            producer: {
                name: (folder / producer / name).read_bytes()
                for name in ("context.lock", "objects.pack")
            }
            for producer in ("rust", "python")
        }
    )
    return json.dumps(
        data, default=lambda value: base64.b64encode(value).decode("ascii")
    )


def restore(folder, encoded):
    data = checked(
        {
            producer: {
                name: base64.b64decode(value, validate=True)
                for name, value in files.items()
            }
            for producer, files in json.loads(encoded).items()
        }
    )
    for producer, files in data.items():
        directory = folder / producer
        directory.mkdir(parents=True)
        for name, raw in files.items():
            (directory / name).write_bytes(raw)
            print(producer, name, hashlib.sha256(raw).hexdigest())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=["send", "receive"])
    parser.add_argument("folder", type=Path)
    args = parser.parse_args()
    if args.mode == "send":
        print(json.dumps({"macos_order": encode(args.folder)}))
    else:
        restore(args.folder, os.environ["MACOS_ORDER"])
