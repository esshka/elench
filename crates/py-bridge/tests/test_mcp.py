"""Tests of the Python MCP server (tools/elench_mcp.py). They use mock oracles and make
no network call."""

import importlib.util
import io
import json
import pathlib
import re
import subprocess
import sys
import tarfile

import pytest

import elench

ROOT = pathlib.Path(__file__).resolve().parents[3]
SERVER = ROOT / "crates" / "py-bridge" / "tools" / "elench_mcp.py"
spec = importlib.util.spec_from_file_location("elench_mcp", SERVER)
mcp = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mcp)

PARIS = "The office is in Paris."
BERLIN = "The office moved to Berlin."
PLAN = "Book a train to Paris for the team."
PLAN_NEW = "Book a train to Berlin for the team."
QUESTION = "Where is the office?"
TABLES = {"edges": [[BERLIN, PARIS, "supersedes"]], "rewrites": [[PLAN, PLAN_NEW]]}
CLOCK = 1000
TOOLS = [
    "elench_begin_task",
    "elench_ingest_fact",
    "elench_ingest_batch",
    "elench_add_derived",
    "elench_recompute_dirty",
    "elench_build_context_lock",
    "elench_search",
    "elench_add_rule",
    "elench_rules",
    "elench_prune_rules",
    "elench_rollback",
    "elench_graph_stats",
    "elench_cache_stats",
    "elench_list_dirty",
    "elench_get_node",
    "elench_list_nodes",
]


class Session:
    def __init__(self, tmp_path, tables=TABLES):
        self.engine = elench.Engine.with_mocks(str(tmp_path / "elench.redb"), tables)
        self.server = mcp.Server(self.engine, clock=lambda: CLOCK)
        self.next_id = 0

    def send(self, message):
        return json.loads(self.server.handle_line(json.dumps(message)))

    def request(self, method, params=None):
        """The full answer to a request."""
        self.next_id += 1
        answer = self.send({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        assert (answer["jsonrpc"], answer["id"]) == ("2.0", self.next_id)
        return answer

    def result(self, method, params=None):
        answer = self.request(method, params)
        assert "error" not in answer, answer
        return answer["result"]

    def tool(self, name, arguments=None):
        """The structured result of a tool call with no error."""
        result = self.result("tools/call", {"name": name, "arguments": arguments})
        assert result["isError"] is False, result
        (content,) = result["content"]
        assert content["type"] == "text"
        assert json.loads(content["text"]) == result["structuredContent"]
        assert isinstance(result["structuredContent"], dict)
        return result["structuredContent"]

    def tool_error(self, name, arguments=None):
        """The text of a tool call that gives an error."""
        result = self.result("tools/call", {"name": name, "arguments": arguments})
        assert result["isError"] is True and "structuredContent" not in result, result
        return result["content"][0]["text"]

    def stale_plan(self):
        """Paris, a plan made from Paris, then Berlin."""
        paris = self.tool("elench_ingest_fact", {"text": PARIS, "source": "user", "event_time": 1})
        plan = self.tool(
            "elench_add_derived", {"text": PLAN, "manifest_ids": [paris["id"]], "event_time": 2, "gen_time": 2}
        )
        berlin = self.tool("elench_ingest_fact", {"text": BERLIN, "source": "user", "event_time": 3})
        return paris, plan, berlin

    def lock(self, query):
        return self.tool("elench_build_context_lock", {"compact_state": "state", "query": query})


@pytest.fixture
def session(tmp_path):
    return Session(tmp_path)


def texts(lock):
    return sorted(node["text"] for node in lock["active_nodes"])


def test_the_definition_is_a_copy_of_the_rust_file():
    rust = json.loads((ROOT / "crates" / "mcp" / "src" / "tools.json").read_text())
    assert mcp.DEFINITION == rust
    assert [tool["name"] for tool in mcp.DEFINITION["tools"]] == TOOLS
    assert sorted(mcp.RESOURCES) == sorted(resource["uri"] for resource in rust["resources"])
    assert set(mcp.RESOURCES.values()) <= set(TOOLS)


def test_the_handshake_lists_the_tools_and_the_resources(session):
    # A client with a newer protocol gets the version of this server, not an error.
    hello = session.result("initialize", {"protocolVersion": "2025-11-25", "capabilities": {}})
    assert hello["protocolVersion"] == "2025-03-26"
    assert hello["capabilities"] == {"tools": {}, "resources": {}}
    version = re.search(r'^version = "(.+)"', (ROOT / "Cargo.toml").read_text(), re.M).group(1)
    assert hello["serverInfo"] == {"name": "elench", "version": version}
    assert "elench_build_context_lock" in hello["instructions"]

    assert session.server.handle_line('{"jsonrpc":"2.0","method":"notifications/initialized"}') is None
    assert session.result("ping") == {}

    tools = session.result("tools/list")["tools"]
    assert [tool["name"] for tool in tools] == TOOLS
    assert all(tool["inputSchema"]["additionalProperties"] is False for tool in tools)
    resources = session.result("resources/list")["resources"]
    assert [resource["uri"] for resource in resources] == ["elench://graph/stats", "elench://rules", "elench://graph/dirty"]


def test_an_update_makes_the_plan_dirty_and_a_rebuild_replaces_it(session):
    paris, plan, berlin = session.stale_plan()

    assert (paris["generation"], plan["generation"], berlin["generation"]) == (1, 2, 3)
    assert berlin["edges"] == [{"from": berlin["id"], "to": paris["id"], "kind": "supersedes"}]
    assert berlin["dirtied"] == [plan["id"]]
    assert session.tool("elench_graph_stats") == {
        "head_generation": 3,
        "nodes": 3,
        "facts": 2,
        "derived": 1,
        "rules": 0,
        "retired": 0,
        "edges": 2,
        "dirty": 1,
        "superseded": 1,
    }

    # The superseded fact and the dirty plan are not in the context. The superseded
    # fact is the history of the fact that replaced it.
    lock = session.lock(QUESTION)
    assert (lock["generation"], texts(lock), lock["dropped_conflicts"]) == (3, [BERLIN], [])
    assert lock["active_nodes"][0]["replaces"] == [{"id": paris["id"], "kind": "fact", "text": PARIS, "timestamp": 1}]
    arguments = {"compact_state": "state", "query": QUESTION, "history_depth": 0, "max_tokens": None}
    assert session.tool("elench_build_context_lock", arguments)["active_nodes"][0]["replaces"] == []

    report = session.tool("elench_recompute_dirty", {"gen_time": 4})
    assert (report["generation"], report["kept"], report["unchanged"]) == (4, [], [])
    assert [pair["old"] for pair in report["replaced"]] == [plan["id"]]
    assert session.tool("elench_graph_stats")["dirty"] == 0

    # The new plan comes with the fact that it depends on.
    lock = session.lock("train for the team")
    assert texts(lock) == [PLAN_NEW, BERLIN]
    (new_plan,) = [node for node in lock["active_nodes"] if node["kind"] == "derived"]
    assert new_plan["id"] == report["replaced"][0]["new"]
    assert new_plan["replaces"][0]["text"] == PLAN

    assert session.tool("elench_rollback", {"target_gen": 2}) == {"head_generation": 2}
    stats = session.tool("elench_graph_stats")
    assert (stats["head_generation"], stats["nodes"], stats["dirty"]) == (2, 2, 0)
    assert texts(session.lock("train for the team")) == [PLAN, PARIS]

    # No generation is erased: a rollback to a later generation is possible.
    session.tool("elench_rollback", {"target_gen": 4})
    assert texts(session.lock("train for the team")) == [PLAN_NEW, BERLIN]


def test_a_task_keeps_a_source_that_the_agent_does_not_name(session):
    paris = session.tool("elench_ingest_fact", {"text": PARIS, "source": "user", "event_time": 1})["id"]
    train = session.tool("elench_ingest_fact", {"text": "The office team likes trains.", "source": "user", "event_time": 1})["id"]
    session.tool("elench_begin_task", {"task": "trip"})
    found = session.tool("elench_search", {"query": "office", "task": "trip"})
    assert {item["id"] for item in found["items"]} == {paris, train}

    plan = session.tool("elench_add_derived", {"text": PLAN, "task": "trip", "cited_ids": [train], "event_time": 2})
    assert plan["manifest_ids"] == sorted([paris, train])
    assert (plan["cited_ids"], plan["dirty"]) == ([train], False)
    berlin = session.tool("elench_ingest_fact", {"text": BERLIN, "source": "user", "event_time": 3})
    assert berlin["dirtied"] == [plan["id"]]


def test_a_rebuild_with_the_same_meaning_keeps_the_id(tmp_path):
    session = Session(tmp_path, dict(TABLES, equivalences=[[PLAN, PLAN_NEW, 0.9]]))
    _, plan, _ = session.stale_plan()

    report = session.tool("elench_recompute_dirty")

    assert (report["kept"], report["replaced"], report["generation"]) == ([plan["id"]], [], 4)


def test_a_call_with_no_time_uses_the_clock(tmp_path):
    def fact(name, arguments):
        folder = tmp_path / name
        folder.mkdir()
        return Session(folder).tool("elench_ingest_fact", arguments)["id"]

    with_clock = fact("a", {"text": PARIS, "source": "user"})

    # The event time is a part of the id.
    assert with_clock == fact("b", {"text": PARIS, "source": "user", "event_time": CLOCK})
    assert with_clock != fact("c", {"text": PARIS, "source": "user", "event_time": 1})


def test_a_batch_writes_one_generation(session):
    facts = [
        {"text": PARIS, "source": "user", "event_time": 1, "trust": 0.5},
        {"text": BERLIN, "source": "user", "event_time": 2, "relate": True, "trust": None},
    ]

    report = session.tool("elench_ingest_batch", {"facts": facts, "gen_time": 7})

    assert report["generation"] == 1 and len(report["facts"]) == 2
    edge = report["facts"][1]["edges"][0]
    assert (edge["kind"], edge["to"]) == ("supersedes", report["facts"][0]["id"])
    assert session.tool("elench_graph_stats")["head_generation"] == 1
    assert session.tool("elench_ingest_batch", {"facts": []}) == {"generation": None, "facts": []}


def test_the_rules_have_a_tool_and_a_resource(session):
    first = session.tool("elench_add_rule", {"text": "Cite the source of each fact."})
    second = session.tool("elench_add_rule", {"text": "Give dates in ISO 8601.", "token_cost": 9, "gen_time": 5})
    assert (first["generation"], second["generation"]) == (1, 2)

    rules = {rule["id"]: rule for rule in session.tool("elench_rules")["rules"]}
    # 29 characters: 8 tokens, with four characters for each token.
    assert (rules[first["id"]]["token_cost"], rules[second["id"]]["token_cost"]) == (8, 9)
    assert all(rule["trials"] == 0 for rule in rules.values())

    # A rule with no trial has a neutral mean, which is no evidence against it: it stays.
    for min_trials in (0, 1):
        report = session.tool("elench_prune_rules", {"max_rules": 5, "min_trials": min_trials})
        assert report == {"retired": [], "generation": None}

    def read(uri):
        (content,) = session.result("resources/read", {"uri": uri})["contents"]
        assert (content["uri"], content["mimeType"]) == (uri, "application/json")
        return json.loads(content["text"])

    assert read("elench://rules") == session.tool("elench_rules")
    assert read("elench://graph/stats") == session.tool("elench_graph_stats")
    assert session.tool("elench_cache_stats") == {"hits": 0, "misses": 0}


def test_a_bad_tool_call_is_a_result_with_an_error(session):
    fact = "elench_ingest_fact"
    assert session.tool_error("elench_forget") == "unknown tool: elench_forget"
    assert session.tool_error(fact, {"text": PARIS}) == "`source` is necessary"
    assert session.tool_error(fact, {"text": PARIS, "source": "user", "when": 1}) == "`when` is not a field of this tool"
    assert session.tool_error(fact, {"text": 7, "source": "user"}) == "`text` must be a string"
    for not_an_integer in (1.5, True, 2**63):
        arguments = {"text": PARIS, "source": "user", "event_time": not_an_integer}
        assert session.tool_error(fact, arguments) == "`event_time` must be an integer"
    assert session.tool_error(fact, {"text": PARIS, "source": "user", "trust": True}) == "`trust` must be a number"
    assert session.tool_error(fact, []) == "the arguments must be an object"
    assert session.tool_error("elench_ingest_batch", {"facts": [{"text": PARIS}]}) == "`facts[0].source` is necessary"
    assert session.tool_error("elench_rollback", {"target_gen": -1}) == "`target_gen` must be 0 or more"
    assert session.tool_error("elench_add_derived", {"text": PLAN, "manifest_ids": ["xyz"]}) == "`xyz` is not a node id"
    # An error of the engine has the text of the engine.
    assert session.tool_error("elench_rollback", {"target_gen": 9}) == "generation 9 is not in the store"
    assert session.tool_error("elench_add_derived", {"text": PLAN, "manifest_ids": ["0" * 64]})

    # No bad call changed the store.
    assert session.tool("elench_graph_stats")["head_generation"] is None


def test_a_bad_message_is_a_json_rpc_error(session):
    half_pair = '{"jsonrpc":"2.0","id":"\\ud800","method":"ping"}'
    for not_json in ("{not json", '{"jsonrpc":"2.0","id":1,"method":"ping","params":NaN}', '{"id":1e400}', half_pair):
        answer = json.loads(session.server.handle_line(not_json))
        assert answer["error"] == {"code": -32700, "message": "the message is not correct JSON"}
        assert answer["id"] is None

    code = lambda answer: answer["error"]["code"]  # noqa: E731
    assert code(session.send(7)) == -32600
    assert code(session.send([])) == -32600
    assert code(session.send({"jsonrpc": "2.0", "id": 1})) == -32600
    assert code(session.request("tools/forget")) == -32601
    assert code(session.request("tools/call", {"arguments": {}})) == -32602
    assert code(session.request("resources/read")) == -32602
    assert code(session.request("resources/read", {"uri": "elench://nodes"})) == -32002

    # A notification and an answer of the client get no answer.
    for silent in (
        {"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {}},
        {"jsonrpc": "2.0", "method": "tools/forget"},
        {"jsonrpc": "2.0", "id": 4, "result": {}},
    ):
        assert session.server.handle_line(json.dumps(silent)) is None


def test_a_batch_of_messages_gets_one_array_of_answers(session):
    answers = session.send(
        [
            {"jsonrpc": "2.0", "id": "a", "method": "ping"},
            {"jsonrpc": "2.0", "method": "notifications/initialized"},
            {"jsonrpc": "2.0", "id": "b", "method": "tools/forget"},
        ]
    )

    assert [(answer["id"], "error" in answer) for answer in answers] == [("a", False), ("b", True)]
    assert session.server.handle_line('[{"jsonrpc":"2.0","method":"notifications/initialized"}]') is None


def test_serve_answers_a_line_that_is_not_utf8_and_continues(session):
    output = io.BytesIO()

    mcp.serve(session.server, io.BytesIO(b'\xff\xfe\n\n{"jsonrpc":"2.0","id":1,"method":"ping"}\n'), output)

    first, second = (json.loads(line) for line in output.getvalue().decode().splitlines())
    assert first["error"]["code"] == -32700
    assert second == {"jsonrpc": "2.0", "id": 1, "result": {}}


def test_the_configuration_comes_from_the_flags_and_the_variables():
    keys = {"TYPESAFE_API_KEY": "jev-key", "ELENCH_LLM_MODEL": "model-2026-01-01"}

    mock = mcp.parse(["--mock"], {"ELENCH_STORE": "a.redb", "ELENCH_CACHE": ""})
    assert mock == {"store": "a.redb", "cache": None, "mock": True, "thresholds": {}}
    assert mcp.parse(["--store", "b.redb", "--cache", "c.redb"], {"ELENCH_STORE": "a.redb", "ELENCH_MODE": "mock"}) == {
        "store": "b.redb",
        "cache": "c.redb",
        "mock": True,
        "thresholds": {},
    }
    assert mcp.parse(["--help"], {}) is None

    variables = dict(
        keys,
        OPENAI_API_KEY="c",
        OPEN_ROUTER_API_KEY="b",
        ELENCH_JEV_MODEL="jev-1.13.0",
        ELENCH_LLM_BASE_URL="http://llm.test/v1",
        ELENCH_LLM_EXTRA_BODY='{"provider": {"only": ["a"]}}',
        ELENCH_UCB_BETA="0.3",
        ELENCH_CONTEXT_TOP_K="10",
        ELENCH_RECENCY_HALF_LIFE="86400",
    )
    http = mcp.parse([], variables)
    assert http["store"] == "elench.redb" and http["mock"] is False
    assert http["system1"] == {"api_key": "jev-key", "model_id": "jev-1.13.0"}
    assert http["llm"] == {
        "api_key": "b",
        "model_id": "model-2026-01-01",
        "base_url": "http://llm.test/v1",
        "extra_body": {"provider": {"only": ["a"]}},
    }
    assert http["thresholds"] == {"ucb_beta": 0.3, "context_top_k": 10, "recency_half_life": 86400}
    assert mcp.parse([], dict(variables, LLM_API_KEY="a"))["llm"]["api_key"] == "a"

    def fault(arguments, variables):
        with pytest.raises(mcp.ConfigError) as error:
            mcp.parse(arguments, variables)
        return str(error.value)

    # A System 1 model selects the OpenAI client, with the key and the server of System 2.
    llm = {"LLM_API_KEY": "llm-key", "ELENCH_LLM_MODEL": "m"}
    model = dict(llm, ELENCH_S1_MODEL="small-2026-01-01")
    openai = {"kind": "openai", "api_key": "llm-key", "model_id": "small-2026-01-01"}
    assert mcp.parse([], model)["system1"] == openai
    assert mcp.parse([], dict(model, ELENCH_LLM_BASE_URL="http://llm.test/v1"))["system1"] == dict(openai, base_url="http://llm.test/v1")
    own = dict(model, ELENCH_S1_API_KEY="s1-key", ELENCH_S1_BASE_URL="http://s1.test/v1", ELENCH_LLM_BASE_URL="http://llm.test/v1")
    assert mcp.parse([], own)["system1"] == dict(openai, api_key="s1-key", base_url="http://s1.test/v1")
    # A Jev key does not change the selection. The mode does.
    assert mcp.parse([], dict(model, TYPESAFE_API_KEY="jev-key"))["system1"] == openai
    assert mcp.parse([], dict(model, TYPESAFE_API_KEY="jev-key", ELENCH_S1_MODE="jev"))["system1"] == {"api_key": "jev-key"}
    assert mcp.parse([], dict(model, ELENCH_S1_MODE="openai"))["system1"] == openai
    assert fault([], dict(llm, ELENCH_S1_MODE="openai")).startswith("ELENCH_S1_MODEL is necessary")
    assert fault([], dict(model, ELENCH_S1_MODE="jev")).startswith("TYPESAFE_API_KEY is necessary")
    assert fault([], dict(llm, ELENCH_S1_MODE="local")) == "ELENCH_S1_MODE is `local`: it must be `jev` or `openai`"
    assert fault([], {"ELENCH_S1_MODEL": "small", "ELENCH_LLM_MODEL": "m"}).startswith("LLM_API_KEY is necessary")
    assert mcp.parse(["--mock"], {"ELENCH_S1_MODE": "local"})["mock"] is True
    # System 1 has its own extra body. The options of System 2 do not go to System 1.
    provider = '{"provider": {"only": ["a"]}}'
    assert mcp.parse([], dict(model, ELENCH_S1_EXTRA_BODY=provider))["system1"] == dict(openai, extra_body={"provider": {"only": ["a"]}})
    shared = mcp.parse([], dict(model, ELENCH_LLM_EXTRA_BODY=provider))
    assert shared["system1"] == openai and shared["llm"]["extra_body"] == {"provider": {"only": ["a"]}}
    for not_an_object in ("[1]", "7", "{not json"):
        assert fault([], dict(model, ELENCH_S1_EXTRA_BODY=not_an_object)) == f"ELENCH_S1_EXTRA_BODY is `{not_an_object}`: it must be a JSON object"
    assert mcp.parse([], dict(llm, TYPESAFE_API_KEY="k", ELENCH_S1_EXTRA_BODY="[1]"))["system1"] == {"api_key": "k"}

    # An embedding model selects the hybrid retrieval, with the key and the server of System 2.
    embed = dict(model, ELENCH_EMBED_MODEL="embed-2026-01-01")
    assert "embed" not in mcp.parse([], model)
    assert mcp.parse([], embed)["embed"] == {"api_key": "llm-key", "model_id": "embed-2026-01-01"}
    assert mcp.parse([], dict(embed, ELENCH_LLM_BASE_URL="http://llm.test/v1"))["embed"]["base_url"] == "http://llm.test/v1"
    own = dict(embed, ELENCH_EMBED_API_KEY="embed-key", ELENCH_EMBED_BASE_URL="http://embed.test/v1", ELENCH_LLM_BASE_URL="http://llm.test/v1")
    own.update(ELENCH_EMBED_DIMENSIONS="256", ELENCH_EMBED_MIN_COSINE="-0.5", ELENCH_EMBED_RRF_K="0")
    client = {"api_key": "embed-key", "model_id": "embed-2026-01-01", "base_url": "http://embed.test/v1"}
    assert mcp.parse([], own)["embed"] == dict(client, dimensions=256, min_cosine=-0.5, rrf_k=0.0)
    for name, values, permitted in (
        ("ELENCH_EMBED_DIMENSIONS", ("0", "-1", "1.5", "many"), "a whole number, more than 0"),
        ("ELENCH_EMBED_MIN_COSINE", ("1.5", "-2", "NaN", "high"), "in [-1, 1]"),
        ("ELENCH_EMBED_RRF_K", ("-1", "inf", "NaN", "many"), "0 or more"),
    ):
        for value in values:
            assert fault([], dict(embed, **{name: value})) == f"{name} is `{value}`: it must be {permitted}"
    # Mock mode uses the mock embedder, and reads no other variable of the client.
    mock = {"ELENCH_EMBED_MODEL": "e", "ELENCH_EMBED_DIMENSIONS": "0", "ELENCH_EMBED_MIN_COSINE": "2"}
    assert mcp.parse(["--mock"], mock)["embed"] == {"model_id": "e"}
    assert "embed" not in mcp.parse(["--mock"], {})

    assert fault([], {}).startswith("TYPESAFE_API_KEY is necessary")
    assert fault([], {"TYPESAFE_API_KEY": "k", "ELENCH_LLM_MODEL": "m"}).startswith("LLM_API_KEY is necessary")
    assert fault([], {"TYPESAFE_API_KEY": "k", "LLM_API_KEY": "k"}).startswith("ELENCH_LLM_MODEL is necessary")
    assert fault(["--stor"], {}) == "`--stor` is not an argument of elench_mcp.py. See --help."
    assert fault(["--store"], {}) == "--store must have a value"
    assert "a JSON object" in fault([], dict(keys, LLM_API_KEY="k", ELENCH_LLM_EXTRA_BODY="[1]"))
    for name, value in (
        ("ELENCH_EARLY_CUTOFF_THRESHOLD", "1.5"),
        ("ELENCH_EARLY_CUTOFF_THRESHOLD", "NaN"),
        ("ELENCH_UCB_BETA", "-1"),
        ("ELENCH_CONTEXT_TOP_K", "many"),
        ("ELENCH_INGEST_TOP_K", "-2"),
        ("ELENCH_RECENCY_HALF_LIFE", "0"),
        ("ELENCH_MODE", "live"),
    ):
        assert fault(["--mock"], {name: value}).startswith(f"{name} is `{value}`: it must be ")


def run(command, lines, **environment):
    """Runs a server program with the lines on its stdin. No variable of the caller goes
    to the program."""
    text = "".join(line + "\n" for line in lines)
    env = {"PATH": "/usr/bin:/bin", **environment}
    return subprocess.run(command, input=text, capture_output=True, text=True, timeout=60, env=env, check=False)


def python_server(store, *arguments):
    return [sys.executable, str(SERVER), "--store", str(store), *arguments]


def test_the_program_writes_only_the_answers_to_stdout(tmp_path):
    lines = [
        '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26"}}',
        '{"jsonrpc":"2.0","method":"notifications/initialized"}',
        "",
        '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"elench_ingest_fact",'
        '"arguments":{"text":"The office\\nis in Paris.","source":"user","event_time":1}}}',
        '{"jsonrpc":"2.0","id":3,"method":"resources/read","params":{"uri":"elench://graph/stats"}}',
    ]

    # The folder of the store is not there: the server makes it.
    done = run(python_server(tmp_path / "new" / "elench.redb", "--mock"), lines)

    assert done.returncode == 0, done.stderr
    answers = [json.loads(line) for line in done.stdout.splitlines()]
    assert [answer["id"] for answer in answers] == [1, 2, 3]
    assert answers[1]["result"]["structuredContent"]["generation"] == 1
    assert json.loads(answers[2]["result"]["contents"][0]["text"])["facts"] == 1
    assert "elench_mcp.py: ready" in done.stderr


def test_a_bad_start_stops_the_program_with_a_clear_error(tmp_path):
    store = tmp_path / "elench.redb"

    # A store that a different process has open: this test is that process.
    with elench.Engine.with_mocks(str(store)):
        locked = run(python_server(store, "--mock"), [])
    assert (locked.returncode, locked.stdout) == (2, "")
    assert "is open in a different process" in locked.stderr and "--store" in locked.stderr

    no_key = run(python_server(store), [])
    assert (no_key.returncode, no_key.stdout) == (2, "")
    assert "TYPESAFE_API_KEY is necessary" in no_key.stderr

    bad_value = run(python_server(store, "--mock"), [], ELENCH_UCB_BETA="-1")
    assert (bad_value.returncode, bad_value.stdout) == (2, "")
    assert "ELENCH_UCB_BETA is `-1`: it must be 0 or more" in bad_value.stderr

    below_a_file = run(python_server(store / "elench.redb", "--mock"), [])
    assert (below_a_file.returncode, below_a_file.stdout) == (2, "")
    assert "cannot open the store" in below_a_file.stderr

    usage = run(python_server(store, "--help"), [])
    assert (usage.returncode, usage.stdout) == (0, "")
    assert usage.stderr.startswith("Usage: elench_mcp.py")


def rust_server():
    """The newest build of `elench-mcp`. `cargo test --workspace` makes the debug build."""
    builds = [ROOT / "target" / profile / "elench-mcp" for profile in ("debug", "release")]
    builds = [build for build in builds if build.exists()]
    return max(builds, key=lambda build: build.stat().st_mtime) if builds else None


def call(id, name, arguments=None):
    return json.dumps({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": arguments}})


# The ids of three nodes of the parity session. An id is a hash of the content of its node.
PARIS_ID = "6586af34a37ffab9410afa23cec3cea9b590e6d697c8b9db2bfc5bdd347c7143"
PLAN_ID = "03dc790da34bbe365fece57bc48a177417d760db1be2bcef9140e76328e07ae3"
RULE_ID = "7c8112f3db8db84ee58d172765f10ddb382bd3cc15996514f41e921f9a3ef88b"


def parity_session():
    """One session with a time in each call, so that the two servers make the same ids."""
    paris = {"text": PARIS, "source": "user", "event_time": 1}
    lock = {"compact_state": "state", "query": "office train", "now": 9}
    lines = [
        '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}',
        '{"jsonrpc":"2.0","method":"notifications/initialized"}',
        '{"jsonrpc":"2.0","id":2,"method":"ping"}',
        '{"jsonrpc":"2.0","id":3,"method":"tools/list"}',
        '{"jsonrpc":"2.0","id":4,"method":"resources/list"}',
        call(5, "elench_ingest_batch", {"facts": [paris, {"text": "Zoë likes the 08:15 train. 🚆", "source": "chat", "event_time": 2, "trust": 0.5, "relate": False}], "gen_time": 2}),
        call(6, "elench_ingest_batch", {"facts": [paris], "gen_time": 3}),
        call(7, "elench_build_context_lock", lock),
        call(8, "elench_build_context_lock", dict(lock, max_tokens=5, history_depth=3)),
        call(9, "elench_add_rule", {"text": "Écris les dates en ISO 8601.", "gen_time": 4}),
        call(10, "elench_add_rule", {"text": "Cite the source.", "token_cost": 0, "gen_time": 5}),
        call(11, "elench_rules"),
        call(12, "elench_prune_rules", {"max_rules": 3, "min_trials": 2**40, "gen_time": 6}),
        call(13, "elench_recompute_dirty", {"gen_time": 7}),
        call(14, "elench_graph_stats"),
        call(15, "elench_rollback", {"target_gen": 1}),
        call(16, "elench_graph_stats", {}),
        call(17, "elench_cache_stats"),
        '{"jsonrpc":"2.0","id":18,"method":"resources/read","params":{"uri":"elench://rules"}}',
        '{"jsonrpc":"2.0","id":19,"method":"resources/read","params":{"uri":"elench://graph/stats"}}',
        # Each bad call and each bad message has the same answer.
        call(20, "elench_forget"),
        call(21, "elench_ingest_fact", {"text": PARIS}),
        call(22, "elench_ingest_fact", {"zeta": 1, "alpha": 2, "text": 3}),
        call(23, "elench_ingest_fact", {"text": PARIS, "source": "user", "trust": "high"}),
        call(24, "elench_ingest_batch", {"facts": [paris, {"text": PARIS, "source": 4}]}),
        call(25, "elench_build_context_lock", {"compact_state": "s", "query": "q", "max_tokens": -1}),
        call(26, "elench_add_derived", {"text": PLAN, "manifest_ids": ["xyz"], "event_time": 1, "gen_time": 1}),
        call(27, "elench_add_derived", {"text": PLAN, "manifest_ids": ["0" * 64], "event_time": 1, "gen_time": 1}),
        call(28, "elench_add_derived", {"text": PLAN, "manifest_ids": [], "event_time": 1, "gen_time": 1}),
        call(29, "elench_rollback", {"target_gen": 99}),
        call(30, "elench_rules", "none"),
        '{"jsonrpc":"2.0","id":31,"method":"tools/call","params":{}}',
        '{"jsonrpc":"2.0","id":32,"method":"resources/read","params":{"uri":"elench://nodes"}}',
        '{"jsonrpc":"2.0","id":33,"method":"prompts/list"}',
        "{not json",
        '{"jsonrpc":"2.0","id":34,"method":"ping","params":NaN}',
        '{"jsonrpc":"2.0","id":"\\ud800","method":"ping"}',
        "7",
        '{"jsonrpc":"2.0","id":null,"method":"ping"}',
        '[{"jsonrpc":"2.0","id":"a","method":"ping"},{"jsonrpc":"2.0","method":"x"},{"id":"b"}]',
        '{"jsonrpc":"2.0","id":35,"result":{}}',
        # The tools that examine the memory, after the rollback to the two facts.
        call(36, "elench_add_derived", {"text": PLAN, "manifest_ids": [PARIS_ID], "event_time": 3, "gen_time": 8}),
        call(37, "elench_add_rule", {"text": "Cite the source.", "token_cost": 4, "gen_time": 9}),
        call(38, "elench_ingest_fact", {"text": BERLIN, "source": "user", "event_time": 4, "gen_time": 10, "trust": 0.25}),
        call(39, "elench_list_dirty"),
        call(40, "elench_list_nodes"),
        call(41, "elench_list_nodes", {"kind": "fact", "include_superseded": True, "limit": 2}),
        call(42, "elench_get_node", {"node_id": PARIS_ID, "history_depth": 2**40}),
        call(43, "elench_get_node", {"node_id": PLAN_ID}),
        call(44, "elench_get_node", {"node_id": RULE_ID, "history_depth": None}),
        '{"jsonrpc":"2.0","id":45,"method":"resources/read","params":{"uri":"elench://graph/dirty"}}',
        call(46, "elench_get_node", {"node_id": "0" * 64}),
        call(47, "elench_get_node", {"node_id": "xyz"}),
        call(48, "elench_get_node", {"history_depth": 1}),
        call(49, "elench_list_nodes", {"kind": "plan"}),
        call(50, "elench_list_nodes", {"limit": -1}),
        call(51, "elench_list_nodes", {"include_superseded": "yes"}),
        # The list of the items that a task read, and the conclusions made from it.
        call(52, "elench_search", {"query": "office train", "task": "trip"}),
        call(53, "elench_ingest_fact", {"text": "x", "source": "user", "task": "trip"}),
        call(54, "elench_add_derived", {"text": "Go.", "event_time": 5, "gen_time": 11}),
        call(55, "elench_begin_task", {"task": "trip"}),
        call(56, "elench_begin_task", {"task": "trip"}),
        call(57, "elench_add_derived", {"text": "Go.", "task": "trip", "event_time": 5, "gen_time": 11}),
        call(58, "elench_search", {"query": "office train", "task": "trip", "limit": 2}),
        call(59, "elench_ingest_fact", {"text": "The team has six persons.", "source": "user", "event_time": 5, "gen_time": 11, "task": "trip"}),
        call(60, "elench_add_derived", {"text": "Go.", "task": "trip", "cited_ids": [PARIS_ID], "event_time": 5, "gen_time": 12}),
        call(61, "elench_get_node", {"node_id": RULE_ID, "task": "trip"}),
        call(62, "elench_get_node", {"node_id": PLAN_ID, "task": "trip"}),
        call(63, "elench_build_context_lock", dict(lock, task="trip")),
        call(64, "elench_list_nodes", {"task": "trip"}),
        call(65, "elench_add_derived", {"text": "Go now.", "task": "trip", "manifest_ids": None, "event_time": 6, "gen_time": 13}),
        call(66, "elench_add_derived", {"text": "Wait.", "manifest_ids": [PARIS_ID, PLAN_ID], "cited_ids": [PLAN_ID], "event_time": 7, "gen_time": 14}),
        call(67, "elench_rollback", {"target_gen": 1}),
        call(68, "elench_search", {"query": "office", "task": "trip"}),
        call(69, "elench_search", {"query": "office"}),
        # A rebuild of some conclusions, and the ids that it does not accept.
        call(70, "elench_add_derived", {"text": PLAN, "manifest_ids": [PARIS_ID], "event_time": 3, "gen_time": 20}),
        call(71, "elench_ingest_fact", {"text": BERLIN, "source": "user", "event_time": 4, "gen_time": 21}),
        call(72, "elench_recompute_dirty", {"ids": [], "gen_time": 22}),
        call(73, "elench_recompute_dirty", {"ids": [PARIS_ID], "gen_time": 22}),
        call(74, "elench_recompute_dirty", {"ids": ["0" * 64], "gen_time": 22}),
        call(75, "elench_recompute_dirty", {"ids": ["xyz"], "gen_time": 22}),
        call(76, "elench_recompute_dirty", {"ids": PLAN_ID, "gen_time": 22}),
        call(77, "elench_recompute_dirty", {"ids": [PLAN_ID], "gen_time": 22}),
        call(78, "elench_recompute_dirty", {"ids": None, "gen_time": 23}),
    ]
    return lines


def test_the_python_server_and_the_rust_server_give_the_same_answers(tmp_path):
    binary = rust_server()
    if binary is None:
        pytest.skip("no build of elench-mcp: run `cargo build -p elench-mcp`")
    lines = parity_session()

    python = run(python_server(tmp_path / "python.redb", "--mock"), lines)
    rust = run([str(binary), "--store", str(tmp_path / "rust.redb"), "--mock"], lines)

    assert (python.returncode, rust.returncode) == (0, 0), (python.stderr, rust.stderr)
    python_answers = [json.loads(line) for line in python.stdout.splitlines()]
    rust_answers = [json.loads(line) for line in rust.stdout.splitlines()]
    assert len(python_answers) == 82
    for python_answer, rust_answer in zip(python_answers, rust_answers, strict=True):
        assert python_answer == rust_answer
    # The two write the same bytes, not only the same values.
    assert python.stdout == rust.stdout

    # The session did what it must: facts with an id, and errors with a text.
    by_id = {answer["id"]: answer for answer in python_answers if isinstance(answer, dict)}
    assert by_id[5]["result"]["structuredContent"]["generation"] == 1
    assert by_id[6]["result"]["isError"] is True
    assert len(by_id[11]["result"]["structuredContent"]["rules"]) == 2
    assert by_id[16]["result"]["structuredContent"]["head_generation"] == 1
    assert all(by_id[id]["result"]["isError"] is True for id in [*range(20, 31), *range(46, 55), 56, 57, 68])
    listed = [node["id"] for node in by_id[40]["result"]["structuredContent"]["nodes"]]
    assert (len(listed), listed[1], listed[3], listed[4]) == (5, PLAN_ID, PARIS_ID, RULE_ID)
    assert by_id[42]["result"]["structuredContent"]["edges"] == [{"from": PLAN_ID, "to": PARIS_ID, "kind": "depends_on"}]
    assert by_id[44]["result"]["structuredContent"]["token_cost"] == 4
    assert all(by_id[id]["result"]["isError"] is False for id in [55, *range(58, 68), 69])
    go, go_now, wait = (by_id[id]["result"]["structuredContent"] for id in (60, 65, 66))
    # Two items of the search and the new fact, but the text uses one of them.
    assert (len(go["manifest_ids"]), go["cited_ids"]) == (3, [PARIS_ID])
    assert set(go["manifest_ids"]) < set(go_now["manifest_ids"]) == set(go_now["cited_ids"])
    assert PLAN_ID in go_now["manifest_ids"] and RULE_ID not in go_now["manifest_ids"]
    assert (sorted(wait["manifest_ids"]), wait["cited_ids"]) == (sorted([PARIS_ID, PLAN_ID]), [PLAN_ID])

    assert by_id[72]["result"]["structuredContent"]["generation"] is None
    assert all(by_id[id]["result"]["isError"] is True for id in range(73, 77))
    assert all(by_id[id]["result"]["isError"] is False for id in (77, 78))

    # The same session with the hybrid retriever of the mock mode: the mock embedder makes no call.
    commands = (python_server(tmp_path / "python-hybrid.redb", "--mock"), [str(binary), "--store", str(tmp_path / "rust-hybrid.redb"), "--mock"])
    hybrid = [run(command, lines, ELENCH_EMBED_MODEL="embed-2026-01-01") for command in commands]
    assert hybrid[0].stdout == hybrid[1].stdout and len(hybrid[0].stdout.splitlines()) == 82
    assert all("embeddings" in server.stderr and "mock-embed" in server.stderr for server in hybrid)


# Keys that are not real and URLs of a closed local port: a call cannot leave the computer.
HTTP_MODE = {
    "TYPESAFE_API_KEY": "not-a-key",
    "LLM_API_KEY": "not-a-key",
    "ELENCH_LLM_MODEL": "model-2026-01-01",
    "ELENCH_JEV_BASE_URL": "http://127.0.0.1:9",
    "ELENCH_LLM_BASE_URL": "http://127.0.0.1:9/v1",
    "ELENCH_LLM_EXTRA_BODY": '{"provider": {"only": ["a"]}}',
    "ELENCH_CONTEXT_TOP_K": "10",
}


def test_the_default_mode_starts_and_answers_with_no_model_call(tmp_path):
    lines = [
        '{"jsonrpc":"2.0","id":1,"method":"tools/list"}',
        call(2, "elench_ingest_fact", {"text": PARIS, "source": "user", "event_time": 1, "relate": False}),
        call(3, "elench_add_rule", {"text": "Cite the source.", "gen_time": 2}),
        call(4, "elench_graph_stats"),
        call(5, "elench_cache_stats"),
    ]
    commands = {"python": python_server(tmp_path / "python" / "elench.redb", "--cache", str(tmp_path / "python-cache.redb"))}
    if rust_server() is not None:
        commands["rust"] = [str(rust_server()), "--store", str(tmp_path / "rust" / "elench.redb"), "--cache", str(tmp_path / "rust-cache.redb")]

    done = {name: run(command, lines, **HTTP_MODE) for name, command in commands.items()}

    for name, server in done.items():
        assert server.returncode == 0, (name, server.stderr)
        assert "jev-1.16.0" in server.stderr, name
        assert (tmp_path / f"{name}-cache.redb").exists()
    answers = [json.loads(line) for line in done["python"].stdout.splitlines()]
    assert answers[3]["result"]["structuredContent"]["head_generation"] == 2
    assert answers[4]["result"]["structuredContent"] == {"hits": 0, "misses": 0}
    assert len({server.stdout for server in done.values()}) == 1

    # A model alias that can move stops each server.
    for name, command in commands.items():
        alias = run(command, [], **dict(HTTP_MODE, ELENCH_JEV_MODEL="jev-latest"))
        assert (alias.returncode, alias.stdout) == (2, ""), name
        assert "jev-latest" in alias.stderr, name

    # A System 1 model starts each server with no Jev key. An embedding model gives the hybrid retrieval.
    no_jev = {name: value for name, value in HTTP_MODE.items() if name != "TYPESAFE_API_KEY"}
    models = {"ELENCH_S1_MODEL": "small-2026-01-01", "ELENCH_EMBED_MODEL": "embed-2026-01-01"}
    models.update(ELENCH_S1_EXTRA_BODY='{"provider": {"only": ["a"]}}', ELENCH_EMBED_MIN_COSINE="0.4", ELENCH_EMBED_RRF_K="10")
    done = {name: run(command, lines, **no_jev, **models) for name, command in commands.items()}
    for name, server in done.items():
        assert server.returncode == 0, (name, server.stderr)
        # The extra body of System 1 is a part of its version.
        assert "openai-s1+prompts-1+http://127.0.0.1:9/v1+small-2026-01-01+{" in server.stderr, name
        assert "openai-embed+http://127.0.0.1:9/v1+embed-2026-01-01" in server.stderr, name
    assert len({server.stdout for server in done.values()}) == 1


PLUGIN = ROOT / "plugin"
# The fields of https://antigravity.google/schemas/v1/plugin.json. It permits no other field.
MANIFEST_FIELDS = {
    "$schema", "name", "displayName", "description", "version", "disabled", "logo", "suggestedPrompts",
    "skills", "author", "homepage", "repository", "license", "keywords", "extensions",
}  # fmt: skip


def test_the_plugin_agrees_with_the_server():
    manifest = json.loads((PLUGIN / "plugin.json").read_text())
    assert set(manifest) <= MANIFEST_FIELDS
    assert (manifest["name"], manifest["displayName"], manifest["logo"]) == ("elench", "Elench", "assets/logo.svg")
    assert len(manifest["suggestedPrompts"]) == 3 and all(prompt.strip() for prompt in manifest["suggestedPrompts"])
    logo = (PLUGIN / manifest["logo"]).read_text()
    assert 'viewBox="0 0 128 128"' in logo

    (name, server), = json.loads((PLUGIN / "mcp_config.json").read_text())["mcpServers"].items()
    assert (name, server["command"]) == ("elench", "elench-mcp")
    variables = [variable["name"] for variable in server["variables"]]
    assert variables == ["ELENCH_STORE", "TYPESAFE_API_KEY", "LLM_API_KEY", "ELENCH_LLM_MODEL"]
    assert server["env"] == {variable: f"${{{variable}}}" for variable in variables}
    # Each variable of the plugin is one that the server reads.
    assert all(variable in mcp.USAGE for variable in variables)

    # Claude Code and Codex read these files.
    claude = json.loads((PLUGIN / ".claude-plugin/plugin.json").read_text())
    assert (claude["name"], claude["version"]) == ("elench", manifest["version"])
    entry, = json.loads((ROOT / ".claude-plugin/marketplace.json").read_text())["plugins"]
    assert (entry["name"], ROOT / entry["source"]) == ("elench", PLUGIN)
    server = json.loads((PLUGIN / ".mcp.json").read_text())["mcpServers"]["elench"]
    assert (server["command"], server["args"][0]) == ("sh", "-c")
    start, arguments = server["args"][1].split(" elench-mcp ")
    assert start.endswith("/scripts/run.sh\"")
    assert mcp.parse(arguments.split(), {}) == {"store": ".elench/local.redb", "local": True}
    hook, = json.loads((PLUGIN / "hooks/hooks.json").read_text())["hooks"]["SessionStart"]
    assert "${CLAUDE_PLUGIN_ROOT}/rules/AGENTS.md" in hook["hooks"][0]["command"]

    # The rule has no front matter. The server texts say how to use the tools, so the
    # plugin has no skill.
    assert (PLUGIN / "rules" / "AGENTS.md").read_text().startswith("# ")
    assert not (PLUGIN / "skills").exists()

    # A tool that a text of the plugin names is a tool of the server.
    named = set()
    for path in [*PLUGIN.rglob("*.md"), *PLUGIN.rglob("*.json")]:
        named |= set(re.findall(r"\belench_[a-z_]+", path.read_text()))
    local = json.loads((PLUGIN / "mcp_config.local.json").read_text())["mcpServers"]["elench"]
    assert local["command"] == "elench-mcp" and local["args"][:2] == ["--local", "--store"]
    local_tools = {tool["name"] for tool in mcp.LOCAL_DEFINITION["tools"]}
    assert named - {"elench_mcp"} <= set(TOOLS) | local_tools
    assert {"elench_define", "elench_patch", "elench_ingest_document"} <= named
    assert {"elench_build_context_lock", "elench_add_derived", "elench_ingest_batch", "elench_recompute_dirty"} <= named


def test_local_configuration():
    assert mcp.parse(["--local"], {"ELENCH_MODE": "http", "ELENCH_CACHE": "unused"}) == {
        "store": "elench-local.redb", "local": True,
    }
    assert mcp.parse([], {"ELENCH_MODE": "local", "ELENCH_STORE": "data"})["store"] == "data"
    assert mcp.parse(["--mock"], {"ELENCH_MODE": "local"})["mock"]
    for args in (["--local", "--mock"], ["--local", "--cache", "cache"], ["--store", "--local"]):
        with pytest.raises(mcp.ConfigError):
            mcp.parse(args, {})


def test_local_offline_sessions_and_restart(tmp_path):
    definition = json.loads((ROOT / "crates/mcp/src/local.json").read_text())
    assert mcp.LOCAL_DEFINITION == definition
    servers = [python_server(tmp_path / "python.redb", "--local")]
    binary = rust_server()
    if binary:
        servers.append([str(binary), "--store", str(tmp_path / "rust.redb"), "--local"])
    query = {"name": "sum"}
    commands = [
        '{"id":1,"method":"initialize","jsonrpc":"2.0"}',
        '{"id":2,"method":"tools/list","jsonrpc":"2.0"}',
        '{"id":3,"method":"resources/list","jsonrpc":"2.0"}',
        call(4, "elench_ingest_documents", {"documents": {"d": [{"id": "A", "n": 4, "x": None}]}}),
        call(5, "elench_define", {**query, "formula": {"op": "sum_field", "document": "d", "field": "n"}}),
        call(6, "elench_field", {"document": "d", "record": "A", "field": "x"}),
        call(7, "elench_field", {"document": "d", "record": "A", "field": "y"}),
        call(8, "elench_keys", {"document": "d"}),
        call(9, "elench_list_documents"),
        call(10, "elench_ingest_fact", {"text": "not available"}),
        call(11, "elench_status", {"unknown": 1}),
    ]
    notes = [
        call(1, "elench_save_note", {"title": "Jobs run on BullMQ", "text": "API_KEY=abc123def", "kind": "decision"}),
        call(2, "elench_save_note", {"title": "Jobs run on pg-boss", "text": "No server.", "kind": "decision"}),
        call(3, "elench_search", {"query": "jobs"}),
        call(4, "elench_forget_note", {"note": "n1"}),
        call(5, "elench_forget_note", {"note": "n1"}),
        call(6, "elench_add_notes", {"notes": []}),
        call(7, "elench_ingest_document", {"document": "d", "records": {"A": {"n": 1.1}}}),
        call(8, "elench_save_note", {"title": "N is low", "text": "x", "kind": "fact", "uses": [{"document": "d", "record": "A"}]}),
        call(9, "elench_patch", {"document": "d", "record": "A", "fields": {"n": 0.3}}),
    ]
    more = [
        call(1, "elench_patch_many", {"document": "d", "updates": {"A": {"n": 8}}, "recompute": True}),
        call(2, "elench_status"),
        call(3, "elench_manifest", query),
        call(4, "elench_get", query),
        call(5, "elench_patch", {"document": "d", "record": "A", "fields": {"n": 9}}),
        call(6, "elench_get", query),
        '{"id":7,"method":"resources/read","params":{"uri":"elench://graph/dirty"}}',
        call(8, "elench_build_context_lock"),
        call(9, "elench_recompute_dirty"),
        call(10, "elench_get", query),
        call(11, "elench_rollback", {"target_gen": 2}),
        call(12, "elench_get", query),
        call(13, "elench_generations"),
        call(14, "elench_list_outputs"),
        call(15, "elench_graph_stats"),
        '{"id":16,"method":"resources/read","params":{"uri":"elench://rules"}}',
        call(17, "elench_ingest_document", {"document": "d", "records": {"B": {"n": 5}, "C": {"n": 6}}}),
        call(18, "elench_list_dirty"),
        call(19, "elench_recompute_dirty"),
        call(20, "elench_get", query),
    ]

    def session(lines):
        results = []
        for command in servers:
            done = run(command, lines, ELENCH_EMBED_MODEL="invalid-latest", ELENCH_LLM_EXTRA_BODY="bad")
            assert done.returncode == 0, done.stderr
            results.append([json.loads(line) for line in done.stdout.splitlines()])
        assert all(result == results[0] for result in results)
        return {r["id"]: r.get("result", {}).get("structuredContent", r.get("result", r.get("error"))) for r in results[0]}

    first = session(commands)
    assert first[2]["tools"] == definition["tools"] and first[3]["resources"] == definition["resources"]
    assert first[5]["value"] == 4
    assert first[6] == {"found": True, "value": None} and not first[7]["found"]
    assert first[8]["keys"] == ["A"] and first[9]["documents"] == ["d"]
    assert first[10]["isError"] and first[11]["isError"]
    after = session(more)
    assert after[2] == {"mode": "local", "head_generation": 3, "is_loaded": False}
    assert len(after[3]["manifest"]) == 2 and after[4]["value"] == 8
    assert after[6]["isError"] and json.loads(after[7]["contents"][0]["text"])["dirty"] == after[5]["dirty"]
    assert all(node["key"]["kind"] != "output" for node in after[8]["active_nodes"])
    assert after[10]["value"] == 9 and after[12]["value"] == 4
    assert after[13]["generations"] == [1, 2, 3, 4, 5] and after[14]["total"] == 1
    assert after[15]["head_generation"] == 2 and after[16]["code"] == -32002
    assert after[18]["dirty"] and after[20]["value"] == 11
    saved = session(notes)
    assert saved[1]["redacted"] == 1 and saved[2]["similar"][0]["note"] == "n1"
    assert len(saved[3]["items"]) == 2 and saved[5]["isError"] and saved[6]["isError"]
    change, = saved[9]["stale_notes"][0]["changes"]
    assert (change["was"], change["now"]) == (1.1, 0.3) and "stale_notes" not in saved[8]


def test_many_local_servers_use_one_store(tmp_path):
    store = tmp_path / "a.redb"
    binary = rust_server()
    commands = [python_server(store, "--local"), [str(binary), "--store", str(store), "--local"] if binary else python_server(store, "--local")]
    servers = [subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) for command in commands]

    def ask(server, name, arguments):
        server.stdin.write(call(1, name, arguments) + "\n")
        server.stdin.flush()
        return json.loads(server.stdout.readline())["result"]["structuredContent"]

    ask(servers[0], "elench_ingest_document", {"document": "d", "records": [{"id": "A", "x": 1, "y": 1}]})
    ask(servers[1], "elench_patch", {"document": "d", "record": "A", "fields": {"x": 2}})
    ask(servers[0], "elench_patch", {"document": "d", "record": "A", "fields": {"y": 3}})
    for server in servers:
        assert [ask(server, "elench_field", {"document": "d", "record": "A", "field": field})["value"] for field in "xy"] == [2, 3]
        assert ask(server, "elench_status", {})["head_generation"] == 3
        server.stdin.close()
        assert server.wait() == 0


def test_local_rule_gives_the_same_answers_on_the_two_servers(tmp_path):
    servers = [python_server(tmp_path / "python.redb", "--local")]
    binary = rust_server()
    if binary:
        servers.append([str(binary), "--store", str(tmp_path / "rust.redb"), "--local"])

    def read(name):
        return {"op": "field", "document": "d", "record": {"var": "arg"}, "field": name}

    rule = {"name": "cost", "formula": {"op": "multiply", "left": read("price"), "right": read("units")}}
    records = {"A": {"price": 100, "units": 2}, "B": {"price": 60, "units": 1}}
    lines = [
        call(1, "elench_ingest_document", {"document": "d", "records": records}),
        call(2, "elench_define", rule),
        call(3, "elench_get", {"name": "cost", "arg": "A"}),
        call(4, "elench_patch", {"document": "d", "record": "A", "fields": {"price": 110}, "recompute": True}),
        call(5, "elench_get", {"name": "cost", "arg": "A"}),
        call(6, "elench_get", {"name": "cost", "arg": "B"}),
        call(7, "elench_get", {"name": "cost", "arg": "Z"}),
        call(8, "elench_list_outputs"),
    ]
    replies = []
    for command in servers:
        done = run(command, lines)
        assert done.returncode == 0, done.stderr
        replies.append([json.loads(line)["result"] for line in done.stdout.splitlines()])
    assert all(reply == replies[0] for reply in replies)
    results = [reply.get("structuredContent", reply) for reply in replies[0]]
    assert [results[i]["value"] for i in (2, 4, 5)] == [200, 220, 60]
    absent = {"kind": "field", "document": "d", "record": "Z", "field": "price"}
    assert results[6] == {"found": False, "value": None, "missing": absent}
    assert results[7]["total"] == 2 and results[7]["rules"] == [rule]


def test_strict_store_lock_protocol(tmp_path):
    binary = rust_server()
    servers = [python_server(tmp_path / "python.redb", "--local", "--strict")]
    if binary:
        servers.append([str(binary), "--store", str(tmp_path / "rust.redb"), "--local", "--strict"])

    def session(*operations):
        lines = [call(i, "elench_" + name, args) for i, (name, args) in enumerate(operations, 1)]
        replies = []
        for command in servers:
            response = run(command, lines)
            assert response.returncode == 0, response.stderr
            replies.append([json.loads(line)["result"] for line in response.stdout.splitlines()])
        assert all(r == replies[0] for r in replies)
        assert len(replies[0]) == len(lines)
        return [r.get("structuredContent", r) for r in replies[0]]

    key = {"kind": "output", "name": "total"}
    capture = ("capture_context", {"keys": [key]})
    first = session(
        ("ingest_document", {"document": "d", "records": [{"id": "a", "n": 7}]}),
        ("define", {"name": "total", "formula": {"op": "sum_field", "document": "d", "field": "n"}}),
        capture,
    )[-1]
    ident = {"id": first["id"]}
    verified, current, page, rebuilt, summary = session(
        ("verify_lock", ident), ("check_current", ident),
        ("replay_lock", dict(ident, limit=11)), ("rebuild_lock", dict(ident, scope="local")),
        ("redact_lock", ident),
    )
    assert verified["id"] == first["id"] and current["current"]
    assert not summary["replayable"] and summary["id"] != first["id"]
    rest = session(("replay_lock", dict(ident, offset=page["next"])))[0]
    assert page["text"] + rest["text"] == rebuilt["text"]
    assert json.loads(rebuilt["text"])["active_nodes"][0]["value"] == 7
    _, dirty, _, second = session(
        ("patch", {"document": "d", "record": "a", "fields": {"n": 9}}),
        ("why_dirty", {"name": "total"}), ("recompute_dirty", {}), capture,
    )
    assert dirty["dirty"]
    current, diff, why = session(
        ("check_current", ident),
        ("diff_locks", {"before": first["id"], "after": second["id"]}),
        ("why", {"id": second["id"], "before": first["id"], "name": "total"}),
    )
    assert not current["current"] and current["diff"] == diff
    assert why["path"][0]["field"] == "n"
    errors = session(
        ("capture_context", {"path": "PRIVATE-MARKER"}),
        ("verify_lock", {"id": "../PRIVATE-MARKER"}),
        ("rebuild_lock", dict(ident, scope="full")),
        ("replay_lock", dict(ident, limit=9999999)),
        ("verify_lock", {"id": summary["id"]}),
        ("capture_context", {"keys": None}),
        ("capture_context", {"keys": [dict(key, path="PRIVATE-MARKER")]}),
        ("capture_context", {"scope": None}),
    )
    assert all(e["isError"] for e in errors)
    assert "PRIVATE-MARKER" not in str(errors)
    assert "unsupported" in str(errors[2])


def test_the_plugin_downloads_its_programs_one_time(tmp_path):
    if sys.platform == "win32":
        pytest.skip("the plugin needs a POSIX shell")
    version = json.loads((PLUGIN / ".claude-plugin/plugin.json").read_text())["version"]
    release = tmp_path / "release" / f"v{version}"
    release.mkdir(parents=True)
    for name in ("elench", "elench-mcp"):
        (tmp_path / name).write_text(f'#!/bin/sh\necho "{name} $*"\n')
        (tmp_path / name).chmod(0o755)
    for target in ("macos-arm64", "macos-x86_64", "linux-arm64", "linux-x86_64"):
        with tarfile.open(release / f"elench-{target}.tar.gz", "w:gz") as archive:
            for name in ("elench", "elench-mcp"):
                archive.add(tmp_path / name, name)
    project = tmp_path / "project"
    project.mkdir()
    command = json.loads((PLUGIN / ".mcp.json").read_text())["mcpServers"]["elench"]
    # Codex does not replace the variable, and its cache has the plugin.
    codex = tmp_path / "codex"
    (codex / "plugins/cache/elench/elench").mkdir(parents=True)
    (codex / "plugins/cache/elench/elench" / version).symlink_to(PLUGIN)

    def start(url, data, **more):
        env = {"PATH": "/usr/bin:/bin", "HOME": str(tmp_path), "XDG_DATA_HOME": str(tmp_path / data)}
        env |= {"ELENCH_DOWNLOAD_URL": url, **more}
        return subprocess.run([command["command"], *command["args"]], cwd=project, env=env, capture_output=True, text=True)

    good, expected = (tmp_path / "release").as_uri(), "elench-mcp --local --store .elench/local.redb\n"
    assert start(good, "a", CLAUDE_PLUGIN_ROOT=str(PLUGIN)).stdout == expected
    # The second start downloads nothing.
    assert start("file:///absent", "a", CODEX_HOME=str(codex)).stdout == expected
    assert [path.name for path in (tmp_path / "a/elench").iterdir()] == [version]
    assert (project / ".elench/.gitignore").read_text() == "*\n"
    # A subfolder uses the memory of its repository, and a different folder has its own.
    script = ["sh", str(PLUGIN / "scripts/run.sh"), "elench-mcp"]
    for folder, root in (("repo/a/b", "repo"), ("other/a", "other/a")):
        (tmp_path / folder).mkdir(parents=True)
        (tmp_path / "repo/.git").mkdir(exist_ok=True)
        env = {"PATH": "/usr/bin:/bin", "HOME": str(tmp_path), "XDG_DATA_HOME": str(tmp_path / "a")}
        subprocess.run(script, cwd=tmp_path / folder, env=env, check=True)
        found = [path.parent for path in (tmp_path / folder.split("/")[0]).rglob(".elench")]
        assert found == [tmp_path / root]
    failed = start("file:///absent", "b", CODEX_HOME=str(codex))
    assert (failed.returncode, failed.stdout) == (1, "")
    assert "cargo install" in failed.stderr


def test_a_plugin_hook_downloads_nothing_and_never_fails(tmp_path):
    hooks = json.loads((PLUGIN / "hooks/hooks.json").read_text())["hooks"]
    assert set(hooks) == {"SessionStart", "UserPromptSubmit", "PostToolUse", "PostToolUseFailure", "Stop"}
    (tmp_path / "repo/.git").mkdir(parents=True)
    (tmp_path / "repo/a").mkdir()
    env = {"PATH": "/usr/bin:/bin", "HOME": str(tmp_path), "XDG_DATA_HOME": str(tmp_path / "data")}
    env |= {"CLAUDE_PLUGIN_ROOT": str(PLUGIN), "ELENCH_DOWNLOAD_URL": "file:///absent"}

    def run_hook(event):
        entry, = hooks[event]
        command = entry["hooks"][0]["command"]
        done = subprocess.run(["sh", "-c", command], cwd=tmp_path / "repo/a", env=env, input="{}", capture_output=True, text=True)
        assert (done.returncode, done.stderr) == (0, "")
        return done.stdout

    rule = (PLUGIN / "rules/AGENTS.md").read_text()
    assert run_hook("SessionStart") == rule and run_hook("Stop") == ""
    version = json.loads((PLUGIN / ".claude-plugin/plugin.json").read_text())["version"]
    program = tmp_path / "data/elench" / version / "elench"
    program.parent.mkdir(parents=True)
    # An old program does not know the hook. Its exit code 2 must not stop the agent.
    program.write_text("#!/bin/sh\necho \"$(basename \"$PWD\") $*\"\nexit 2\n")
    program.chmod(0o755)
    assert run_hook("SessionStart") == rule + "repo hook --store .elench/local.redb\n"
    assert run_hook("PostToolUse") == "repo hook --store .elench/local.redb\n"
