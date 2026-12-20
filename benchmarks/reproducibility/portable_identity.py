"""Read the synthetic order fixture independently of Elench."""

import json
from pathlib import Path

from .vectors import HEADER, decode, encode

ORDER = Path(__file__).resolve().parents[2] / "crates/cli/tests/order-v1"
EXPECTED = "aa6072397604a1f662baaf2a5376a652a7b23806b7de9e0edcfd41b3b3707ce6"


def check():
    from blake3 import blake3

    def digest(data, domain):
        return blake3(data, derive_key_context=domain).digest()

    def identity(data, kind):
        return digest(data, f"elench derivation {kind} v1")

    manifest = json.loads((ORDER / "context.lock").read_bytes())
    body = manifest["body"]
    assert identity(HEADER + encode(body), "lock").hex() == manifest["id"] == EXPECTED
    blobs = {}
    for key, info in body["objects"].items():
        raw = (ORDER / "objects" / key).read_bytes()
        assert len(raw) == info["bytes"]
        assert digest(raw, "elench portable blob v1").hex() == key
        blobs[key] = raw
    (total,) = body["selected"]
    entry = body["evidence"][total]
    execution = entry["execution"]
    build = decode(blobs[execution["build"]])
    record = decode(blobs[execution["record"]])
    spec = decode(blobs[execution["spec"]])
    assert build[0] == identity(blobs[execution["spec"]], "spec")
    assert record[0] == identity(blobs[execution["build"]], "build")
    assert record[1] == identity(HEADER + encode(200), "value")
    (read,) = record[2]
    assert build[3] == [read[0]]
    source = read[1][1].hex()
    assert source in entry["inputs"]
    field = json.loads(blobs[body["evidence"][source]["node"]])
    price = json.loads(field["text"])["data"]["Value"]
    assert price == 100
    assert read[0][2] == identity(HEADER + encode(price), "value")
    (actual,) = json.loads(blobs[body["render"]])["active_nodes"]
    assert actual["id"] == total
    assert spec[6]["op"] == "multiply"
    assert actual["value"] == price * spec[6]["right"]["value"] == 200
    return EXPECTED


if __name__ == "__main__":
    print(check())
