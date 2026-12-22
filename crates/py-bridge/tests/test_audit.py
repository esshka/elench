"""The methods and the MCP tools that examine the memory. They use mock oracles and make
no network call."""

import json

import pytest

from test_mcp import BERLIN, PARIS, PLAN, Session

CITE = "Cite the source."


@pytest.fixture
def session(tmp_path):
    return Session(tmp_path)


def test_the_engine_gives_the_dirty_plans_and_the_nodes(session):
    paris, plan, berlin = (node["id"] for node in session.stale_plan())
    engine = session.engine
    rule = engine.add_rule(CITE, 4, 4)["id"]

    assert engine.dirty_derived() == [
        {
            "id": plan,
            "text": PLAN,
            "timestamp": 2,
            "manifest_ids": [paris],
            "superseded_dependencies": [paris],
            "dirty_dependencies": [],
        }
    ]

    old_fact = engine.get_node(paris)
    edges = old_fact.pop("edges")
    assert old_fact == {
        "id": paris,
        "kind": "fact",
        "text": PARIS,
        "source": "user",
        "timestamp": 1,
        "trust": 1.0,
        "superseded": True,
        "replaces": [],
    }
    assert {"from": plan, "to": paris, "kind": "depends_on"} in edges
    assert {"from": berlin, "to": paris, "kind": "supersedes"} in edges and len(edges) == 2
    assert engine.get_node(berlin)["replaces"] == [{"id": paris, "kind": "fact", "text": PARIS, "timestamp": 1}]
    assert engine.get_node(berlin, history_depth=0)["replaces"] == []
    stale = engine.get_node(plan)
    assert (stale["kind"], stale["dirty"], stale["manifest_ids"]) == ("derived", True, [paris])
    # A rule has the values that `rules()` gives.
    node = engine.get_node(rule)
    assert {key: node[key] for key in engine.rules()[0]} == engine.rules()[0]
    assert (node["kind"], node["retired"]) == ("rule", False)

    # The newest node first. The rule has no time, so it is last.
    ids = lambda nodes: [node["id"] for node in nodes]  # noqa: E731
    assert ids(engine.list_nodes()) == [berlin, plan, rule]
    assert ids(engine.list_nodes("fact", True)) == [berlin, paris]
    assert ids(engine.list_nodes(kind="rule", limit=5)) == [rule]
    assert ids(engine.list_nodes(limit=1)) == [berlin] and engine.list_nodes(limit=0) == []
    assert engine.list_nodes(limit=1)[0] == {"id": berlin, "kind": "fact", "text": BERLIN, "timestamp": 3, "superseded": False}

    with pytest.raises(ValueError, match="`xyz` is not a node id"):
        engine.get_node("xyz")
    with pytest.raises(RuntimeError, match="is not in the graph"):
        engine.get_node("0" * 64)
    with pytest.raises(ValueError, match="`plan` is not a node kind: use `fact`, `derived` or `rule`"):
        engine.list_nodes("plan")
    with pytest.raises(OverflowError):
        engine.list_nodes(limit=-1)
    # No call wrote a generation: the rule was the last change.
    assert engine.head_generation() == 4


def test_the_audit_tools_give_the_values_of_the_engine(session):
    paris, plan, berlin = (node["id"] for node in session.stale_plan())
    engine = session.engine

    dirty = session.tool("elench_list_dirty")
    assert dirty == {"dirty": engine.dirty_derived()} and len(dirty["dirty"]) == 1
    (content,) = session.result("resources/read", {"uri": "elench://graph/dirty"})["contents"]
    assert json.loads(content["text"]) == dirty
    assert session.tool("elench_get_node", {"node_id": berlin}) == engine.get_node(berlin)
    deep = {"node_id": berlin, "history_depth": 2**62}
    assert session.tool("elench_get_node", deep) == engine.get_node(berlin)
    assert session.tool("elench_get_node", {"node_id": berlin, "history_depth": 0})["replaces"] == []
    assert session.tool("elench_list_nodes") == {"nodes": engine.list_nodes()}
    arguments = {"kind": "fact", "include_superseded": True, "limit": 1}
    assert session.tool("elench_list_nodes", arguments) == {"nodes": engine.list_nodes("fact", True, 1)}
    assert session.tool("elench_list_nodes", {"kind": None, "limit": None}) == {"nodes": engine.list_nodes()}

    unknown = "0" * 64
    assert session.tool_error("elench_get_node", {"node_id": unknown}) == f"node {unknown} is not in the graph"
    assert session.tool_error("elench_get_node", {"node_id": "xyz"}) == "`xyz` is not a node id"
    assert session.tool_error("elench_get_node") == "`node_id` is necessary"
    assert session.tool_error("elench_list_nodes", {"kind": "plan"}) == "`plan` is not a node kind: use `fact`, `derived` or `rule`"
    assert session.tool_error("elench_list_nodes", {"limit": -1}) == "`limit` must be 0 or more"
    assert session.tool("elench_graph_stats")["head_generation"] == 3

    # A fact accepts the time of its generation.
    late = {"text": "The team has ten persons.", "source": "user", "gen_time": 9}
    assert session.tool("elench_ingest_fact", late)["generation"] == 4
