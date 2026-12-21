"""Run a frozen 0.2.0 session and compare its outputs with a clean build."""

import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from .reference import check_reference

ROOT = Path(__file__).parent
FIXTURES = json.loads((ROOT / "cases.json").read_text())


def invoke(command, data):
    result = subprocess.run(command, input=data, text=True, capture_output=True, timeout=30)
    if result.returncode:
        raise RuntimeError(result.stderr)
    return result.stdout.splitlines()


def sessions(case):
    group = {"source": case["source"], "steps": []}
    for step in case["steps"]:
        if step.get("restart"):
            yield group
            group = {"steps": []}
        group["steps"].append(step)
    yield group


def python_session(binary, store, group, version):
    request = dict(group, version=version.replace("-rc.", "rc"), rename="source" not in group)
    command = [binary, "-I", ROOT / "worker.py", store]
    (line,) = invoke(command, json.dumps(request))
    return json.loads(line)


def mcp_session(binary, store, group, version):
    requests = [dict(id=0, jsonrpc="2.0", method="initialize", params={})]

    def call(tool, **arguments):
        params = dict(name="elench_" + tool, arguments=arguments)
        requests.append(dict(id=len(requests), jsonrpc="2.0", method="tools/call", params=params))

    if "source" in group:
        call("ingest_document", document="orders", records=[{"id": "A", **group["source"]}])
    positions = []
    for step in group["steps"]:
        if "rollback" in step:
            call("rollback", target_gen=step["rollback"])
            call("get", name="total")
        else:
            price = dict(op="field", document="orders", record="A", field="price")
            multiplier = dict(op="literal", value=step["factor"])
            call("define", name="total", formula=dict(op="multiply", left=price, right=multiplier))
        positions.append(len(requests) - 1)
        call("build_context_lock")
    data = "".join(json.dumps(item) + "\n" for item in requests)
    flags = [] if group["mode"] == "baseline" else ["--strict"]
    lines = invoke([binary, "--local", *flags, "--store", store], data)
    replies = [json.loads(line) for line in lines]
    if [item["id"] for item in replies] != list(range(len(requests))):
        raise ValueError("Missing or reordered MCP response")
    if replies[0]["result"]["serverInfo"]["version"] != version:
        raise ValueError("Unexpected MCP version")
    for reply in replies[1:]:
        if "error" in reply or reply["result"].get("isError"):
            raise ValueError(reply)
    values = [reply["result"].get("structuredContent") for reply in replies]
    return [dict(value=values[i]["value"], context=values[i + 1]) for i in positions]


def output(row, name):
    (node,) = [n for n in row["context"]["active_nodes"] if n["key"].get("name") == name]
    if node["value"] != row["value"]:
        raise ValueError("The point read and the selected value differ")
    for key in node["manifest"]:
        if (key["kind"], key["document"], key["record"]) != ("field", "orders", "A"):
            raise ValueError(f"Unexpected read: {key}")
    return node


def compare(name, rows, reference, frozen):
    nodes = [output(row, "pick" if name == "B2" else "total") for row in rows]
    reads = [sorted(key["field"] for key in node["manifest"]) for node in nodes]
    observed = dict(values=[row["value"] for row in rows])
    if name == "B3":
        observed.update(generations=[row["context"]["generation"] for row in rows])
    else:
        observed.update(calls=[row["calls"] for row in rows], dirty=[row["dirty"] for row in rows])
        if name == "B1":
            observed.update(
                renamed=rows[-1]["renamed"], same_context=rows[0]["context"] == rows[1]["context"]
            )
        else:
            observed.update(same_id_after_switch=nodes[0]["id"] == nodes[1]["id"])
    matches = observed == frozen and reads == [item["reads"] for item in reference]
    mismatches = [
        i
        for i, (row, expected) in enumerate(zip(rows, reference))
        if row["value"] != expected["value"]
    ]
    return dict(
        case=name,
        observed=observed,
        reads=reads,
        reference=reference,
        value_mismatches=mismatches,
        matches_baseline=matches,
    )


def run_case(name, python, mcp, b1_change="code", mode="baseline", version=None):
    version = version or FIXTURES["version"]
    case = FIXTURES["cases"][name]
    reference = check_reference(case)
    rows = []
    with TemporaryDirectory() as directory:
        store = Path(directory) / "data.redb"
        for group in sessions(case):
            group["mode"] = mode
            if name == "B1":
                group["change"] = b1_change
            if name == "B3":
                rows.extend(mcp_session(mcp, store, group, version))
            else:
                rows.extend(python_session(python, store, group, version))
    result = compare(name, rows, reference, case["baseline"])
    if name == "B1":
        result["change"] = b1_change
    result["matches_expected"] = result["matches_baseline"]
    if mode == "strict" and name != "B3":
        records = [row["record"] for row in rows]
        result["records"] = records
        valid = all(records) and records[0] != records[1] and not result["value_mismatches"]
        if name == "B1":
            expected = dict(
                values=[200, 300],
                calls=[1, 1],
                dirty=[[], ["total"]],
                renamed=300,
                same_context=False,
            )
            result["blocked_before_sync"] = rows[1]["blocked"]
            valid = (
                valid
                and rows[1]["blocked"]
                and compare(name, rows, reference, expected)["matches_baseline"]
            )
        else:
            valid = valid and result["matches_baseline"] and records[1] == records[2] != records[3]
        result["matches_expected"] = bool(valid)
    result["mode"] = mode
    return result
