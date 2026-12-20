"""Test the independent reader without external packages."""

import math
import struct

import pytest

from .vectors import GOLDEN, HEADER, Unsigned, decode, encode, examples, malformed


def test_frozen_values_and_every_truncation():
    rows = [row.split("\t") for row in GOLDEN.read_text().splitlines()]
    valid = {name: bytes.fromhex(raw) for name, domain, raw, _ in rows if domain != "invalid"}
    invalid = {name: bytes.fromhex(raw) for name, domain, raw, _ in rows if domain == "invalid"}
    assert (len(valid), len(invalid)) == (64, 16)
    for name, value in examples():
        assert HEADER + encode(value) == valid[name]
    assert dict(malformed()) == invalid
    for raw in valid.values():
        assert HEADER + encode(decode(raw)) == raw
        for length in range(len(raw)):
            with pytest.raises(ValueError):
                decode(raw[:length])
    for raw in invalid.values():
        with pytest.raises(ValueError):
            decode(raw)


@pytest.mark.parametrize("value", [2**63, -(2**63) - 1, Unsigned(-1), Unsigned(2**64)])
def test_integer_range(value):
    with pytest.raises(struct.error):
        encode(value)


@pytest.mark.parametrize("value", [math.nan, math.inf, -math.inf])
def test_float_range(value):
    with pytest.raises(ValueError):
        encode(value)
