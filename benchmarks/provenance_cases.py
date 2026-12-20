"""Matched document edits and independent reference calculations for the offline test."""

import copy
import csv
import io
import json
import random


def encode(fmt, records, reverse=False):
    rows = [{"id": key, **values} for key, values in records.items()]
    header = list(dict.fromkeys(k for row in rows for k in row))
    if reverse:
        rows = [dict(reversed(list(r.items()))) for r in reversed(rows)]
        header.reverse()
    if fmt == "json":
        return json.dumps(rows, indent=2 if reverse else None)
    if fmt == "yaml":
        return "\n".join(
            ("- " if not i else "  ") + f"{k}: {json.dumps(v)}"
            for row in rows
            for i, (k, v) in enumerate(row.items())
        )
    if fmt == "markdown":

        def line(values):
            return "| " + " | ".join(values) + " |"

        return "\n".join(
            [line(header), line(["---"] * len(header))]
            + [line([str(row.get(k, "")) for k in header]) for row in rows]
        )
    if fmt != "csv":
        raise ValueError(fmt)
    buf = io.StringIO()
    writer = csv.DictWriter(buf, fieldnames=header)
    writer.writeheader()
    writer.writerows(rows)
    return buf.getvalue()


def scenario(seed):
    rng = random.Random(seed)
    orders = {}
    for i, key in enumerate("ABC"):
        price = rng.randrange(20, 100)
        units = rng.randrange(2, 10)
        orders[key] = dict(
            units=units,
            price=price,
            rush=(seed + i // 2) % 2,
            limit=price * units + 18,
            color=rng.randrange(10),
        )
    orders["B"]["discount"] = 4
    fees = {"standard": dict(charge=5, code=14), "express": dict(charge=15, code=29)}
    return dict(orders=orders, fees=fees)


def changes(base):
    def edit(name, doc, record, **diff):
        new = copy.deepcopy(base)
        row = new[doc][record]
        for key, value in diff.items():
            if value is None:
                del row[key]
            else:
                row[key] = value
        return name, new

    a = base["orders"]["A"]
    active = "express" if a["rush"] else "standard"
    unused = "standard" if a["rush"] else "express"
    yield "reformat", base
    yield edit("unused-field", "orders", "A", color=50)
    yield edit("unused-row", "orders", "C", price=120)
    yield edit("shared-input", "fees", active, charge=26)
    yield edit("inactive-branch", "fees", unused, charge=26)
    yield edit("branch-switch", "orders", "A", rush=1 - a["rush"])
    yield edit("missing-field", "orders", "A", discount=7)
    yield edit("delete-field", "orders", "B", discount=None)
    yield edit("price", "orders", "A", price=a["price"] + 15)
    yield edit("quantity", "orders", "B", units=11)
    yield edit("threshold", "orders", "B", limit=0)
    yield edit("same-result", "orders", "A", limit=a["limit"] + 1)
    yield edit("cancel", "orders", "A", price=a["price"] + 1, discount=a["units"])
    yield edit("aggregate", "orders", "C", units=15)
    new = copy.deepcopy(base)
    del new["orders"]["C"]
    yield "delete-row", new
    new = copy.deepcopy(base)
    new["orders"]["D"] = dict(units=1, price=100, rush=1, limit=150, color=1)
    yield "insert-row", new


def outputs(data):
    """Evaluate all outputs from the raw records without the tracked reader."""
    result = {"units total": sum(r["units"] for r in data["orders"].values())}
    total = 0
    for item in ("A", "B"):
        row = data["orders"][item]
        value = row["price"] * row["units"] - row.get("discount", 0)
        result[item + " subtotal"] = value
        value += data["fees"][("standard", "express")[row["rush"]]]["charge"]
        result[item + " invoice"] = value
        result[item + " review"] = int(row["limit"] < value)
        total += value
    result["payment total"] = total
    return result


def reference(data):
    """Direct input specification for the scorer. No trace or parsing code."""
    inputs = {
        "units total": {"orders/*"} | {f"orders/{k}/units" for k in data["orders"]},
        "payment total": {"A invoice", "B invoice"},
    }
    for item in ("A", "B"):
        prefix = f"orders/{item}/"
        tier = ("standard", "express")[data["orders"][item]["rush"]]
        inputs[item + " subtotal"] = {prefix + k for k in ("units", "price", "discount")}
        inputs[item + " invoice"] = {item + " subtotal", prefix + "rush", f"fees/{tier}/charge"}
        inputs[item + " review"] = {item + " invoice", prefix + "limit"}
    return {(key, source) for key, sources in inputs.items() for source in sources}


def affected(before, after):
    def flatten(data):
        fields = {
            f"{d}/{k}/{f}": v for d, rows in data.items() for k, row in rows.items() for f, v in row.items()
        }
        return fields | {d + "/*": sorted(rows) for d, rows in data.items()}

    a, b = flatten(before), flatten(after)
    changed = {k for k in a.keys() | b.keys() if a.get(k) != b.get(k)}
    links = reference(before)
    dirty = set()
    while True:
        step = {k for k, dep in links if dep in changed | dirty}
        if step <= dirty:
            return dirty
        dirty |= step


def sequence(seed):
    """A switch with equal cost must change which later edits reach an invoice."""
    data = scenario(seed)
    yield copy.deepcopy(data)
    a = data["orders"]["A"]
    tier = "express" if a["rush"] else "standard"
    other = "standard" if a["rush"] else "express"
    data["fees"][other]["charge"] = data["fees"][tier]["charge"]
    yield copy.deepcopy(data)
    a["rush"] = 1 - a["rush"]
    yield copy.deepcopy(data)
    data["fees"][tier]["charge"] += 40
    yield copy.deepcopy(data)
    data["fees"][other]["charge"] += 30
    yield copy.deepcopy(data)
    a["discount"] = 20
    yield copy.deepcopy(data)
    del a["discount"]
    yield copy.deepcopy(data)
    data["orders"]["D"] = dict(data["orders"]["B"])
    yield copy.deepcopy(data)
    del data["orders"]["D"]
    yield copy.deepcopy(data)
    a["price"] += 1
    a["discount"] = a["units"]
    yield copy.deepcopy(data)
