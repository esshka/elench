"""Independent reader and fixture generator for the v1 canonical byte tests."""

from io import BytesIO
import math
from pathlib import Path
from struct import pack, unpack

GOLDEN = Path(__file__).resolve().parents[2] / "crates/core/src/derivation/v1.tsv"
HEADER = b"EL\x01"


class Unsigned(int):
    """Keep the integer type during a round trip."""


class Items(list):
    """An unordered set of typed values, including unhashable items."""


def encode(value):
    if value is None:
        return b"\0"
    if isinstance(value, bool):
        return b"\x02" if value else b"\x01"
    if isinstance(value, Unsigned):
        return b"\x04" + pack("<Q", value)
    if isinstance(value, int):
        return b"\x03" + pack("<q", value)
    if isinstance(value, float):
        if not math.isfinite(value):
            raise ValueError("nonfinite number")
        return b"\x05" + pack("<d", value)
    if isinstance(value, (bytes, str)):
        raw = value if isinstance(value, bytes) else value.encode()
        tag = 6 if isinstance(value, bytes) else 7
        return pack("<BI", tag, len(raw)) + raw
    if isinstance(value, dict):
        pairs = [encode(key)[1:] + encode(value[key]) for key in sorted(value)]
        return pack("<BI", 9, len(pairs)) + b"".join(pairs)
    if isinstance(value, list):
        items = list(map(encode, value))
        if isinstance(value, Items):
            items = sorted(set(items))
            return pack("<BI", 10, len(items)) + b"".join(items)
        return pack("<BI", 8, len(items)) + b"".join(items)
    raise TypeError(value)


def decode(data):
    stream = BytesIO(data)

    def take(n):
        raw = stream.read(n)
        if len(raw) != n:
            raise ValueError("truncated")
        return raw

    def size():
        return unpack("<I", take(4))[0]

    def read(depth):
        if depth > 64:
            raise ValueError("too deep")
        tag = take(1)[0]
        if tag < 3:
            return (None, False, True)[tag]
        if tag in (3, 4, 5):
            number = unpack({3: "<q", 4: "<Q", 5: "<d"}[tag], take(8))[0]
            if tag == 5 and not math.isfinite(number):
                raise ValueError("nonfinite number")
            return Unsigned(number) if tag == 4 else number
        if tag in (6, 7):
            raw = take(size())
            return raw if tag == 6 else raw.decode()
        if tag in (8, 10):
            items = [read(depth + 1) for _ in range(size())]
            return items if tag == 8 else Items(items)
        if tag == 9:
            fields = {}
            for _ in range(size()):
                key = take(size()).decode()
                if key in fields:
                    raise ValueError("duplicate key")
                fields[key] = read(depth + 1)
            return fields
        raise ValueError("unknown tag")

    if take(3) != HEADER:
        raise ValueError("unknown version")
    result = read(0)
    if stream.read(1) or HEADER + encode(result) != data:
        raise ValueError("noncanonical")
    return result


def examples():
    yield from (
        ("null", None),
        ("false", False),
        ("true", True),
        ("bytes", b"\x00\xff"),
        ("empty_bytes", b""),
        ("empty_map", {}),
        ("empty_array", []),
        ("empty_set", Items()),
        ("present_null", {"x": None}),
        ("absent", {"y": None}),
        ("repeat", ["x", "x"]),
        ("forward", [1, 2]),
        ("reverse", [2, 1]),
        ("map", {s: len(s) for s in {"x", "aa", "é", "💡", "a", "A"}}),
        ("nested", {"a": {"b": [None, False, {"x": 1}]}}),
        ("set", Items(["z", "a", "a", "bb"])),
        ("reads", Items([["price", 0], ["price", 1], ["price", 1]])),
        ("time", {"logical": 1700000000, "utc_offset": -3600}),
        ("split_left", ["ab", "c"]),
        ("split_right", ["a", "bc"]),
    )
    for i, n in enumerate([-(2**63), -1, 0, 1, 2**53 + 1, 2**63 - 1]):
        yield f"i64_{i}", n
    for i, n in enumerate([0, 1, 2**32, 2**63, 2**64 - 1]):
        yield f"u64_{i}", Unsigned(n)
    for i, n in enumerate([0.0, -0.0, 1.0, -1.0, 0.1, 5e-324, 1.7976931348623157e308]):
        yield f"f64_{i}", n
    for i, s in enumerate(
        [
            "",
            " ",
            "x",
            "\x00",
            "é",
            "e\u0301",
            "🧪",
            "Заказ",
            "零",
            "\r",
            "\n",
            "\r\n",
            "\t",
            '"',
            "\\",
            "a\x00b",
            "a" * 256,
        ]
    ):
        yield f"text_{i}", s


def malformed():
    yield "version", b"EL\x02\0"
    yield "header", b"EL"
    for name, payload in {
        "tag": b"\xff",
        "trailing": b"\x00\x00",
        "utf8": b"\x07\x01\0\0\0\xff",
        "short": b"\x03\x00",
        "huge": b"\x08\xff\xff\xff\xff",
        "bytes_len": b"\x06\xff\xff\xff\xff",
        "depth": b"\x08\x01\0\0\0" * 65 + b"\0",
        "duplicate": b"\x09\x02\0\0\0" + b"\x01\0\0\0x\0" * 2,
        "map_order": b"\x09\x02\0\0\0\x01\0\0\0z\0\x01\0\0\0a\0",
        "set_order": b"\x0a\x02\0\0\0\x02\x01",
        "set_duplicate": b"\x0a\x02\0\0\0\x01\x01",
        "nan": b"\x05" + pack("<d", math.nan),
        "inf": b"\x05" + pack("<d", math.inf),
        "negative_inf": b"\x05" + pack("<d", -math.inf),
    }.items():
        yield name, HEADER + payload


def generate():
    from blake3 import blake3

    rows = []

    def add(name, domain, value):
        raw = HEADER + encode(value)
        context = "elench derivation " + domain + " v1"
        digest = blake3(raw, derive_key_context=context).digest()
        rows.append((name, domain, raw.hex(), digest.hex()))
        return digest

    for name, value in examples():
        add(name, "value", value)
    artifact = add("artifact", "value", b"mul@2")
    price = add("price", "value", 100)
    value = add("total", "value", 200)
    spec = add(
        "spec",
        "spec",
        ["total", "formula", "1", "v1", "int", artifact, None, None, "local", "direct", "1"],
    )
    root = add("root", "revision", [None, {}, {}, {}])
    read = ["price", "field", price, None]
    build = add("build", "build", [spec, "total", [], Items([read])])
    evidence = [read, ["revision", root], "tracked"]
    record = add("record", "record", [build, value, Items([evidence]), "executed", []])
    revision = add(
        "revision", "revision", [root, {"price": price}, {"total": spec}, {"total": record}]
    )
    add("lock", "lock", {"revision": revision, "render": b"200"})
    rows.extend((name, "invalid", raw.hex(), "-") for name, raw in malformed())
    return "".join("\t".join(row) + "\n" for row in rows)


def check():
    frozen = GOLDEN.read_text()
    if generate() != frozen:
        raise ValueError("The independent encoder or digest differs from the frozen vectors")
    valid = invalid = 0
    for row in frozen.splitlines():
        name, domain, raw, _ = row.split("\t")
        try:
            decode(bytes.fromhex(raw))
        except ValueError:
            if domain != "invalid":
                raise
            invalid += 1
        else:
            if domain == "invalid":
                raise ValueError(f"Accepted malformed vector {name}")
            valid += 1
    return valid, invalid


if __name__ == "__main__":
    print(check())
