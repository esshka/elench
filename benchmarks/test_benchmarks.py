"""Offline checks of the benchmark scripts. No test calls the network.

    crates/py-bridge/.venv/bin/pytest benchmarks
"""

import json
import pathlib
import subprocess
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import drm_mini  # noqa: E402
import longmemeval  # noqa: E402
import results  # noqa: E402
import supersedes_rules  # noqa: E402


def fake_transport(answers):
    """A transport that gives the answers in order and keeps each request body."""
    bodies = []

    def post(body):
        bodies.append(body)
        return {
            "choices": [{"message": {"content": answers[len(bodies) - 1]}}],
            "provider": "Fake",
            "usage": {"prompt_tokens": 7, "completion_tokens": 3},
        }

    return post, bodies


def test_an_equal_request_is_read_from_the_cache(tmp_path):
    post, bodies = fake_transport(["first", "second"])
    llm = common.LLM("model-a", "alibaba", tmp_path / "cache.sqlite", post)

    first = llm.chat("system", "user")
    again = llm.chat("system", "user")
    other = llm.chat("system", "a different user text")

    assert (first["text"], first["cached"], first["provider"]) == ("first", False, "Fake")
    # The sums for the usage report: two calls made, one read from the cache.
    # The transport gives no reasoning count and no cost: these sums are not known.
    assert llm.usage["new"] == {"calls": 2, "prompt_tokens": 14, "completion_tokens": 6, "reasoning_tokens": None, "cost": None, "seconds": llm.usage["new"]["seconds"]}
    report = common.usage_report(0, [llm, llm])
    assert (report["llm"]["calls"], report["llm"]["prompt_tokens"], report["llm"]["cost"]) == (6, 42, None)
    assert (llm.usage["cached"]["calls"], llm.usage["cached"]["prompt_tokens"]) == (1, 7)
    # The token limit goes in the request, but not in the cache key: an answer from
    # before the limit is still read.
    assert set(bodies[0]) == {"model", "temperature", "seed", "messages", "provider", "max_tokens"}
    no_limit = common.LLM("model-a", "alibaba", tmp_path / "cache.sqlite", post, max_tokens=0)
    assert no_limit.chat("system", "user")["cached"] and len(bodies) == 2

    def cut(body):
        return {"choices": [{"message": {"content": "a part"}, "finish_reason": "length"}]}

    limited = common.LLM("model-a", "alibaba", tmp_path / "cache.sqlite", cut, max_tokens=5)
    for _ in range(2):  # the cut answer is an error each time: it is not stored
        try:
            limited.chat("system", "a long task")
            raise AssertionError("a cut answer must be an error")
        except RuntimeError as error:
            assert "limit of 5 tokens" in str(error)
    none = common.LLM("model-a", "alibaba", tmp_path / "cache.sqlite", post, reasoning="none")
    assert none.extra["reasoning"] == {"effort": "none"} and "reasoning" not in llm.extra
    assert (again["text"], again["cached"]) == ("first", True)
    assert other["text"] == "second"
    assert (llm.hits, llm.misses) == (1, 2)
    assert bodies[0]["provider"] == {
        "order": ["alibaba"],
        "allow_fallbacks": False,
        "require_parameters": True,
    }

    # A different provider is a different request: its answer is not read from the cache.
    post, bodies = fake_transport(["from the other provider"])
    other_provider = common.LLM("model-a", "makora/fp4", tmp_path / "cache.sqlite", post)
    assert other_provider.chat("system", "user")["cached"] is False


def test_a_reply_with_no_text_gets_a_new_request_and_is_not_stored(tmp_path):
    post, bodies = fake_transport(["", "second"])
    llm = common.LLM("model-a", "", tmp_path / "cache.sqlite", post)
    assert llm.chat("system", "user")["text"] == "second" and len(bodies) == 2

    post, bodies = fake_transport([""] * 6)
    llm = common.LLM("model-b", "", tmp_path / "cache.sqlite", post)
    for tries in (3, 6):  # an error each time: nothing is stored
        try:
            llm.chat("system", "user")
            raise AssertionError("a reply with no text must be an error")
        except common.EmptyReply:
            assert len(bodies) == tries


def test_the_judge_uses_the_prompt_of_the_question_type(tmp_path):
    update = common.judge_prompt("knowledge-update", "Q?", "gold", "response")
    assert "some previous information along with an updated answer" in update
    assert update.endswith("Is the model response correct? Answer yes or no only.")
    assert "off-by-one" in common.judge_prompt("temporal-reasoning", "Q?", "gold", "response")
    abstention = common.judge_prompt("multi-session", "Q?", "gold", "response", abstention=True)
    assert "unanswerable question" in abstention

    post, _ = fake_transport(["Yes.", "no"])
    llm = common.LLM("judge", "", tmp_path / "cache.sqlite", post)
    assert common.judge(llm, "multi-session", "Q?", "gold", "a") is True
    assert common.judge(llm, "multi-session", "Q?", "gold", "b") is False


def test_a_longmemeval_date_gives_seconds():
    first = longmemeval.epoch("2023/05/25 (Thu) 20:21")
    assert longmemeval.epoch("2023/05/27 (Sat) 10:20") - first == 38 * 3600 - 60
    assert first == 1685046060


def test_the_facts_are_in_time_order_with_no_fact_two_times_in_a_session(tmp_path):
    item = {
        "haystack_session_ids": ["late", "early"],
        "haystack_dates": ["2023/05/27 (Sat) 10:20", "2023/05/25 (Thu) 20:21"],
        "haystack_sessions": [[{"role": "user", "content": "b"}], [{"role": "user", "content": "a"}]],
    }
    answers = [json.dumps({"facts": ["One.", " One. ", "Two."]}), json.dumps({"facts": ["One."]})]
    post, bodies = fake_transport(answers)
    llm = common.LLM("model", "", tmp_path / "cache.sqlite", post)

    facts = longmemeval.extract(llm, item)

    assert [(fact["text"], fact["source"]) for fact in facts] == [
        ("One.", "early"),
        ("Two.", "early"),
        ("One.", "late"),
    ]
    assert "Session date: 2023/05/25" in bodies[0]["messages"][1]["content"]
    assert bodies[0]["response_format"]["json_schema"]["strict"] is True


def test_the_facts_are_in_groups_of_one_session():
    facts = [{"source": name, "text": text} for name, text in (("a", "1"), ("a", "2"), ("b", "3"), ("a", "4"))]
    groups = longmemeval.sessions(facts)
    assert [[fact["text"] for fact in group] for group in groups] == [["1", "2"], ["3"], ["4"]]
    assert longmemeval.sessions([]) == []


def test_the_memory_text_has_the_facts_by_date_and_then_the_conclusions():
    lock = {
        "active_nodes": [
            {"id": "c", "kind": "derived", "text": "A plan."},
            {"id": "b", "kind": "fact", "text": "New."},
            {"id": "a", "kind": "fact", "text": "Old."},
            {"id": "r", "kind": "rule", "text": "A rule is not memory text."},
        ]
    }
    labels = {"a": "2023/01/01", "b": "2023/02/01"}
    assert common.render(lock, labels) == (
        "Facts:\n- [2023/01/01] Old.\n- [2023/02/01] New.\n\nConclusions:\n- A plan."
    )


def test_the_history_of_a_fact_is_in_its_line_only_on_request():
    old = [
        {"id": "b", "kind": "fact", "text": "In May."},
        {"id": "a", "kind": "fact", "text": "In April."},
        {"id": "x", "kind": "fact", "text": "No date."},
    ]
    lock = {
        "active_nodes": [
            {"id": "c", "kind": "fact", "text": "In June.", "replaces": old},
            {"id": "d", "kind": "derived", "text": "A plan.", "replaces": [{"id": "e", "kind": "derived", "text": "Old plan."}]},
        ]
    }
    labels = {"a": "2023/04/01", "b": "2023/05/01", "c": "2023/06/01"}
    assert common.render(lock, labels) == "Facts:\n- [2023/06/01] In June.\n\nConclusions:\n- A plan."
    assert common.render(lock, labels, history=True) == (
        "Facts:\n- [2023/06/01] In June. (replaces No date.; [2023/04/01]: In April.; [2023/05/01]: In May.)"
        "\n\nConclusions:\n- A plan."
    )


def test_the_drm_mini_file_has_twenty_valid_scenarios():
    scenarios = drm_mini.load(common.ROOT / "drm_mini.jsonl", [])
    assert len(scenarios) == 20
    assert len({scenario["id"] for scenario in scenarios}) == 20
    assert sum(scenario["kind"] == "cosmetic" for scenario in scenarios) == 6
    for scenario in scenarios:
        names = {f"f{number}" for number in range(len(scenario["facts"]))}
        for number, derived in enumerate(scenario["derived"]):
            # A conclusion depends only on a fact or on an earlier conclusion.
            assert derived["depends_on"] and set(derived["depends_on"]) <= names
            names.add(f"d{number}")
        if scenario["kind"] == "cosmetic":
            assert scenario["derived"][1]["depends_on"] == ["d0"]
        for key in ("source_question", "derived_question"):
            assert scenario[key]["question"] and scenario[key]["answer"]
    assert len(drm_mini.load(common.ROOT / "drm_mini.jsonl", ["cosmetic"])) == 6
    assert "Session 2:\n- " + scenarios[0]["update"] in drm_mini.full_context(scenarios[0])


def test_the_table_and_the_rates():
    rows = [{"mode": "full", "accuracy": 0.5, "build s": None}]
    assert common.table(rows, ["mode", "accuracy", "build s"]).splitlines()[2] == "| full | 0.50 | - |"
    assert common.rate(3, 1) == 0.75
    assert common.rate(0, 0) is None
    assert common.mean([1, None, 3]) == 2


def test_the_supersedes_rules_use_the_time_and_the_conflict_score():
    def row(supersedes, contradicts, new_time=2, new="The user has 5 bikes."):
        rest = (1 - supersedes - contradicts) / 2
        return {
            "new": new, "old": "The user has 3 bikes.", "new_time": new_time, "old_time": 1,
            "supersedes": supersedes, "contradicts": contradicts, "supports": rest, "unrelated": rest,
            "label": True, "target": True,
        }  # fmt: skip

    rules = supersedes_rules.RULES
    update = row(0.75, 0.22)
    assert rules["later, supersedes >= 0.70"](update)
    assert not rules["later, supersedes >= 0.85"](update)
    assert rules["later, conflict >= 0.90, supersedes >= 0.50"](update)
    # Two facts of one session have no order in time.
    assert not rules["later, supersedes >= 0.70"](row(0.75, 0.22, new_time=1))
    assert rules["supersedes >= 0.70"](row(0.75, 0.22, new_time=1))
    # The conflict score finds an update that Jev called a contradiction.
    assert rules["later, conflict >= 0.90, supersedes >= 0.30"](row(0.31, 0.68))
    assert not rules["later, supersedes >= 0.60"](row(0.31, 0.68))

    advice = row(0.9, 0.05, new="The assistant recommended a road bike.")
    lines = supersedes_rules.score({"rows": [update, advice | {"label": False, "target": False}]})
    kept = next(line for line in lines if line["rule"] == "later, supersedes >= 0.70")
    assert (kept["edges"], kept["correct"], kept["wrong"]) == (2, 1, 1)
    out = [line for line in lines if line["assistant statements"] == "out"]
    line = next(line for line in out if line["rule"] == "later, supersedes >= 0.70")
    assert (line["edges"], line["precision"], line["update pairs found"]) == (1, 1.0, "1 of 1")


def test_the_pilot_set_has_a_label_for_each_pair_with_a_later_new_fact():
    data = json.loads((common.ROOT / "analysis" / "pilot_v2.json").read_text())
    later = [row for row in data["rows"] if supersedes_rules.later(row)]
    assert later and all(row["label"] in (True, False) for row in later)
    assert sum(row["target"] for row in data["rows"]) + data["targets_not_selected"] == 15


def test_the_distractors_are_fixed_and_start_with_the_group_of_the_scenario():
    scenarios = drm_mini.load(common.ROOT / "drm_mini.jsonl", [])
    pool = drm_mini.load(common.ROOT / "drm_distractors.jsonl", [])
    assert [group["id"] for group in pool] == [scenario["id"] for scenario in scenarios]
    for group in pool:
        assert len(group["facts"]) == 2
        assert set(group["conclusion"]["depends_on"]) <= {"f0", "f1"}

    groups = drm_mini.distractors(scenarios[6], 42, pool)
    assert len(groups) == 14 and groups[0]["id"] == scenarios[6]["id"]
    assert len({group["id"] for group in groups}) == 14
    assert groups == drm_mini.distractors(scenarios[6], 42, pool)
    assert drm_mini.distractors(scenarios[6], 0, pool) == []
    # No distractor has the text of a fact, a conclusion or an update of a scenario.
    texts = {text for group in pool for text in [*group["facts"], group["conclusion"]["text"]]}
    for scenario in scenarios:
        own = {*scenario["facts"], scenario["update"], *(derived["text"] for derived in scenario["derived"])}
        assert not texts & own
    context = drm_mini.full_context(scenarios[6], groups)
    assert groups[3]["facts"][0] in context and groups[3]["conclusion"]["text"] in context


def test_a_missing_edge_scenario_does_not_declare_the_fact_that_changes():
    scenarios = drm_mini.load(common.ROOT / "drm_mini.jsonl", [])
    found = [stored for stored in map(drm_mini.missing_edge, scenarios) if stored]
    # The mode cannot remove the only source of a conclusion: the manifest becomes empty.
    assert [stored["id"] for stored in found] == ["drm-01", "drm-03", "drm-04", "drm-05", "drm-10", "drm-13"]
    assert all(derived["depends_on"] == ["f1"] for stored in found for derived in stored["derived"])
    assert scenarios[0]["derived"][0]["depends_on"] == ["f0", "f1"]


def test_a_statement_of_the_assistant_is_found_by_its_word():
    assert common.about_assistant("The assistant recommended a road bike.")
    assert common.about_assistant("The user corrected the assistant about the price.")
    assert not common.about_assistant("The user has an assistance dog and three bikes.")


def test_the_engine_has_the_wording_that_the_owner_probe_selected():
    import owner_probe
    import wording_probe

    source = (common.ROOT.parent / "crates/runtime/src/jev.rs").read_text()
    for text in owner_probe.CHOICES["named"].values():
        assert json.dumps(text) in source
    # The probes keep the wording of the prompt set `prompts-3` as `engine`.
    assert json.dumps(wording_probe.ENGINE["supersedes"]) not in source
    assert wording_probe.is_update({"supersedes": 0.55, "contradicts": 0.4})
    assert not wording_probe.is_update({"supersedes": 0.45, "contradicts": 0.5})
    assert not wording_probe.is_update({"supersedes": 0.7, "contradicts": 0.1})
    rows = wording_probe.pairs()
    assert sum(row["set"] == "drm" for row in rows) == 20
    assert sum(row["set"] == "drm distractor" for row in rows) == 60


def test_the_newer_fact_rule_changes_the_dropped_fact_only_for_two_dated_facts():
    import contradicts_rules as rules

    def row(new_time, old_time, dropped, label, kind="fact"):
        return {
            "store": "s",
            "from": {"id": "new", "kind": "fact", "time": new_time, "text": "The user moved."},
            "to": {"id": "old", "kind": kind, "time": old_time, "text": "The user lives in Rome."},
            "contradicts": 0.65,
            "dropped": dropped,
            "label": label,
            "dropped_has_answer": True,
        }

    now, always = rules.KEEP_RULES
    update = row(2, 1, "new", rules.UPDATE)
    assert rules.drops(update, now) == "new" and rules.drops(update, always) == "old"
    assert not rules.is_good_drop(update, "new") and rules.is_good_drop(update, "old")
    # No order: two facts of one time, or a fact and a conclusion.
    assert rules.drops(row(1, 1, "new", rules.FALSE), always) == "new"
    assert rules.drops(row(2, 1, "new", rules.FALSE, kind="derived"), always) == "new"
    assert rules.drops(row(2, 1, None, rules.FALSE), always) is None

    lines = rules.score([update])
    engine = next(line for line in lines if "0.50" in line["edge rule"] and line["kept fact"].startswith("weight"))
    assert (engine["edges"], engine["bad drops"], engine["bad drops with the answer"]) == (1, 1, 1)
    strict = next(line for line in lines if line["edge rule"] == "contradicts >= 0.70")
    assert strict["edges"] == 0


def test_the_probe_uses_the_edge_rule_of_the_engine_for_the_choice():
    import noul_probe

    def edge(supersedes, contradicts, same_time=False, old_kind="fact"):
        answer = {"supersedes": supersedes, "contradicts": contradicts, "supports": 0.0}
        answer["unrelated"] = 1 - supersedes - contradicts
        return noul_probe.choice_edge({"same_time": same_time, "old_kind": old_kind}, answer)

    assert edge(0.55, 0.40) and not edge(0.45, 0.50) and not edge(0.74, 0.10)
    # A strong conflict gives no edge with no order, or to a conclusion.
    assert not edge(0.55, 0.40, same_time=True) and not edge(0.55, 0.40, old_kind="derived")
    assert edge(0.10, 0.80, same_time=True) and not edge(0.10, 0.79)
    both = noul_probe.GRID["2-Noul, the two >= 0.70"]
    assert both({"same_target": 0.7, "incompatible": 0.9}) and not both({"same_target": 0.69, "incompatible": 0.9})


def test_the_summary_has_one_line_for_each_mode_and_budget():
    def row(mode, top_k, correct, answer_facts=1, **more):
        base = {"mode": mode, "top_k": top_k, "correct": correct, "context_tokens": 10, "prompt_tokens": 20}
        return {**base, "answer_seconds": 1.0, "answer_facts_in_context": answer_facts, **more}

    rows = [
        row("elench", 10, True),
        row("elench", 5, False, answer_facts=0),
        row("rag", 5, True),
        row("full", None, True),
        {"mode": "rag", "top_k": 5, "error": "no answer"},
    ]
    lines = longmemeval.summary(rows)
    assert [(line["mode"], line["top-k"]) for line in lines] == [("full", None), ("rag", 5), ("elench", 5), ("elench", 10)]
    rag, small = lines[1], lines[2]
    assert (rag["items"], rag["errors"], rag["accuracy"]) == (1, 1, 1.0)
    assert (small["accuracy"], small["answer fact in context"]) == (0.0, 0)
    assert lines[0]["answer fact in context"] is None


def test_the_race_split_is_stable_and_has_no_question_two_times():
    import race_qa

    rows = {
        f"q{number}": {"id": f"q{number}", "folder_name": "large" if number % 4 else "small", "question": f"Question {number}?"}
        for number in range(400)
    }
    split = race_qa.make_split(rows)
    assert {name: len(ids) for name, ids in split.items()} == race_qa.SIZES
    ids = [qid for part in split.values() for qid in part]
    assert len(set(ids)) == len(ids)
    assert split == race_qa.make_split(rows)
    # Each folder has about its part: one quarter of the questions are in `small`.
    assert sum(rows[qid]["folder_name"] == "small" for qid in split["test"]) == 25


def test_the_exact_match_is_the_rule_of_the_race_code():
    import race_qa

    assert race_qa.exact_match("The Na+/Ca2+ exchanger.", ["Na(+)/Ca(2+) exchanger", "NCX"])
    assert race_qa.exact_match("an  MCT8", ["MCT8"])
    assert not race_qa.exact_match("Arginine vasopressin (AVP)", ["Arginine vasopressin", "AVP"])
    assert not race_qa.exact_match("", ["AVP"])


def test_each_race_arm_has_thresholds_that_the_engine_accepts(tmp_path):
    import elench
    import race_qa

    assert race_qa.ARMS["no-rules"] is None
    for arm, thresholds in race_qa.ARMS.items():
        config = dict(race_qa.THRESHOLDS, **(thresholds or {}))
        elench.Engine.with_mocks(str(tmp_path / f"{arm}.redb"), None, config).close()


def test_a_race_training_step_gives_the_golden_answers_to_the_curator_only(tmp_path):
    import elench
    import race_qa

    rows = {"q": {"question": "Which gene?", "golden_answers": ["MCT8", "SLC16A2"]}}
    tables = {"task_answers": [["", "the MCT8"]], "edits": [{"op": "add", "text": "Give the gene symbol."}]}
    with elench.Engine.with_mocks(str(tmp_path / "s.redb"), tables, race_qa.THRESHOLDS) as engine:
        lines = race_qa.train(engine, rows, ["q"])
        # The mock answer is a golden answer after the normal form, so the task is solved.
        assert (lines[0]["v_pre"], lines[0]["tries"]) == (1.0, 1)
        assert "The correct answer is one of: MCT8; SLC16A2." in lines[0]["evidence"]
        assert race_qa.FORMAT in lines[0]["evidence"]
        # A longer playbook is not kept for a solved task.
        assert lines[0]["outcome"]["status"] == "not_better"
        assert race_qa.playbook(engine) == {"rules": 0, "playbook tokens": 0}


def test_the_race_eval_gives_each_worker_an_engine_and_keeps_the_order(tmp_path):
    import elench
    import race_qa

    rows = {f"q{n}": {"question": f"Which gene {n}?", "golden_answers": ["MCT8"], "snippets": []} for n in range(6)}
    tables = {"task_answers": [["", "the MCT8"]]}
    engines = [elench.Engine.with_mocks(str(tmp_path / f"{n}.redb"), tables, race_qa.THRESHOLDS) for n in range(2)]

    lines = race_qa.evaluate(engines, rows, list(rows))

    assert [line["id"] for line in lines] == list(rows)
    assert all(line["correct"] and line["seconds"] >= 0 and not line["gold_fact"] for line in lines)
    usage = common.usage_report(0, engines=engines)
    assert usage["system2"] == {"calls": 0, "prompt_tokens": 0, "completion_tokens": 0, "reasoning_tokens": 0, "cost": 0.0}


def test_a_result_file_has_the_same_keys_for_each_suite(tmp_path, monkeypatch):
    monkeypatch.setattr(results, "RESULTS", tmp_path)
    arm = results.arm(correct=3, total=4, extra={"only this suite": 1})
    assert set(arm) == {*results.ARM, "extra"} and arm["accuracy"] == 0.75 and arm["lock_ms"] is None
    meta = dict.fromkeys(results.META) | {"suite": "s", "run": "r", "split": "dev"}
    questions = {"ids": ["a", "b"], "arms": {"x": {"correct": [True, False]}}}
    data = {"meta": meta, "arms": {"x": arm}, "per_question": questions, "trajectory": {"x": [{"step": 1}]}}

    path = results.write(data)

    assert path.name == "s-r-dev.json" and json.loads(path.read_text()) == data
    # One line for a list of per_question and for a step: the file stays small.
    assert '"correct": [true, false]' in path.read_text() and '[\n   {"step": 1}\n  ]' in path.read_text()
    for bad in ({**data, "meta": {"suite": "s"}}, {**data, "arms": {"x": {"correct": 1}}}):
        try:
            results.write(bad)
            raise AssertionError("a result with different keys must be an error")
        except ValueError:
            pass
    # A second arm of the same questions goes into the same file.
    second = {**data, "arms": {"y": arm}, "per_question": {"ids": ["a", "b"], "arms": {"y": {"correct": [True, True]}}}}
    merged = json.loads(results.write(second, merge=True).read_text())
    assert set(merged["arms"]) == {"x", "y"} and set(merged["per_question"]["arms"]) == {"x", "y"}
    assert merged["trajectory"] == data["trajectory"]
    try:
        results.arm(corect=1)
        raise AssertionError("a wrong key must be an error")
    except ValueError:
        pass


def test_the_engine_gets_the_reasoning_switch_and_the_token_limit(monkeypatch):
    import types

    seen = []
    fake = types.SimpleNamespace(Engine=types.SimpleNamespace(with_http=lambda *arguments: seen.append(arguments[2])))
    monkeypatch.setitem(sys.modules, "elench", fake)
    monkeypatch.setattr(common, "env_key", lambda name: "key")

    common.make_engine("store.redb", "model-a", "alibaba", {}, reasoning="none")
    common.make_engine("store.redb", "model-a", "alibaba", {}, max_tokens=0)

    assert seen[0]["extra_body"]["reasoning"] == {"effort": "none"}
    assert seen[0]["extra_body"]["max_tokens"] == common.MAX_TOKENS
    # No limit and no switch: the request of a run from before them, with its cache keys.
    assert seen[1]["extra_body"] == common.provider_options("alibaba")


def test_each_script_starts():
    """Two options with one name stop a script before it does work."""
    folder = pathlib.Path(__file__).resolve().parent
    scripts = [
        path
        for path in sorted(folder.glob("*.py"))
        if not path.name.startswith("test_") and "argparse" in path.read_text()
    ]
    assert folder / "longmemeval.py" in scripts
    for script in scripts:
        done = subprocess.run([sys.executable, "-I", str(script), "--help"], capture_output=True, text=True)
        assert done.returncode == 0, f"{script.name}: {done.stderr[-300:]}"
