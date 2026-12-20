"""Decoders for complete document snapshots with stable record IDs."""

import csv
import io
import json
import re
from pathlib import Path


def _unique(items):
    result = {}
    for key, value in items:
        if key in result:
            raise ValueError(f"duplicate field {key!r}")
        result[key] = value
    return result


def _scalar(text):
    # Table IDs stay strings. Other cells can contain explicit JSON scalars.
    if (
        text in {"true", "false", "null"}
        or text.startswith('"')
        or re.fullmatch(r"-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[Ee][+-]?\d+)?", text)
    ):
        return json.loads(text)
    return text


def _table(text, markdown):
    if markdown:
        lines = [line.strip() for line in text.splitlines() if line.strip()]
        if any(not (line.startswith("|") and line.endswith("|")) for line in lines):
            raise ValueError("expected one pipe table")
        header, divider, *rows = [[v.strip() for v in line[1:-1].split("|")] for line in lines]
        if len(divider) != len(header) or not all(re.fullmatch(r":?-{3,}:?", v) for v in divider):
            raise ValueError("invalid Markdown header")
    else:
        header, *rows = csv.reader(io.StringIO(text), strict=True)
    _unique((name, None) for name in header)
    if "id" not in header or "" in header:
        raise ValueError("expected a table with an id column and named fields")
    for row in rows:
        yield {
            key: (v if key == "id" else _scalar(v))
            for key, v in zip(header, row, strict=True)
            if v != ""
        }


def _yaml(text):
    # A restricted sequence of flat mappings. No object constructors or aliases.
    if text.strip() == "[]":
        return
    fields = []
    for line in text.splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if line.startswith("- "):
            if fields:
                yield _unique(fields)
                fields = []
        elif not (line.startswith("  ") and fields):
            raise ValueError("expected a YAML sequence of flat records")
        key, sep, value = line[2:].partition(": ")
        if not sep or not re.fullmatch(r"[\w.-]+", key) or not value.strip():
            raise ValueError("expected a field and a scalar")
        value = value.strip()
        if not value.startswith('"') and not re.fullmatch(r"[\w.+ -]+", value):
            raise ValueError("quote complex strings with JSON double quotes")
        fields.append((key, _scalar(value)))
    if not fields:
        raise ValueError("use [] for an empty YAML document")
    yield _unique(fields)


def normalize(rows):
    """Reject ambiguous input before writing any part of a generation."""
    if not isinstance(rows, list):
        raise ValueError("a document must be a list of records")
    records = {}
    for row in rows:
        if not isinstance(row, dict) or not isinstance(row.get("id"), str) or not row["id"]:
            raise ValueError("each record needs a nonempty string id")
        if row["id"] in records:
            raise ValueError(f"duplicate record id {row['id']!r}")
        if not all(isinstance(key, str) and key for key in row):
            raise ValueError("field names must be nonempty strings")
        records[row["id"]] = {k: v for k, v in row.items() if k != "id"}
    return records


def load(path):
    path = Path(path)
    text = path.read_text(encoding="utf-8-sig")
    suffix = path.suffix.lower()
    if suffix == ".json":
        return json.loads(text, object_pairs_hook=_unique)
    if suffix in {".md", ".markdown", ".csv"}:
        return list(_table(text, suffix != ".csv"))
    if suffix in {".yaml", ".yml"}:
        return list(_yaml(text))
    raise ValueError(f"unsupported document format {suffix!r}")
