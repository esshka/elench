"""Describe the observed Python implementation. Never serialize executable code to the store."""

import dis
import hashlib
import json
import math
import sys
from types import CodeType, FunctionType


def _freeze(value):
    if isinstance(value, CodeType):
        return [
            "code",
            value.co_code.hex(),
            value.co_argcount,
            value.co_posonlyargcount,
            value.co_kwonlyargcount,
            value.co_flags,
            value.co_names,
            value.co_varnames,
            value.co_freevars,
            value.co_cellvars,
            getattr(value, "co_exceptiontable", b"").hex(),
            [_freeze(item) for item in value.co_consts],
        ]
    if value is Ellipsis:
        return ["ellipsis"]
    if value is None or type(value) in (bool, str, int):
        return value
    if type(value) is float and math.isfinite(value):
        return ["float", value.hex()]
    if type(value) is bytes:
        return ["bytes", value.hex()]
    if type(value) in (tuple, list):
        return [type(value).__name__, [_freeze(item) for item in value]]
    if type(value) is dict:
        return ["dict", [[_freeze(k), _freeze(v)] for k, v in value.items()]]
    if type(value) is frozenset:
        return ["frozenset", sorted(_digest(item) for item in value)]
    raise TypeError(
        "strict definitions require plain data for defaults, captures and configuration"
    )


def _digest(value):
    raw = json.dumps(_freeze(value), ensure_ascii=False, allow_nan=False, separators=(",", ":"))
    return hashlib.sha256(raw.encode()).hexdigest()


def _globals(code):
    for item in dis.get_instructions(code):
        if item.opname in {"LOAD_GLOBAL", "LOAD_NAME"}:
            yield item.argval
    for constant in code.co_consts:
        if isinstance(constant, CodeType):
            yield from _globals(constant)


def _inputs(function, seen):
    # Walk statically named Python helpers. Reject opaque objects instead
    # of using an address or repr as a persistent identity.
    if function in seen:
        return ("recursive", function.__module__, function.__qualname__)
    seen = seen | {function}

    def resolve(value):
        if isinstance(value, FunctionType):
            return ("helper", value.__code__, _inputs(value, seen))
        return ("data", value)

    names = sorted(set(_globals(function.__code__)))
    external = [
        (name, resolve(function.__globals__[name]))
        for name in names
        if name in function.__globals__
    ]
    captured = tuple(resolve(cell.cell_contents) for cell in function.__closure__ or ())
    return function.__defaults__, function.__kwdefaults__, captured, external


def describe(function, version, config, dependencies):
    if not isinstance(version, str) or not version.strip():
        raise ValueError("strict mode requires an explicit version for each calculation")
    inputs = _inputs(function, set())
    return (
        version,
        _digest(function.__code__),
        _digest((inputs, config)),
        _digest(dependencies),
        sys.implementation.name + "-" + ".".join(map(str, sys.version_info[:3])),
    )
