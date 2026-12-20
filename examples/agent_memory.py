"""Use a real MCP server over stdio. Restart it before the second update."""

import json
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory


def session(store, calls):
    requests = [
        {
            "id": 0,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-03-26",
                "capabilities": {},
                "clientInfo": {"name": "memory-example", "version": "1"},
            },
        },
        {"method": "notifications/initialized"},
    ]
    for index, (name, args) in enumerate(calls, 1):
        requests.append(
            {
                "id": index,
                "method": "tools/call",
                "params": {"name": "elench_" + name, "arguments": args},
            }
        )
    lines = [json.dumps({"jsonrpc": "2.0", **r}) for r in requests]
    server = subprocess.run(
        ["elench-mcp", "--local", "--store", str(store)],
        input="\n".join(lines) + "\n",
        text=True,
        stdout=subprocess.PIPE,
        check=True,
        timeout=30,
    )
    replies = [json.loads(line) for line in server.stdout.splitlines()]
    assert [reply["id"] for reply in replies] == list(range(len(calls) + 1))
    for reply in replies:
        if "error" in reply or reply["result"].get("isError"):
            raise RuntimeError(reply)
    return [reply["result"]["structuredContent"] for reply in replies[1:]]


with TemporaryDirectory() as folder:
    path = Path(folder) / "agent.redb"
    field = {"op": "field", "document": "office", "record": "hq", "field": "city"}
    plan = {"op": "concat", "left": {"op": "literal", "value": "Train to "}, "right": field}
    _, first = session(
        path,
        [
            ("ingest_document", {"document": "office", "records": [{"id": "hq", "city": "Paris"}]}),
            ("define", {"name": "route", "formula": plan}),
        ],
    )
    assert first["value"] == "Train to Paris"
    update, current = session(
        path,
        [
            (
                "patch",
                {
                    "document": "office",
                    "record": "hq",
                    "fields": {"city": "Berlin"},
                    "recompute": True,
                },
            ),
            ("get", {"name": "route"}),
        ],
    )
    assert [key["name"] for key in update["processed"]] == ["route"]
    assert current["value"] == "Train to Berlin"
    print("Train to Paris -> Train to Berlin")
