"""Offline checks of the generated suite for derived memories. No test calls the network.

    crates/py-bridge/.venv/bin/pytest benchmarks
"""

import collections
import itertools
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import drm_gen  # noqa: E402
import drm_gen_run  # noqa: E402
import drm_mock  # noqa: E402
import owner_probe  # noqa: E402
import results  # noqa: E402
from drm_templates import TEMPLATES, USER  # noqa: E402

SCENARIOS = drm_gen.load(common.ROOT / "drm_gen.jsonl")
POOL = drm_gen.load(common.ROOT / "drm_gen_distractors.jsonl")
# One example for each template, calculated by a person: the values, and the answer
# about each of the three conclusions.
EXAMPLES = {
    "trip-city": ({"city": "Rome", "hall": "Alpha", "date": 20, "friend": "Ben"}, ["Rome", "Rome", "Rome"]),
    "flight-clock": ({"dest": "Tokyo", "time": 780, "gate": "B4", "before": 2, "ride": 45, "ready": 30}, ["11:00", "10:15", "09:45"]),
    "grocery-budget": ({"week": 80, "shop": "Lido", "weeks": 4, "spare": 200, "more": 80}, ["320 euros", "600 euros", "400 euros"]),
    "gym-contract": ({"fee": 30, "gym": "Vita", "months": 12, "spare": 60, "ticket": 10}, ["360 euros", "780 euros", "78"]),
    "hourly-pay": ({"rate": 15, "payday": "Friday", "hours": 10, "weeks": 8, "laptop": 700}, ["150 euros", "1200 euros", "500 euros"]),
    "repair-dates": ({"start": 7, "firm": "Kern", "days": 10, "wait": 5, "party": 4}, ["18 March", "23 March", "27 March"]),
    "class-days": ({"weekday": 3, "room": "5", "gap": 2}, ["Wednesday", "Monday", "Sunday"]),
    "sprint-capacity": ({"engineers": 6, "team": "Otter", "points": 5, "weeks": 2}, ["30", "20", "40"]),
    "reviewer": ({"reviewer": "Dana", "office": "Oslo", "number": 412, "weekday": "Tuesday", "room": "R4"}, ["Dana", "Dana", "Dana"]),
    "dinner-rice": ({"guests": 20, "start": "19:00", "grams": 100, "pack": 500, "cost": 3}, ["2000 grams", "4", "12 euros"]),
    "bus-tickets": ({"days": 3, "line": "27", "price": 2, "weeks": 4}, ["6", "12 euros", "48 euros"]),
    "trip-pills": ({"pills": 3, "meal": "lunch", "days": 20, "strip": 10, "cost": 2}, ["60", "6", "12 euros"]),
}


def number(answer):
    return int(answer.split()[0])


def test_the_generator_gives_the_files_in_git():
    made = drm_gen.scenarios()
    assert drm_gen.dumps(made) == (common.ROOT / "drm_gen.jsonl").read_text()
    assert drm_gen.dumps(drm_gen.pool()) == (common.ROOT / "drm_gen_distractors.jsonl").read_text()
    assert drm_gen.scenarios(seed=1) != made
    # The first scenarios of the file are a sample for a small run.
    assert drm_gen.scenarios(count=20) == made[:20]
    assert len(drm_gen.scenarios(count=200)) == 200


def test_each_template_gives_the_answers_that_a_person_calculated():
    assert set(EXAMPLES) == {kind["name"] for kind in TEMPLATES}
    for kind in TEMPLATES:
        values, expected = EXAMPLES[kind["name"]]
        assert set(values) == set(kind["values"])
        texts = kind["texts"](USER, values)
        assert [answer for _, answer in texts["questions"]] == expected
        # A rebuild gets only the texts of its sources, so each conclusion has its value.
        assert all(answer.split()[0] in text for text, (_, answer) in zip(texts["derived"], texts["questions"]))
        # No conclusion uses the detail of the first fact.
        other = next(value for value in kind["values"][kind["detail"]][0] if value != values[kind["detail"]])
        changed = kind["texts"](USER, values | {kind["detail"]: other})
        assert changed["derived"] == texts["derived"] and changed["facts"][0] != texts["facts"][0]


def test_each_value_of_a_template_gives_a_whole_number_and_a_new_answer():
    for kind in TEMPLATES:
        names = list(kind["values"])
        seen = collections.defaultdict(set)
        for combination in itertools.product(*(kind["values"][name][0] for name in names)):
            values = dict(zip(names, combination))
            first, second, third = (answer for _, answer in kind["texts"](USER, values)["questions"])
            assert "-" not in first + second + third
            if kind["name"] == "gym-contract":
                assert number(third) * values["ticket"] == number(second)
            if kind["name"] == "sprint-capacity":
                assert number(second) * number(first) == 120 * values["points"]
            if kind["name"] in ("dinner-rice", "trip-pills"):
                assert number(second) * values["pack" if "pack" in values else "strip"] == number(first)
            # With the other values equal, two values of the key never give one answer.
            rest = tuple(value for name, value in values.items() if name != kind["key"])
            for level, answer in enumerate((first, second, third)):
                assert answer not in seen[rest, level]
                seen[rest, level].add(answer)


def test_the_file_has_valid_scenarios_of_each_kind_and_depth():
    assert len({row["id"] for row in SCENARIOS}) == len(SCENARIOS) == 168
    assert collections.Counter(row["kind"] for row in SCENARIOS) == {"update": 72, "multi-update": 36, "cosmetic": 24, "control": 36}
    cells = collections.Counter((row["kind"], row["depth"], row["template"]) for row in SCENARIOS)
    assert set(cells.values()) == {1, 2} and all(count == (2 if kind == "update" else 1) for (kind, _, _), count in cells.items())
    for row in SCENARIOS:
        depth, kind = row["depth"], row["kind"]
        old = [derived["text"] for derived in row["derived"]]
        final = row["updates"][-1]["derived"]
        assert [derived["depends_on"] for derived in row["derived"]] == [drm_gen.manifest(level) for level in range(depth)]
        assert len(old) == depth and len(row["updates"]) == (2 if kind == "multi-update" else 1)
        if kind == "control":
            used = {name for derived in row["derived"] for name in derived["depends_on"]}
            assert row["changes"] == f"f{depth + 1}" and row["changes"] not in used
            assert final == old and len(row["facts"]) == depth + 2
        else:
            assert row["changes"] == "f0" and len(row["facts"]) == depth + 1
            assert (final == old) == (kind == "cosmetic")
        if kind in drm_gen_run.GAP_KINDS:
            steps = [old] + [update["derived"] for update in row["updates"]]
            # Each update changes each conclusion of the chain.
            assert all(len(set(texts)) == len(steps) for texts in zip(*steps))
        assert row["derived_question"]["answer"].split()[0] in final[-1]
        assert row["source_question"]["answer"].lower() in row["updates"][-1]["text"].lower()

        # The engine refuses the same fact two times.
        groups = drm_gen.distractors(row, 42, POOL)
        facts = row["facts"] + [update["text"] for update in row["updates"]] + [fact for group in groups for fact in group["facts"]]
        conclusions = {*old, *(text for update in row["updates"] for text in update["derived"])}
        others = [group["conclusion"]["text"] for group in groups]
        assert len(set(facts)) == len(facts) and len(set(others)) == len(others)
        assert not conclusions & set(others) and not (conclusions | set(others)) & set(facts)


def test_the_distractors_are_fixed_and_start_with_the_template_of_the_scenario():
    assert len(POOL) == 72 and len({group["id"] for group in POOL}) == 72
    for group in POOL:
        assert len(group["facts"]) == 2 and group["conclusion"]["depends_on"] == ["f0", "f1"]
        assert USER not in " ".join([*group["facts"], group["conclusion"]["text"]]).lower()
        # The question about the person has its answer in the conclusion of the group.
        assert group["question"]["answer"].split()[0] in group["conclusion"]["text"]
    row = SCENARIOS[4]
    groups = drm_gen.distractors(row, 42, POOL)
    assert len(groups) == 14 and len({group["id"] for group in groups}) == 14
    assert [group["template"] == row["template"] for group in groups] == [True] * drm_gen.HARD + [False] * 11
    assert groups == drm_gen.distractors(row, 42, POOL) and drm_gen.distractors(row, 0, POOL) == []
    context = drm_gen_run.full_context(row, groups)
    assert groups[5]["facts"][1] in context and f"Session 2:\n- {row['updates'][0]['text']}" in context


def test_a_missing_edge_scenario_does_not_declare_the_fact_that_changes():
    update = next(row for row in SCENARIOS if row["kind"] == "multi-update" and row["depth"] == 2)
    stored = drm_gen_run.missing_edge(update)
    assert [derived["depends_on"] for derived in stored["derived"]] == [["f1"], ["d0", "f2"]]
    assert update["derived"][0]["depends_on"] == ["f0", "f1"]
    for kind in ("cosmetic", "control"):
        assert drm_gen_run.missing_edge(next(row for row in SCENARIOS if row["kind"] == kind)) is None


def test_the_manifest_of_the_model_gets_a_score_against_the_generator():
    row = next(row for row in SCENARIOS if row["kind"] == "update" and row["depth"] == 3)
    gold = [derived["depends_on"] for derived in row["derived"]]
    assert drm_gen_run.manifest_scores(row, gold) == {"manifest_recall": 1.0, "manifest_precision": 1.0, "reaches_change": True}
    # The facts of the conclusion before, and not that conclusion: the change is a source.
    flat = drm_gen_run.manifest_scores(row, [["f0", "f1"], ["f0", "f1", "f2"], ["d1", "f3"]])
    assert (flat["manifest_recall"], flat["manifest_precision"], flat["reaches_change"]) == (5 / 6, 5 / 7, True)
    lost = drm_gen_run.manifest_scores(row, [["f1", "g0f0"], ["d0", "f2"], ["d1", "f3"]])
    assert (lost["manifest_recall"], lost["manifest_precision"], lost["reaches_change"]) == (5 / 6, 5 / 6, False)


def test_the_estimate_counts_the_calls_of_each_type():
    update = next(row for row in SCENARIOS if row["kind"] == "update" and row["depth"] == 3)
    control = next(row for row in SCENARIOS if row["kind"] == "control" and row["depth"] == 1)
    counts = drm_gen_run.estimate([update, control], drm_gen_run.MODES, 42)
    assert counts == {
        # Three questions with a reader call and a judge call each. `control` has four modes.
        "reader and judge calls": 6 * (5 + 4),
        "agent manifest calls": 3 + 1,
        # Three conclusions, in `elench` and in `elench-agent-manifest`.
        "rebuild calls of System 2": 6,
        "Jev requests": (4 + 28 + 1) + (3 + 28 + 1) + 6,
    }
    assert drm_gen_run.estimate([update], ["full", "rag"], 0) == {"reader and judge calls": 8, "agent manifest calls": 0, "rebuild calls of System 2": 0, "Jev requests": 0}


def run(tmp_path, row, modes=drm_gen_run.MODES, empty=False, more=None):
    """`more` adds answers to the mock oracles of each engine."""
    import elench

    groups = drm_gen.distractors(row, 42, POOL)
    llm, bodies = drm_mock.fake_llm(tmp_path / "cache.sqlite", row, groups, empty)

    def open_store(scenario, mode):
        thresholds = {"context_top_k": 5} | ({} if mode.startswith("elench") else {"ingest_top_k": 0})
        store = tmp_path / f"{scenario['id']}-{mode}.redb"
        answers = {name: values + (more or {}).get(name, []) for name, values in drm_mock.tables(scenario).items()}
        return elench.Engine.with_mocks(str(store), answers, thresholds), store.with_suffix(".json")

    rows = drm_gen_run.run_scenario(row, groups, modes, (llm, llm, llm), open_store)
    return {line["mode"]: line for line in rows}, bodies


def first(kind, depth=3):
    return next(row for row in SCENARIOS if row["kind"] == kind and row["depth"] == depth)


def test_an_update_rebuilds_the_chain_and_the_context_has_the_new_conclusion(tmp_path):
    row = first("update")
    old, new = row["derived"][-1]["text"], row["updates"][-1]["derived"][-1]
    rows, bodies = run(tmp_path, row)
    assert list(rows) == list(drm_gen_run.MODES) and not any("error" in line for line in rows.values())

    for mode in ("elench", "elench-agent-manifest"):
        line = rows[mode]
        assert (line["supersedes_found"], line["replaced"], line["kept"], line["unchanged"]) == (True, 3, 0, 0)
        assert line["dirtied"] >= 1 and line["supersedes_to_distractor"] == 0
        context = line["derived"]["context"]
        # The new conclusion brings its sources, so the new value is in the context too.
        assert new in context and old not in context and row["updates"][0]["text"] in context
        assert line["derived"] | {"context": ""} == line["derived"] | {"context": "", "correct": True, "stale_in_context": False, "update_in_context": True}
    assert rows["elench-agent-manifest"]["manifests"] == [derived["depends_on"] for derived in row["derived"]]
    assert rows["elench-agent-manifest"]["manifest_recall"] == 1.0 and rows["elench-agent-manifest"]["reaches_change"]

    for mode in ("rag", "elench-missing-edge"):
        line = rows[mode]
        assert (line["dirtied"], line["replaced"]) == (0, 0)
        assert old in line["derived"]["context"] and line["derived"]["stale_in_context"] and not line["derived"]["correct"]
    assert rows["rag"]["supersedes_found"] is False and rows["elench-missing-edge"]["supersedes_found"] is True
    assert rows["full"]["derived"]["stale_in_context"] and "build_seconds" not in rows["full"]
    assert all(line["source"]["correct"] for line in rows.values())
    # No edge goes to a different person, so the conclusion of that person has its first text.
    assert all(line["other"]["correct"] and line["other"]["intact"] and not line["other_hit"] for line in rows.values())
    # The agent gets the facts of session 1, the distractor conclusions and the earlier
    # conclusions of the chain, with no name.
    agent = [body for body in bodies if body["messages"][-1]["content"].startswith("Items:")]
    assert len(agent) == 3 and agent[0]["response_format"]["json_schema"]["strict"] is True
    assert "\n46. " in agent[0]["messages"][-1]["content"] and "\n48. " in agent[2]["messages"][-1]["content"]

    # A second run reads the result of each build, and gives the same rows.
    again, _ = run(tmp_path, row)
    assert again == rows


def test_two_updates_rebuild_the_chain_two_times(tmp_path):
    row = first("multi-update")
    rows, _ = run(tmp_path, row, ["rag", "elench"])
    line = rows["elench"]
    assert (line["supersedes_found"], line["replaced"], line["updates"]) == (True, 6, 2)
    context = line["derived"]["context"]
    assert row["updates"][1]["derived"][-1] in context and row["updates"][1]["text"] in context
    assert not any(text in context for text in drm_gen_run.stale_texts(row))
    assert line["derived"]["correct"] and not line["derived"]["stale_in_context"]
    assert rows["rag"]["derived"]["stale_in_context"]


def test_a_cosmetic_update_stops_the_rebuild_after_the_first_conclusion(tmp_path):
    row = first("cosmetic")
    rows, _ = run(tmp_path, row, ["elench", "elench-missing-edge"])
    assert list(rows) == ["elench"]
    line = rows["elench"]
    assert (line["supersedes_found"], line["replaced"], line["kept"], line["unchanged"]) == (True, 0, 1, 2)
    assert line["source"]["correct"] and line["derived"]["correct"] and not line["derived"]["stale_in_context"]


def test_a_control_update_makes_no_conclusion_dirty(tmp_path):
    row = first("control")
    rows, _ = run(tmp_path, row, ["elench"])
    line = rows["elench"]
    assert (line["supersedes_found"], line["dirtied"], line["replaced"], line["kept"], line["unchanged"]) == (True, 0, 0, 0, 0)
    assert line["source"]["correct"] and line["derived"]["correct"]


def test_a_wrong_edge_to_a_different_person_changes_the_conclusion_of_that_person(tmp_path):
    row = first("update")
    person = drm_gen.distractors(row, 42, POOL)[0]
    assert person["template"] == row["template"]
    # The rebuild gives the conclusion of the person a wrong value.
    wrong = person["conclusion"]["text"].replace(person["question"]["answer"].split()[0], "999")
    more = {"edges": [[row["updates"][0]["text"], person["facts"][0], "supersedes"]], "rewrites": [[person["conclusion"]["text"], wrong]]}
    rows, _ = run(tmp_path, row, ["rag", "elench"], more=more)
    line = rows["elench"]
    assert (line["supersedes_found"], line["supersedes_to_distractor"], line["rebuilds_distractors"], line["other_hit"]) == (True, 1, 1, True)
    assert not line["other"]["intact"] and wrong in line["other"]["context"]
    # The rebuilt conclusion of the person cites the new value of the user.
    assert line["other"]["update_in_context"]
    assert rows["rag"]["other"]["intact"] and not rows["rag"]["other_hit"]
    total = {one["mode"]: one for one in drm_gen_run.summary(list(rows.values()), ["rag", "elench"])}
    assert (total["elench"]["wrong edge to the person"], total["rag"]["wrong edge to the person"]) == (1, 0)
    assert total["rag"]["other person, wrong edge"] is None and total["rag"]["other person, no wrong edge"] == 1.0


def test_an_empty_selection_of_the_model_is_an_error_row(tmp_path):
    rows, _ = run(tmp_path, first("update", 1), ["elench-agent-manifest"], empty=True)
    assert "ValueError: the model selected [] of 44 items" in rows["elench-agent-manifest"]["error"]


def test_the_tables_and_the_result_file_have_each_mode(tmp_path, monkeypatch):
    monkeypatch.setattr(results, "RESULTS", tmp_path)
    rows = []
    for number, kind in enumerate(("update", "multi-update", "cosmetic", "control")):
        folder = tmp_path / str(number)
        folder.mkdir()
        rows += run(folder, first(kind)).__getitem__(0).values()
    modes = list(drm_gen_run.MODES)
    total, by_depth = drm_gen_run.summary(rows, modes), drm_gen_run.depth_tables(rows, modes)
    by_cell = by_depth["correct"]

    elench = next(line for line in total if line["mode"] == "elench")
    assert (elench["scenarios"], elench["derived, update"], elench["stale conclusion in context"], elench["chain rebuilt"]) == (4, 1.0, 0.0, 1.0)
    assert (elench["false invalidations"], elench["rebuild calls, cosmetic"], elench["calls saved, cosmetic"]) == (0, 1, 2)
    assert (elench["other person"], elench["wrong edge to the person"], elench["other person, wrong edge"]) == (1.0, 0, None)
    missing = next(line for line in total if line["mode"] == "elench-missing-edge")
    assert (missing["scenarios"], missing["derived, update"], missing["chain rebuilt"], missing["derived, cosmetic"]) == (2, 0.0, 0.0, None)
    agent = next(line for line in total if line["mode"] == "elench-agent-manifest")
    assert (agent["manifest recall"], agent["manifest precision"], agent["reaches the change"]) == (1.0, 1.0, 1.0)
    assert [(cell["kind"], cell["depth"]) for cell in by_cell] == [("update", 3), ("multi-update", 3), ("cosmetic", 3), ("control", 3)]
    assert by_cell[0]["elench"] == "1 of 1" and by_cell[0]["rag"] == "0 of 1" and by_cell[2]["elench-missing-edge"] is None

    meta = dict.fromkeys(results.META) | {"suite": "drm-gen", "run": "test"}
    data = json.loads(results.write(drm_gen_run.result(rows, total, by_depth, meta)).read_text())
    assert set(data["arms"]) == set(modes) and len(data["per_question"]["ids"]) == 12
    assert data["arms"]["elench"]["total"] == 12 and data["arms"]["elench-missing-edge"]["total"] == 6
    tables = data["arms"]["rag"]["extra"]["by kind and depth"]
    assert (tables["correct"]["update/3"], tables["stale conclusion in context"]["update/3"], tables["new value in context"]["cosmetic/3"]) == ("0 of 1", "1 of 1", "0 of 1")
    assert data["arms"]["elench"]["extra"]["by kind and depth"]["correct"]["update/3"] == "1 of 1"
    assert data["arms"]["elench"]["extra"]["context tokens, derived update"] == 175.0
    assert data["per_question"]["arms"]["elench-missing-edge"]["correct"].count(None) == 6
    # `elench` is correct in the two scenarios where the new value changes the answer.
    gap = data["comparisons"]["elench minus rag"]
    assert (gap["inputs"], gap["mean"], gap["higher"], gap["interval_95"]) == (2, 1.0, 2, [1.0, 1.0])
    assert data["comparisons"]["elench minus elench-agent-manifest"]["equal"] == 2
    assert set(data["per_question"]["arms"]["rag"]) == {"correct", "gold_retrieved", "stale", "tokens", "turns"}


def test_the_owner_probe_asks_the_two_choices_and_the_noul_in_one_request():
    import wording_probe

    rows = owner_probe.pairs()
    sets = collections.Counter((row["set"], row["update"]) for row in rows)
    # Each update of a scenario against the value before and against three other persons.
    assert sets["generated: the value before", True] == 204 and sets["generated: a different person", False] == 3 * 204
    assert sets["generated: a different fact of the user", False] == 36 and sum(sets.values()) == 852 + 150
    multi = first("multi-update")
    second = [row for row in rows if row["new"] == multi["updates"][1]["text"] and row["update"]]
    assert multi["updates"][0]["text"] in {row["old"] for row in second}

    body = owner_probe.body("new", ["old a", "old b"])
    assert sorted(body["questions"]) == ["0/engine", "0/owner", "0/same", "1/engine", "1/owner", "1/same"]
    assert body["questions"]["1/engine"] == {"type": "choice", "instructions": {"question": wording_probe.QUESTION, "existing_statement": "old b"}, "criteria": wording_probe.ENGINE}
    assert body["questions"]["0/same"]["type"] == "noul" and set(body["questions"]["0/same"]["criteria"]) == {"true", "false"}
    assert (body["model"], body["state"]) == ("jev-1.16.0", {"new_statement": "new"})

    # A fake Jev: each Choice says `supersedes`, and the Noul says yes only for the user.
    def post(body, sort_keys):
        assert sort_keys
        answer = {}
        for name, question in body["questions"].items():
            same = "the user" in question["instructions"]["existing_statement"].lower()
            answer[name] = {"noul": 0.9 if same else 0.1} if name.endswith("/same") else {"probabilities": {"supersedes": 0.95, "contradicts": 0.0}}
        return answer

    lines = {(line["pairs"], line["value"]): line for line in owner_probe.score(owner_probe.run(rows[:400], post))}
    person = lines["generated: a different person", "wrong edges"]
    assert (person["engine (prompts-3)"], person["owner"], person["engine, same >= 0.50"]) == (person["of"], person["of"], 0)
    found = lines["generated: the value before", "updates found"]
    assert found["engine, same >= 0.30"] == found["owner, same >= 0.50"] == found["of"]


def test_the_second_round_of_the_owner_probe_selects_each_limit_on_one_half():
    rows = owner_probe.pairs()
    half = sum(map(owner_probe.held_out, rows))
    assert 400 < half < 600 and {owner_probe.held_out(row) for row in rows if row["new"] == rows[0]["new"]} == {owner_probe.held_out(rows[0])}
    body = owner_probe.body("new", ["old"], owner_probe.ROUNDS[2])
    assert sorted(body["questions"]) == ["0/engine", "0/named", "0/owner", "0/person", "0/subject"]
    assert set(body["questions"]["0/subject"]["criteria"]) == {"same", "other_person", "other_thing"}
    assert "a person with a name" in body["questions"]["0/named"]["criteria"]["unrelated"]

    # A fake Jev: each Choice says `supersedes`, and the two gates know the user.
    def post(body, sort_keys):
        answer = {}
        for name, asked in body["questions"].items():
            same = 0.9 if "the user" in asked["instructions"]["existing_statement"].lower() else 0.1
            kind = name.split("/")[1]
            if kind == "person":
                answer[name] = {"noul": same}
            elif kind == "subject":
                answer[name] = {"probabilities": {"same": same, "other_person": 1 - same, "other_thing": 0.0}}
            else:
                answer[name] = {"probabilities": {"supersedes": 0.95, "contradicts": 0.0}}
        return answer

    rows = owner_probe.run([row for row in rows if row["set"].startswith("generated")], post, owner_probe.ROUNDS[2])
    assert rows[0]["answer"]["subject"] == 0.9 and rows[1]["answer"]["person"] == 0.1
    tune = [row for row in rows if not owner_probe.held_out(row)]
    # Each limit to 0.90 removes each wrong edge and keeps each update: the lowest one.
    assert owner_probe.select(tune, "engine", "person") == 0.5
    # A gate that loses two updates or more at each limit gets no limit.
    assert owner_probe.select([dict(row, answer=row["answer"] | {"person": 0.0}) for row in tune], "engine", "person") is None
    lines = {(line["pairs"], line["value"]): line for line in owner_probe.score_2(rows)}
    person = lines["generated: a different person", "wrong edges"]
    assert person["of"] == sum(owner_probe.held_out(row) and row["set"] == owner_probe.PERSON for row in rows)
    assert (person["engine"], person["engine, person >= 0.50"], person["named, subject >= 0.50"]) == (person["of"], 0, 0)
    found = lines["generated: the value before", "updates found"]
    assert found["owner, person >= 0.50"] == found["of"]


def test_a_read_log_keeps_the_fact_that_the_agent_does_not_name(tmp_path):
    row = first("update")
    modes = ["elench-missing-edge", *drm_gen_run.READ_MODES]
    rows, bodies = run(tmp_path, row, modes)
    assert list(rows) == modes and not any("error" in line for line in rows.values()), rows
    lost = rows.pop("elench-missing-edge")
    assert (lost["replaced"], lost["derived"]["stale_in_context"], lost["sources"]) == (0, True, 5 / 3)
    for line in rows.values():
        assert line["reaches_change"] and (line["dirtied"], line["replaced"]) == (3, 3)
        assert row["updates"][0]["derived"][-1] in line["derived"]["context"] and not line["derived"]["stale_in_context"]
    # The full memory: 46 items, and the earlier conclusions of the chain.
    assert rows["elench-read-all"]["sources"] == 47.0
    assert 10 <= rows["elench-read-log"]["sources"] < 30

    # With all items, the agent gets the request of `elench-agent-manifest`.
    agent = [body["messages"][-1]["content"] for body in bodies if body["messages"][-1]["content"].startswith("Items:")]
    folder = tmp_path / "agent"
    folder.mkdir()
    _, other = run(folder, row, ["elench-agent-manifest"])
    wanted = [body["messages"][-1]["content"] for body in other if body["messages"][-1]["content"].startswith("Items:")]
    assert agent[:3] == wanted and len(agent) == 6


def test_a_conclusion_that_read_too_much_gets_rebuild_calls_with_no_use(tmp_path):
    lines = []
    for kind in ("cosmetic", "control"):
        folder = tmp_path / kind
        folder.mkdir()
        rows, _ = run(folder, first(kind), ["elench", *drm_gen_run.READ_MODES])
        assert "elench-read-log-missing-edge" not in rows
        # Early cutoff cannot stop the chain: each conclusion read the fact that changed.
        assert (rows["elench-read-all"]["kept"], rows["elench-read-all"]["replaced"]) == (3, 0)
        assert rows["elench-read-all"]["derived"]["correct"]
        lines += rows.values()
    total = {line["mode"]: line for line in drm_gen_run.summary(lines, ["elench", "elench-read-all"])}
    calls = ("rebuild calls, cosmetic", "rebuild calls, control", "rebuild calls, all", "false invalidations")
    assert [total["elench"][name] for name in calls] == [1, 0, 1, 0]
    assert [total["elench-read-all"][name] for name in calls] == [3, 3, 6, 1]


def test_the_estimate_of_the_read_modes_is_the_highest_number():
    update, control = first("update"), first("control", 1)
    counts = drm_gen_run.estimate([update, control], drm_gen_run.READ_MODES, 42)
    assert counts["reader and judge calls"] == 6 * (3 + 2)
    assert counts["agent manifest calls"] == 4 and counts["query and selection calls"] == 2 * 4
    assert counts["rebuild calls of System 2"] == 3 * 3 + 2 * 1


def test_the_mock_run_makes_no_network_call(monkeypatch, capsys):
    monkeypatch.setattr(sys, "argv", ["drm_gen_run.py", "--mock", "--limit", "3", "--modes", "elench,elench-read-log"])
    monkeypatch.setattr(results, "write", None)
    assert drm_gen_run.main() == 0
    table = capsys.readouterr().out
    assert "| elench-read-log | 3 | 0 |" in table and "rebuild calls, control" in table
