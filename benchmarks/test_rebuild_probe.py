"""Offline checks of the comparison of the rebuild prompts. No test calls the network."""

import itertools
import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import rebuild_probe as probe  # noqa: E402


def test_the_prompts_are_those_of_the_engine():
    for name, constant in probe.PROMPTS.items():
        text = probe.prompt(constant)
        assert text.startswith("You keep a memory of conclusions.") and "\\" not in text and "\n" not in text
        assert ("`only_read`" in text) == (name == "from-reads")


def test_the_two_requests_have_the_same_items():
    found = list(itertools.islice(probe.cases([2], 15), 60))
    assert {case["set"] for case in found} == {"unchanged", "forgotten"}
    for case in found:
        plain, items = probe.request(case, "plain")
        reads, split = probe.request(case, "from-reads")
        assert sorted(items) == sorted(split) and len(set(items)) == len(items) and case["new_fact"] in items
        body = json.loads(reads)
        assert [one["index"] for one in body["used"] + body["only_read"]] == list(range(len(items)))
        assert len(json.loads(plain)["evidence"]) == len(items) and case["old"] not in items
        # The change is never in the used list: the author did not use it or did not name it.
        assert case["new_fact"] in case["only_read"] and case["used"]
        assert (case["old"] == case["wanted"]) == (case["set"] == "unchanged")


def test_the_class_of_an_answer():
    case = {"wanted": "The user pays 900 euros for the gym contract of 18 months."}
    assert probe.verdict(case, case["wanted"]) == "same"
    assert probe.verdict(case, "For 18 months, the user pays 900 euros.") == "reworded"
    assert probe.verdict(case, "The user pays 900 euros for 18 months, at 50 euros each month.") == "added"
    assert probe.verdict(case, "The user pays 1404 euros for the gym contract of 18 months.") == "wrong"
    assert probe.verdict({"wanted": "The hotel of the user is in Rome."}, "The hotel of the user is in Paris.") == "wrong"
    assert probe.sign_test(6, 0) == 0.03125 and probe.sign_test(3, 3) == 1.0


def test_the_report_counts_the_pairs(tmp_path, capsys):
    def post(body):
        # The plain prompt loses the value, and the new prompt gives the old text.
        user = json.loads(body["messages"][1]["content"])
        text = user["old_conclusion"] if "used" in user else "No value."
        return {"choices": [{"message": {"content": json.dumps({"text": text, "cited": [0]})}}], "usage": {}}

    llm = common.LLM("model", "", tmp_path / "cache.sqlite", post)
    found = [case for case in itertools.islice(probe.cases([2], 15), 40) if case["set"] == "unchanged"]
    prompts = {name: probe.prompt(constant) for name, constant in probe.PROMPTS.items()}
    probe.summary([probe.ask(case, llm, prompts) for case in found])
    assert f"repairs {len(found)} and breaks 0" in capsys.readouterr().out
