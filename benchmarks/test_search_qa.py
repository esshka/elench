"""Offline checks of the search agent of `search_qa.py`. No test calls the network."""

import pathlib
import sqlite3
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import search_qa  # noqa: E402
from test_benchmarks import fake_transport  # noqa: E402


def search_db(*contents):
    db = sqlite3.connect(":memory:")
    db.execute("create virtual table docs using fts5(contents)")
    db.executemany("insert into docs (rowid, contents) values (?, ?)", list(enumerate(contents, start=10)))
    return db


def test_a_search_takes_free_text_and_gives_the_best_rows():
    db = search_db(
        "TITLE: Aspirin and the heart.. ABSTRACT: Aspirin lowers the risk.",
        "TITLE: Statins.. ABSTRACT: A statin lowers cholesterol.",
        "TITLE: Sleep.. ABSTRACT: Sleep is good.",
    )
    # Quotes, operators and a word two times are an error or a different query in FTS5.
    assert search_qa.match_query('Does "aspirin" NEAR the (aspirin) help?') == '"does" OR "aspirin" OR "near" OR "help"'
    found = search_qa.search(db, 'What lowers "cholesterol"? (statin OR diet)', 2)
    assert [doc for doc, _ in found][0] == 11
    assert search_qa.search(db, "?!") == []
    assert search_qa.title(found[0][1]) == "Statins."
    text = search_qa.information("q", found[:1])
    assert text == "<information>\nDoc 1(Title: Statins.) A statin lowers cholesterol.\n</information>"
    assert "No results found for query: q" in search_qa.information("q", [])


def test_the_agent_searches_and_then_answers_and_can_continue_a_run(tmp_path):
    db = search_db("TITLE: Statins.. ABSTRACT: A statin lowers cholesterol.")
    replies = ["<think>look</think><search>statin cholesterol", "<think>found</think><answer>statin", "<answer>diet"]
    post, bodies = fake_transport(replies)
    llm = common.LLM("model-a", "", tmp_path / "cache.sqlite", post)

    run = search_qa.agent(llm, db, "", "What lowers cholesterol?")

    assert run["answer"] == "statin" and len(run["steps"]) == 1
    assert run["steps"][0]["docs"] == [10] and run["steps"][0]["text"] == "search: statin cholesterol -> Statins."
    assert bodies[0]["stop"] == search_qa.STOP and bodies[0]["temperature"] == 0
    first, second = (body["messages"][1]["content"] for body in bodies)
    assert first == "Question: What lowers cholesterol?"
    assert second.startswith(first + "\n[Turn 0]\n<think>\nlook\n</think>\n<search>\nstatin cholesterol\n</search>\n\n<information>")

    # One abstract for each search, on request.
    two = search_db("TITLE: Statins.. ABSTRACT: A statin lowers cholesterol.", "TITLE: Diet.. ABSTRACT: A diet lowers cholesterol.")
    post_one, _ = fake_transport(["<search>lowers cholesterol", "<answer>x"])
    one = search_qa.agent(common.LLM("model-a", "", tmp_path / "one.sqlite", post_one), two, "", "q", top_k=1)
    assert len(one["steps"][0]["docs"]) == 1

    # A second run from the first step, with sample decoding and a playbook.
    branch = search_qa.agent(llm, db, "Rules:\n- r", "What lowers cholesterol?", (1.0, 7), run["steps"])
    assert branch["answer"] == "diet" and branch["steps"] == run["steps"]
    assert (bodies[2]["temperature"], bodies[2]["seed"]) == (1.0, 7)
    assert bodies[2]["messages"][1]["content"].startswith("Rules:\n- r\n\nQuestion: What lowers cholesterol?\n[Turn 0]")


def test_the_agent_stops_at_the_turn_limit_and_without_a_tag(tmp_path):
    db = search_db("TITLE: Statins.. ABSTRACT: A statin lowers cholesterol.")
    post, bodies = fake_transport([f"<search>statin {turn}" for turn in range(search_qa.MAX_TURNS)])
    run = search_qa.agent(common.LLM("model-a", "", tmp_path / "a.sqlite", post), db, "", "q")
    assert run["answer"] is None and len(bodies) == search_qa.MAX_TURNS
    assert bodies[-1]["messages"][1]["content"].endswith(search_qa.FINAL_TURN)
    assert search_qa.FINAL_TURN not in bodies[-2]["messages"][1]["content"]

    post, bodies = fake_transport(["I do not know."])
    run = search_qa.agent(common.LLM("model-a", "", tmp_path / "b.sqlite", post), db, "", "q")
    assert (run["steps"], run["answer"], run["completion_tokens"]) == ([], None, 3) and len(bodies) == 1


def test_the_runs_are_in_the_order_of_the_ids_with_many_workers(tmp_path):
    db_file = tmp_path / "index.sqlite"
    db = sqlite3.connect(db_file)
    db.execute("create virtual table docs using fts5(contents)")
    db.execute("insert into docs (rowid, contents) values (10, 'TITLE: Statins.. ABSTRACT: A statin lowers cholesterol.')")
    db.commit()
    rows = {f"q{n}": {"question": f"question {n}", "golden_answers": [f"a{n}"], "paper_title": "Statins."} for n in range(12)}

    def post(body):
        # The agent answers the number of its question. Only q3 has a wrong answer.
        number = body["messages"][-1]["content"].split("question ")[1].split()[0]
        text = "<answer>wrong" if number == "3" else f"<answer>a{number}"
        if "Correct answers" in body["messages"][-1]["content"]:
            text = "no"
        return {"choices": [{"message": {"content": text}}], "provider": "Fake", "usage": {"completion_tokens": 2}}

    llm = common.LLM("model-a", "", tmp_path / "cache.sqlite", post, reasoning="none")
    judge = common.LLM("judge", "", tmp_path / "cache.sqlite", post)
    lines = search_qa.evaluate(llm, judge, lambda: sqlite3.connect(db_file), rows, list(rows), {"Statins.": 10}, workers=4)

    assert [line["id"] for line in lines] == list(rows)
    assert [line["correct"] for line in lines] == [number != 3 for number in range(12)]
    # No search of the run gave the abstract, so the judge is not asked.
    assert lines[3]["failure"] == search_qa.NOT_RETRIEVED and judge.usage["new"]["calls"] == 0
    assert llm.usage["new"]["calls"] == 12 and llm.usage["new"]["completion_tokens"] == 24


def test_a_wrong_answer_has_one_class():
    def judge():
        raise AssertionError("the judge is only for a wrong answer of a run with the gold abstract")

    assert search_qa.failure({"gold_retrieved": False, "answer": "x"}, judge) == search_qa.NOT_RETRIEVED
    assert search_qa.failure({"gold_retrieved": True, "answer": None}, judge) == search_qa.NO_ANSWER
    assert search_qa.failure({"gold_retrieved": True, "answer": "x"}, lambda: True) == search_qa.WRONG_FORM
    assert search_qa.failure({"gold_retrieved": True, "answer": "x"}, lambda: False) == search_qa.WRONG_ENTITY


def test_the_search_split_has_one_question_for_each_paper():
    rows = {f"train-{n}": {"paper_title": f"t{n // 2}", "pmid": str(n // 2)} for n in range(700)}
    gold = {f"t{n}": n for n in range(300)}  # the papers 300 and up are not in the corpus file
    split = search_qa.make_split(rows, gold)
    assert {name: len(ids) for name, ids in split.items()} == search_qa.SIZES
    ids = [qid for part in split.values() for qid in part]
    assert len({rows[qid]["pmid"] for qid in ids}) == len(ids) and all(rows[qid]["paper_title"] in gold for qid in ids)
    assert split == search_qa.make_split(rows, gold)

    # The same title, but a PMID far from the papers of the corpus file.
    rows["train-0"] = rows["train-1"] = {"paper_title": "t0", "pmid": "9000000"}
    assert "9000000" not in {rows[qid]["pmid"] for part in search_qa.make_split(rows, gold).values() for qid in part}
