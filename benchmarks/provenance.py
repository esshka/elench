"""Offline prototype for versioned records and automatic dependency capture."""

import csv
import io
import json
import re

from local_ingest import Document, dependencies, predict

FORMATS = ("json", "csv", "markdown", "yaml")
METHODS = ("row-text", "cell-text", "row-trace", "cell-reads", "cell-trace", "prefetch", "bypass")


def unique(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f"duplicate key {key}")
        result[key] = value
    return result


def table(text, markdown):
    if markdown:
        lines = [line.strip() for line in text.splitlines() if line.strip()]
        if any(not (line.startswith("|") and line.endswith("|")) for line in lines):
            raise ValueError("expected a pipe table")
        header, divider, *rows = [[v.strip() for v in line[1:-1].split("|")] for line in lines]
        if len(divider) != len(header) or not all(re.fullmatch(r":?-{3,}:?", v) for v in divider):
            raise ValueError("invalid divider")
    else:
        header, *rows = csv.reader(io.StringIO(text), strict=True)
    unique((key, None) for key in header)
    for values in rows:
        row = dict(zip(header, values, strict=True))
        yield {k: v if k == "id" else int(v) for k, v in row.items() if v != ""}


def yaml_rows(text):
    # Only a sequence of flat records. Values are JSON strings or integers.
    fields = []
    for line in text.splitlines():
        if not line.strip():
            continue
        if line.startswith("- "):
            if fields:
                yield unique(fields)
                fields = []
        elif not (fields and line.startswith("  ")):
            raise ValueError("expected a flat sequence")
        key, value = line[2:].split(":", 1)
        fields.append((key, json.loads(value)))
    if fields:
        yield unique(fields)


def decode(fmt, text):
    if fmt == "json":
        records = json.loads(text, object_pairs_hook=unique)
    elif fmt == "yaml":
        records = yaml_rows(text)
    elif fmt in ("csv", "markdown"):
        records = table(text, fmt == "markdown")
    else:
        raise ValueError(fmt)
    result = {}
    for row in records:
        key = row.pop("id")
        if not isinstance(key, str) or not re.fullmatch(r"\w+", key) or key in result:
            raise ValueError("invalid or duplicate row ID")
        if not row or any(not re.fullmatch(r"\w+", k) or type(v) is not int for k, v in row.items()):
            raise ValueError("expected named integer fields")
        result[key] = row
    return result


def cell(doc, record, name):
    return f"{doc}/{record}/{name}"


class Reader:
    """Record reads while the application computes each output."""

    def __init__(self, data, method):
        self.data = data
        self.method = method
        self.values = {}
        self.traces = {}
        self.reads = set()

    def get(self, doc, record, name, default=None):
        row = self.data[doc][record]
        if self.method == "bypass" and doc == "fees":
            return row[name]
        if self.method != "cell-reads" or name in row:
            self.reads.add(cell(doc, record, name))
        if self.method == "prefetch":
            self.reads.update(cell(doc, record, k) for k in row)
        return row.get(name, default)

    def keys(self, doc):
        if self.method != "cell-reads":
            self.reads.add(f"{doc}/*")
        return sorted(self.data[doc])

    def prior(self, key):
        self.reads.add(key)
        return self.values[key]

    def emit(self, key, value):
        self.values[key] = value
        self.traces[key] = self.reads
        self.reads = set()


def calculate(reader):
    """Application code. No function supplies a dependency list."""
    for item in ("A", "B"):
        units = reader.get("orders", item, "units")
        cost = units * reader.get("orders", item, "price")
        reader.emit(f"{item} subtotal", cost - reader.get("orders", item, "discount", 0))
        tier = "express" if reader.get("orders", item, "rush") else "standard"
        fee = reader.get("fees", tier, "charge")
        reader.emit(f"{item} invoice", reader.prior(f"{item} subtotal") + fee)
        reader.emit(
            f"{item} review", int(reader.prior(f"{item} invoice") > reader.get("orders", item, "limit"))
        )
    reader.emit("units total", sum(reader.get("orders", i, "units") for i in reader.keys("orders")))
    reader.emit("payment total", reader.prior("A invoice") + reader.prior("B invoice"))


def chunks(data, rows, watches):
    """Return the retrieval text and the logical fields in each graph node."""
    text, members = {}, {}
    for doc, records in data.items():
        for record, fields in records.items():
            prefix = f"{doc}/{record}"
            if rows:
                text[prefix] = prefix + " " + " ".join(f"{k} {v}" for k, v in sorted(fields.items()))
                members[prefix] = {cell(doc, record, k) for k in fields}
            else:
                for name, value in fields.items():
                    key = cell(doc, record, name)
                    text[key] = f"{key} {value}"
                    members[key] = {key}
    for key in sorted(watches):
        if key.endswith("/*"):
            text[key] = key + " " + " ".join(sorted(data[key.split("/")[0]]))
            members[key] = {key}
        elif rows:
            prefix = key.rsplit("/", 1)[0]
            if prefix in members:
                members[prefix].add(key)
        elif key not in text:
            # A missing field is a versioned input if the application read its default.
            text[key] = f"{key} absent"
            members[key] = {key}
    return text, members


def revisions(before, after, method, *, long_ids=False):
    """Create two Rust operations. Use only the first snapshot to compute the notes."""
    reader = Reader(before, method)
    calculate(reader)
    rows = method.startswith("row-")
    traced = not method.endswith("-text")
    watches = {k for inputs in reader.traces.values() for k in inputs if "/" in k} if traced else set()
    old, members = chunks(before, rows, watches)
    new, _ = chunks(after, rows, watches)
    if rows:
        # Reuse the previous snapshot matcher on a canonical line per record.
        def snapshot(facts):
            return [Document("records", "snapshot", "\n".join(facts.values()))]

        initial, update = predict([snapshot(old), snapshot(new)], True)
        names = dict(zip(old, (key for key, _, _ in initial["facts"]), strict=True))
    else:
        names = {k: f"1/{k}" for k in old}
        initial = dict(
            time=1, facts=[(names[k], k, v) for k, v in old.items()], notes=[], links=[], removed=[]
        )
        update = cell_diff(old, new, names.copy(), 2)

    def display(text):
        # The previous matcher drops "A" as an article. Test longer IDs separately.
        return re.sub(r"\b([A-D])\b", r"Order\1", text) if long_ids else text

    sources = {names[key]: display(text) for key, text in old.items()}
    logical = {names[key]: fields for key, fields in members.items()}
    ids = {field: name for name, fields in logical.items() for field in fields}
    notes = {}
    for key, value in reader.values.items():
        text = display(f"{key} {value}")
        if traced:
            deps = sorted({ids[k] for k in reader.traces[key]})
        else:
            deps = dependencies(text, sources, notes, True)
        if deps:
            initial["notes"].append((key, text, deps))
            notes[key] = text
            logical[key] = {key}
            ids[key] = key
    return [initial, update], logical, reader.values


def cell_diff(old, new, names, time):
    """Emit the edits and advance the index of current cell versions."""
    update = dict(time=time, facts=[], notes=[], links=[], removed=[])
    for key, value in new.items():
        if value != old.get(key):
            version = f"{time}/{key}"
            update["facts"].append((version, key, value))
            if key in old:
                update["links"].append((version, names[key], "Supersedes"))
            names[key] = version
    for key in old:
        if key not in new:
            update["removed"].append(names.pop(key))
    return update


def stream(snapshots):
    """Emit alternating edit and refresh steps for the complete trace."""
    names, old = {}, {}
    for i, data in enumerate(snapshots):
        reader = Reader(data, "cell-trace")
        calculate(reader)
        watches = {k for inputs in reader.traces.values() for k in inputs if "/" in k}
        new, _ = chunks(data, False, watches)
        update = cell_diff(old, new, names, 2 * i + 1)
        refresh = {
            key: (f"{key} {reader.values[key]}", sorted(names.get(src, src) for src in deps))
            for key, deps in reader.traces.items()
        }
        if i == 0:
            update["notes"] = [(key, text, deps) for key, (text, deps) in refresh.items()]
        yield update
        if i:
            yield dict(time=2 * i + 2, facts=[], notes=[], links=[], removed=[], refresh=refresh)
        old = new
