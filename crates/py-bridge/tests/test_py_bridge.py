"""Tests of the Python binding. They use mock oracles and make no network call, but the
two `live` tests at the end call the real APIs when their variable is set."""

import gc
import os
import pathlib
import threading

import pytest

import elench

PARIS = "The office is in Paris."
BERLIN = "The office moved to Berlin."
PLAN = "Book a train to Paris for the team."
PLAN_NEW = "Book a train to Berlin for the team."
QUESTION = "Where is the office?"
CITE = "Cite the source."

TABLES = {
    "edges": [[BERLIN, PARIS, "supersedes"]],
    "rewrites": [[PLAN, PLAN_NEW]],
}


def store(tmp_path):
    return str(tmp_path / "elench.redb")


@pytest.fixture
def engine(tmp_path):
    return elench.Engine.with_mocks(store(tmp_path), TABLES)


def texts(lock):
    return sorted(node["text"] for node in lock["active_nodes"])


def stale_plan(engine):
    """Paris is superseded by Berlin, so the plan that depends on Paris is dirty."""
    paris = engine.ingest_fact(PARIS, "user", 1, 1)
    plan = engine.add_derived(PLAN, [paris["id"]], 2, 2)
    berlin = engine.ingest_fact(BERLIN, "user", 3, 3)
    return paris, plan, berlin


def test_ingest_dirty_recompute_lock_rollback(engine):
    paris, plan, berlin = stale_plan(engine)

    assert (paris["generation"], plan["generation"], berlin["generation"]) == (1, 2, 3)
    assert berlin["edges"] == [
        {"from": berlin["id"], "to": paris["id"], "kind": "supersedes"}
    ]
    assert berlin["dirtied"] == [plan["id"]]
    assert engine.graph_stats() == {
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
    lock = engine.build_context_lock("state", QUESTION)
    assert lock["generation"] == 3
    assert texts(lock) == [BERLIN]
    assert lock["active_nodes"][0]["replaces"] == [{"id": paris["id"], "kind": "fact", "text": PARIS, "timestamp": 1}]
    assert engine.build_context_lock("state", QUESTION, history_depth=0)["active_nodes"][0]["replaces"] == []

    report = engine.recompute_dirty(4)
    assert report["generation"] == 4
    assert report["kept"] == [] and report["unchanged"] == []
    assert [pair["old"] for pair in report["replaced"]] == [plan["id"]]
    assert engine.graph_stats()["derived"] == 2

    # The new plan comes with the fact that it depends on.
    lock = engine.build_context_lock("state", "train for the team")
    assert all(set(node) == {"id", "kind", "text", "timestamp", "replaces"} for node in lock["active_nodes"])
    assert texts(lock) == [PLAN_NEW, BERLIN]
    kinds = {node["text"]: node["kind"] for node in lock["active_nodes"]}
    assert kinds == {PLAN_NEW: "derived", BERLIN: "fact"}
    assert report["replaced"][0]["new"] in [node["id"] for node in lock["active_nodes"]]

    assert engine.rollback(2) is None
    assert engine.head_generation() == 2
    stats = engine.graph_stats()
    assert (stats["nodes"], stats["dirty"], stats["superseded"]) == (2, 0, 0)
    assert texts(engine.build_context_lock("state", "train for the team")) == [
        PLAN,
        PARIS,
    ]

    # History stays: the next generation gets a new number.
    assert engine.add_rule(CITE, 4, 9)["generation"] == 5


def test_early_cutoff_keeps_the_id(tmp_path):
    tables = dict(TABLES, equivalences=[[PLAN, PLAN_NEW, 0.9]])
    engine = elench.Engine.with_mocks(store(tmp_path), tables)
    _, plan, _ = stale_plan(engine)

    report = engine.recompute_dirty(4)

    assert report["kept"] == [plan["id"]]
    assert report["replaced"] == []
    assert report["unsourced_numbers"] == []
    assert engine.graph_stats()["dirty"] == 0


def test_a_rebuild_of_named_conclusions(tmp_path):
    engine = elench.Engine.with_mocks(store(tmp_path), TABLES)
    paris, plan, _ = stale_plan(engine)

    assert engine.recompute_dirty(4, ids=[])["generation"] is None
    for bad in (paris["id"], "0" * 64, "xyz"):
        with pytest.raises((ValueError, RuntimeError)):
            engine.recompute_dirty(4, ids=[plan["id"], bad])
    assert engine.graph_stats()["dirty"] == 1
    report = engine.recompute_dirty(4, [plan["id"]])
    assert [pair["old"] for pair in report["replaced"]] == [plan["id"]]
    assert engine.recompute_dirty(5, None)["generation"] is None


def test_mocks_without_tables(tmp_path):
    engine = elench.Engine.with_mocks(store(tmp_path))

    assert engine.head_generation() is None
    assert engine.ingest_fact(PARIS, "user", 1, 1, trust=0.5)["generation"] == 1
    assert engine.recompute_dirty(2)["generation"] is None
    assert repr(engine).startswith("Engine(store=")


def test_a_contradiction_is_in_the_lock(tmp_path):
    rome = "The office is in Rome."
    tables = {"edges": [[rome, PARIS, "contradicts"]]}
    engine = elench.Engine.with_mocks(store(tmp_path), tables)
    paris = engine.ingest_fact(PARIS, "user", 1, 1, trust=0.9)
    other = engine.ingest_fact(rome, "web", 2, 2, trust=0.4)

    lock = engine.build_context_lock("state", QUESTION)

    assert texts(lock) == [PARIS]
    assert lock["dropped_conflicts"] == [{"kept": paris["id"], "dropped": other["id"]}]


def test_max_tokens_is_a_hard_limit(tmp_path):
    tables = {"routes": [[CITE, 0.9], ["Use metric units.", 0.6]]}
    engine = elench.Engine.with_mocks(store(tmp_path), tables)
    engine.add_rule(CITE, 5, 1)
    engine.add_rule("Use metric units.", 5, 2)

    assert len(engine.build_context_lock("state", "query")["active_nodes"]) == 2
    lock = engine.build_context_lock("state", "query", max_tokens=6)
    assert texts(lock) == [CITE]


def test_recency_needs_the_time(tmp_path):
    engine = elench.Engine.with_mocks(
        store(tmp_path), thresholds={"recency_half_life": 100}
    )
    engine.ingest_fact(PARIS, "user", 1, 1)

    with pytest.raises(ValueError, match="now"):
        engine.build_context_lock("state", QUESTION)
    assert texts(engine.build_context_lock("state", QUESTION, now=50)) == [PARIS]


def test_an_unknown_config_key_is_a_value_error(tmp_path):
    with pytest.raises(ValueError, match="tables"):
        elench.Engine.with_mocks(store(tmp_path), {"edgez": []})
    with pytest.raises(ValueError, match="thresholds"):
        elench.Engine.with_mocks(store(tmp_path), thresholds={"cutoff": 0.5})
    with pytest.raises(ValueError, match="not an edge class"):
        elench.Engine.with_mocks(store(tmp_path), {"edges": [["a", "b", "likes"]]})


def test_a_bad_node_id_is_an_error(engine):
    with pytest.raises(ValueError, match="not a node id"):
        engine.add_derived(PLAN, ["abc"], 1, 1)
    with pytest.raises(RuntimeError, match="not in the graph"):
        engine.add_derived(PLAN, ["ab" * 32], 1, 1)
    assert engine.head_generation() is None


def http_engine(tmp_path, jev=None, llm=None, cache=None):
    jev = {"api_key": "sk-secret-jev", **(jev or {})}
    llm = {
        "api_key": "sk-secret-llm",
        "model_id": "llama3:latest",
        "base_url": "http://localhost:1/v1",
        **(llm or {}),
    }
    return elench.Engine.with_http(store(tmp_path), jev, llm, None, cache)


def test_an_http_engine_is_made_with_no_network_call(tmp_path):
    engine = http_engine(tmp_path)

    assert "secret" not in repr(engine)
    assert "jev-1.16.0" in repr(engine) and "llama3:latest" in repr(engine)
    assert engine.head_generation() is None
    # A rule and a rollback use no oracle.
    assert engine.add_rule(CITE, 4, 1)["generation"] == 1
    assert engine.graph_stats()["rules"] == 1


def test_a_jev_alias_is_rejected_and_a_dated_llm_id_is_not(tmp_path):
    with pytest.raises(ValueError, match="jev-latest"):
        http_engine(tmp_path, jev={"model_id": "jev-latest"})

    engine = http_engine(tmp_path, llm={"model_id": "gemini-2.5-pro-preview-06-05"})
    assert "gemini-2.5-pro-preview-06-05" in repr(engine)


def test_a_config_error_does_not_show_the_key(tmp_path):
    with pytest.raises(ValueError) as error:
        http_engine(tmp_path, jev={"temperature": 1})
    assert "jev_config" in str(error.value)
    assert "secret" not in str(error.value)

    with pytest.raises(ValueError) as error:
        elench.Engine.with_http(store(tmp_path), {"api_key": "sk-secret-jev"}, {})
    assert "llm_config" in str(error.value)
    assert "secret" not in str(error.value)


def rule_engine(tmp_path):
    """A task run is good only if the playbook has the cite rule."""
    tables = {"task_answers": [[CITE, "good"]]}
    engine = elench.Engine.with_mocks(store(tmp_path), tables)
    rule = engine.add_rule(CITE, 4, 1)
    return engine, rule


def test_evolve_calls_the_python_evaluator(tmp_path):
    engine, rule = rule_engine(tmp_path)
    seen = []

    def evaluator(answer, steps):
        seen.append((answer, steps))
        return 1.0 if answer == "good" else 0.0

    report = engine.evolve_rules_step("What is the capital?", "Give it.", evaluator, 2)

    assert report["v_pre"] == 1.0
    assert report["probe"] == {"rules": [rule["id"]], "v_sub": 0.0, "reward": 1.0}
    assert report["outcome"] == {"status": "no_edit"}
    assert report["edits"] == []
    assert report["generation"] == 2
    assert "Task: What is the capital?" in report["evidence"]
    # One run with the rule and one run without it. The task is solved, so it gets
    # no sample run.
    assert [answer for answer, _ in seen] == ["good", "mock answer"]
    assert seen[0][1] == ["mock step"]


def test_an_accepted_edit_is_in_the_report(tmp_path):
    tables = {
        "task_answers": [[CITE, "good"]],
        "edits": [{"op": "add", "text": CITE}],
    }
    engine = elench.Engine.with_mocks(store(tmp_path), tables)

    report = engine.evolve_rules_step(
        "query", "goal", lambda answer, steps: float(answer == "good"), 1
    )

    assert report["probe"] is None
    assert report["edits"] == [{"op": "add", "text": CITE}]
    assert report["outcome"] == {"status": "accepted", "v_post": 1.0}
    assert report["tries"] == 1
    assert engine.graph_stats()["rules"] == 1


def test_a_retire_edit_takes_the_rule_out_of_the_context(tmp_path):
    guess_text = "Guess when you are not sure."
    # A rule id is made from the text only, so a second store gives the same id.
    guess = elench.Engine.with_mocks(str(tmp_path / "ids.redb")).add_rule(guess_text, 4, 1)["id"]
    tables = {
        "task_answers": [[guess_text, "bad"]],
        "edits": [{"op": "retire", "rule": guess}],
    }
    engine = elench.Engine.with_mocks(store(tmp_path), tables)
    assert engine.add_rule(guess_text, 4, 1)["id"] == guess

    report = engine.evolve_rules_step(
        "query", "goal", lambda answer, steps: float(answer != "bad"), 2
    )

    assert report["edits"] == [{"op": "retire", "rule": guess}]
    assert report["outcome"] == {"status": "accepted", "v_post": 1.0}
    stats = engine.graph_stats()
    assert (stats["rules"], stats["retired"]) == (1, 1)
    assert engine.build_context_lock("state", "query")["active_nodes"] == []


def test_run_task_gives_the_answer_for_the_served_context(tmp_path):
    tables = {"task_answers": [[CITE, "with the rule"], [PARIS, "with the fact"]]}
    engine = elench.Engine.with_mocks(store(tmp_path), tables)
    engine.ingest_fact(PARIS, "user", 1, 1)

    run = engine.run_task(QUESTION)
    assert (run["answer"], run["steps"]) == ("with the fact", ["mock step"])
    assert texts(run["lock"]) == [PARIS]

    engine.add_rule(CITE, 4, 2)
    assert engine.run_task(QUESTION)["answer"] == "with the rule"
    assert engine.head_generation() == 2


def test_rules_lists_the_active_playbook_with_its_values(tmp_path):
    engine, rule = rule_engine(tmp_path)
    assert engine.rules() == [
        {"id": rule["id"], "text": CITE, "trials": 0, "mean": 0.5, "lcb": 0.5, "token_cost": 4}
    ]

    engine.evolve_rules_step("query", "goal", lambda answer, steps: float(answer == "good"), 2)
    after = engine.rules()[0]
    assert (after["trials"], after["mean"]) == (1, 1.0)
    assert after["lcb"] < after["mean"]


def test_the_gate_and_the_probe_can_be_off(tmp_path):
    tables = {"edits": [{"op": "add", "text": CITE}]}
    thresholds = {"gate_edits": False, "probe_rules": False}
    engine = elench.Engine.with_mocks(store(tmp_path), tables, thresholds)

    report = engine.evolve_rules_step("query", "goal", lambda answer, steps: 0.0, 1)
    assert report["outcome"] == {"status": "ungated"}
    assert report["probe"] is None
    assert [rule["text"] for rule in engine.rules()] == [CITE]


def test_an_exception_in_the_evaluator_comes_back_and_changes_nothing(tmp_path):
    engine, _ = rule_engine(tmp_path)
    before = engine.graph_stats()

    def evaluator(answer, steps):
        raise KeyError("no gold answer")

    with pytest.raises(KeyError, match="no gold answer"):
        engine.evolve_rules_step("query", "goal", evaluator, 2)
    assert engine.graph_stats() == before

    with pytest.raises(RuntimeError, match="not in"):
        engine.evolve_rules_step("query", "goal", lambda answer, steps: 7.0, 2)
    assert engine.graph_stats() == before


def test_an_evaluator_that_calls_its_engine_is_an_error_not_a_hang(tmp_path):
    engine, _ = rule_engine(tmp_path)

    def evaluator(answer, steps):
        engine.head_generation()
        return 1.0

    with pytest.raises(RuntimeError, match="in use by this thread"):
        engine.evolve_rules_step("query", "goal", evaluator, 2)
    assert engine.head_generation() == 1


def test_two_threads_use_one_engine(tmp_path):
    engine = elench.Engine.with_mocks(store(tmp_path))
    errors = []

    def work(name):
        try:
            for index in range(10):
                engine.ingest_fact(f"{name} fact {index}", name, index, index)
        except Exception as error:  # noqa: BLE001
            errors.append(error)

    threads = [threading.Thread(target=work, args=(name,)) for name in ("a", "b")]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join(timeout=30)

    assert errors == []
    assert not any(thread.is_alive() for thread in threads)
    assert engine.graph_stats()["facts"] == 20
    assert engine.head_generation() == 20


def test_a_thread_that_waits_for_the_engine_does_not_hold_the_gil(tmp_path):
    engine, _ = rule_engine(tmp_path)
    in_evaluator = threading.Event()
    release = threading.Event()

    def evaluator(answer, steps):
        in_evaluator.set()
        release.wait(timeout=20)
        return 1.0

    first = threading.Thread(
        target=engine.evolve_rules_step, args=("query", "goal", evaluator, 2)
    )
    first.start()
    assert in_evaluator.wait(timeout=20)

    # The engine is in use, so this call waits. If it waited with the GIL, the lines
    # after it could not run.
    second = threading.Thread(target=engine.head_generation)
    second.start()
    second.join(timeout=0.3)
    assert second.is_alive()

    release.set()
    first.join(timeout=20)
    second.join(timeout=20)
    assert not first.is_alive() and not second.is_alive()
    assert engine.head_generation() == 2


def test_the_data_stays_after_the_engine_is_opened_again(tmp_path):
    engine = elench.Engine.with_mocks(store(tmp_path), TABLES)
    stale_plan(engine)
    del engine
    gc.collect()

    engine = elench.Engine.with_mocks(store(tmp_path), TABLES)
    assert engine.head_generation() == 3
    assert engine.graph_stats()["dirty"] == 1


def test_a_second_engine_on_an_open_store_is_an_error(tmp_path):
    first = elench.Engine.with_mocks(store(tmp_path))
    with pytest.raises(RuntimeError):
        elench.Engine.with_mocks(store(tmp_path))
    assert first.head_generation() is None


def test_close_frees_the_store_and_a_later_call_is_an_error(tmp_path):
    first = elench.Engine.with_mocks(store(tmp_path), TABLES)
    first.ingest_fact(PARIS, "user", 1, 1)
    first.close()
    first.close()
    for call in (first.graph_stats, first.cache_stats, first.head_generation):
        with pytest.raises(RuntimeError, match="closed"):
            call()

    # `first` is still an object, but it holds no store: no `gc.collect()` here.
    with elench.Engine.with_mocks(store(tmp_path), TABLES) as second:
        assert second.graph_stats()["facts"] == 1
    with pytest.raises(RuntimeError, match="closed"):
        second.head_generation()

    # An HTTP engine: its oracles hold the store of the answers too.
    with http_engine(tmp_path):
        pass
    http_engine(tmp_path).close()


@pytest.mark.parametrize(
    "thresholds",
    [
        {"edge_threshold": 1.5},
        {"contradicts_threshold": 1.5},
        {"conflict_threshold": -0.1},
        {"supersedes_min": 2},
        {"ucb_beta": -1},
        {"recency_half_life": 0},
        {"ema_alpha": 0},
        {"ema_alpha": 1.5},
        {"rollout_branches": 0},
    ],
)
def test_a_threshold_out_of_its_range_is_a_value_error(tmp_path, thresholds):
    with pytest.raises(ValueError, match=next(iter(thresholds))):
        elench.Engine.with_mocks(store(tmp_path), None, thresholds)
    # The store was not opened, so a correct engine can use the path.
    elench.Engine.with_mocks(store(tmp_path), None, {"ucb_beta": 0, "ema_alpha": 1, "ingest_top_k": 0})


def test_a_concurrency_limit_of_zero_is_a_value_error(tmp_path):
    for config in ("jev", "llm"):
        with pytest.raises(ValueError, match="max_concurrency"):
            http_engine(tmp_path, **{config: {"max_concurrency": 0}})
        with pytest.raises(ValueError, match="requests_per_second"):
            http_engine(tmp_path, **{config: {"requests_per_second": 0}})


def test_cache_stats_are_zero_for_mock_oracles(tmp_path):
    # Only the HTTP oracles use the API cache.
    engine = elench.Engine.with_mocks(store(tmp_path), TABLES)
    stale_plan(engine)
    assert engine.cache_stats() == {"hits": 0, "misses": 0}


def test_a_batch_is_one_generation_with_the_edges_of_single_ingests(tmp_path):
    single = elench.Engine.with_mocks(str(tmp_path / "single.redb"), TABLES)
    paris, plan, berlin = stale_plan(single)

    engine = elench.Engine.with_mocks(store(tmp_path), TABLES)
    first = engine.ingest_batch([{"text": PARIS, "source": "user", "event_time": 1}], 1)
    assert first == {"generation": 1, "facts": [{"id": paris["id"], "edges": [], "dirtied": []}]}
    engine.add_derived(PLAN, [paris["id"]], 2, 2)
    batch = engine.ingest_batch(
        [
            {"text": BERLIN, "source": "user", "event_time": 3, "trust": 1.0},
            {"text": "The cafeteria sells pizza.", "source": "user", "event_time": 4},
        ],
        3,
    )

    assert batch["generation"] == 3
    assert batch["facts"][0] == {
        "id": berlin["id"],
        "edges": berlin["edges"],
        "dirtied": [plan["id"]],
    }
    assert batch["facts"][1]["edges"] == []
    assert engine.graph_stats()["facts"] == 3

    assert engine.ingest_batch([], 4) == {"generation": None, "facts": []}
    with pytest.raises(ValueError, match="facts"):
        engine.ingest_batch([{"text": "x", "source": "user", "time": 1}], 4)
    # An error in the batch adds no fact of the batch.
    again = {"text": PARIS, "source": "user", "event_time": 1}
    with pytest.raises(RuntimeError):
        engine.ingest_batch([{"text": "New.", "source": "user", "event_time": 9}, again], 4)
    assert engine.graph_stats()["facts"] == 3


def test_a_fact_with_relate_false_gets_no_edge(tmp_path):
    engine = elench.Engine.with_mocks(store(tmp_path), TABLES)
    paris = engine.ingest_fact(PARIS, "user", 1, 1)
    berlin = engine.ingest_fact(BERLIN, "user", 3, 2, relate=False)
    assert berlin["edges"] == [] and berlin["generation"] == 2
    assert engine.graph_stats()["superseded"] == 0

    other = elench.Engine.with_mocks(str(tmp_path / "other.redb"), TABLES)
    batch = other.ingest_batch(
        [
            {"text": PARIS, "source": "user", "event_time": 1},
            {"text": BERLIN, "source": "user", "event_time": 3, "relate": False},
        ],
        1,
    )
    assert [fact["edges"] for fact in batch["facts"]] == [[], []]
    assert batch["facts"][0]["id"] == paris["id"]


def test_a_bad_system_2_configuration_is_a_value_error(tmp_path):
    with pytest.raises(ValueError, match="extra_body"):
        http_engine(tmp_path, llm={"extra_body": {"temperature": 0.5}})
    with pytest.raises(ValueError, match="model id"):
        http_engine(tmp_path, llm={"model_id": " "})


def test_prune_rules_retires_a_rule_that_does_not_help(tmp_path):
    engine, rule = rule_engine(tmp_path)
    # A rule with no trial stays.
    assert engine.prune_rules(5, 1, 2) == {"retired": [], "generation": None}

    # Each run is bad with the rule and without it: the reward is the neutral 0.5,
    # which is no evidence against the rule.
    engine.evolve_rules_step("query", "goal", lambda answer, steps: 0.0, 2)
    assert engine.prune_rules(5, 1, 3) == {"retired": [], "generation": None}

    # The run with the rule is bad and the run without it is good: the rule does harm.
    engine.evolve_rules_step("query", "goal", lambda answer, steps: float(answer != "good"), 4)
    assert engine.prune_rules(5, 1, 5) == {"retired": [rule["id"]], "generation": 4}
    assert engine.graph_stats()["retired"] == 1


def test_an_api_cache_is_one_file_for_many_engines(tmp_path):
    cache = elench.ApiCache(str(tmp_path / "api_cache.redb"))
    assert cache.stats() == {"hits": 0, "misses": 0}
    assert "api_cache.redb" in repr(cache)

    # Two engines with different stores use the same cache. No call is made here.
    first = http_engine(tmp_path, cache=cache)
    second = elench.Engine.with_http(
        str(tmp_path / "second.redb"),
        {"api_key": "sk-secret-jev"},
        {"api_key": "sk-secret-llm", "model_id": "llama3:latest"},
        None,
        cache,
    )
    assert first.cache_stats() == second.cache_stats() == cache.stats()

    # A file can be open one time only.
    with pytest.raises(RuntimeError):
        elench.ApiCache(str(tmp_path / "api_cache.redb"))
    with pytest.raises(TypeError):
        http_engine(tmp_path / "x", cache="api_cache.redb")


def test_a_closed_api_cache_frees_its_file_when_its_engines_are_closed(tmp_path):
    path = str(tmp_path / "api_cache.redb")
    with elench.ApiCache(path) as cache:
        engine = http_engine(tmp_path, cache=cache)
    cache.close()
    with pytest.raises(RuntimeError, match="closed"):
        cache.stats()
    with pytest.raises(RuntimeError, match="closed"):
        http_engine(tmp_path / "x", cache=cache)

    # The engine holds the file until it is closed too.
    assert engine.cache_stats() == {"hits": 0, "misses": 0}
    with pytest.raises(RuntimeError):
        elench.ApiCache(path)
    engine.close()
    assert elench.ApiCache(path).stats() == {"hits": 0, "misses": 0}


def test_a_number_that_is_not_json_is_a_value_error(tmp_path):
    for bad in (float("nan"), float("inf")):
        with pytest.raises(ValueError, match="JSON compliant"):
            elench.Engine.with_mocks(store(tmp_path), None, {"ucb_beta": bad})
        with pytest.raises(ValueError, match="JSON compliant"):
            elench.Engine.with_mocks(store(tmp_path), {"equivalences": [["a", "b", bad]]})


def env_key(name):
    key = os.environ.get(name)
    if key:
        return key
    env_file = pathlib.Path(__file__).parents[3] / ".env"
    for line in env_file.read_text().splitlines():
        if line.strip().startswith(name + "="):
            return line.split("=", 1)[1].strip().strip("\"'")
    raise RuntimeError("no " + name)


@pytest.mark.skipif(
    not os.environ.get("ELENCH_LIVE_JEV"),
    reason="calls the real Jev API: set ELENCH_LIVE_JEV=1",
)
def test_live_jev_from_python(tmp_path):
    """Three small paid Jev requests, in three engine calls on one HTTP client."""
    engine = http_engine(tmp_path, jev={"api_key": env_key("TYPESAFE_API_KEY")})
    kinds = {"supports", "contradicts", "supersedes"}

    engine.ingest_fact("The office is in Paris.", "user", 1, 1)
    berlin = engine.ingest_fact("The office moved to Berlin in 2026.", "user", 2, 2)
    assert len(berlin["edges"]) <= 1
    assert all(edge["kind"] in kinds for edge in berlin["edges"])

    rome = engine.ingest_fact("The cafeteria in Rome sells pizza.", "user", 3, 3)
    assert all(edge["kind"] in kinds for edge in rome["edges"])

    engine.add_rule("Cite the source of each claim.", 6, 4)
    lock = engine.build_context_lock("A user asks a question.", "Where is the office?")
    assert lock["generation"] == 4
    print("edges:", [edge["kind"] for edge in berlin["edges"] + rome["edges"]])
    print("lock:", sorted(node["kind"] for node in lock["active_nodes"]))


@pytest.mark.skipif(
    not os.environ.get("ELENCH_LIVE_LLM"),
    reason="calls the real Jev API and a real System 2 server: set ELENCH_LIVE_LLM=1",
)
def test_live_system_2_from_python(tmp_path):
    """Jev and a System 2 model on OpenRouter: a rebuild and one rule evolution step."""
    engine = http_engine(
        tmp_path,
        jev={"api_key": env_key("TYPESAFE_API_KEY")},
        llm={
            "api_key": env_key("OPEN_ROUTER_API_KEY"),
            "model_id": "qwen/qwen4-35b-a3b",
            "base_url": "https://openrouter.ai/api/v1",
            # Not all providers of this model obey a JSON schema and a seed.
            "extra_body": {"provider": {"require_parameters": True}},
        },
    )

    stale_plan(engine)
    assert engine.graph_stats()["dirty"] == 1, "Jev did not find the supersedes edge"
    report = engine.recompute_dirty(4)
    assert len(report["replaced"] + report["kept"] + report["unchanged"]) == 1
    assert engine.graph_stats()["dirty"] == 0
    lock = engine.build_context_lock("The user plans a trip.", QUESTION)
    print("rebuild:", report)
    print("lock:", texts(lock))

    engine.add_rule("Answer with the name of the city only.", 8, 5)
    step = engine.evolve_rules_step(
        QUESTION,
        "Give the city of the office.",
        lambda answer, steps: 1.0 if "Berlin" in answer else 0.0,
        6,
    )
    assert step["outcome"]["status"] in {"no_edit", "accepted", "not_better", "invalid"}
    print("evolve:", step)
