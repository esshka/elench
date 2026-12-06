"""Offline checks of the GDVBench scripts. No test calls the network."""

import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import gdv  # noqa: E402
import gdv_arms  # noqa: E402
import gdv_docs  # noqa: E402
import results  # noqa: E402
from test_benchmarks import fake_transport  # noqa: E402

XML = """<pmc-articleset><article>
<front><article-meta><abstract><p>MYO7A is lost in the mouse.</p></abstract></article-meta></front>
<body>
<sec><title>Results</title>
<p>The knockout mouse is deaf. The mouse has no hair cells.</p>
<p>See the figure.<fig><label>Figure 1</label><caption><p>Western blot of MYO7A in the mouse cochlea.</p></caption></fig></p>
<sec><title>Rescue</title><p>The wild-type gene restores hearing in the mouse.</p></sec>
<table-wrap><label>Table 1</label><caption><p>Expression levels</p></caption><table><tr><td>cochlea</td><td>high</td></tr></table></table-wrap>
</sec>
</body></article></pmc-articleset>"""


def test_the_xml_of_a_paper_gives_text_blocks_with_their_section():
    blocks = gdv_docs.blocks(XML)
    assert [(block["kind"], block["section"]) for block in blocks] == [
        ("text", "Abstract"),
        ("text", "Results"),
        ("text", "Results"),
        ("figure", "Results"),
        ("text", "Rescue"),
        ("table", "Results"),
    ]
    # The text of a paragraph with a figure in it stays, without the caption.
    assert blocks[2]["text"] == "See the figure."
    assert blocks[3]["text"] == "Figure 1 Western blot of MYO7A in the mouse cochlea."
    assert blocks[5]["text"] == "Table 1 Expression levels cochlea high"
    assert not gdv_docs.usable(XML) and gdv_docs.usable(XML.replace("is deaf", "is deaf " * 2000))
    assert gdv_docs.blocks("<pmc-articleset><error>no</error></pmc-articleset>") == []
    # The scanned text of an old paper becomes blocks of about 1500 characters.
    lines = "\n".join(f"line {number} " + "x" * 90 for number in range(40))
    scan = gdv_docs.blocks(f"<pmc-articleset><article><body><preformat>{lines}</preformat></body></article></pmc-articleset>")
    assert len(scan) == 3 and scan[0]["text"].startswith("line 0 x") and scan[2]["text"].endswith("x") and "line 39" in scan[2]["text"]


def test_a_search_needs_each_keyword_and_ranks_by_the_number_of_occurrences():
    blocks = gdv_docs.blocks(XML)
    found = gdv_docs.search(blocks, ["Mouse"])
    assert [block["text"][:14] for block in found[:2]] == ["The knockout m", "MYO7A is lost "]
    assert [block["kind"] for block in gdv_docs.search(blocks, ["mouse", "western"])] == ["figure"]
    assert gdv_docs.search(blocks, ["mouse", "zebrafish"]) == [] and gdv_docs.search(blocks, [" "]) == []
    assert len(gdv_docs.search(blocks, ["mouse"], 2)) == 2


def test_the_score_is_the_jaccard_of_the_category_counts():
    # The subtypes of an annotation are one category of the SOP.
    assert gdv.category("Expression A") == gdv.category("expression") == "Expression"
    assert gdv.category("Protein interactions physical association (MI:0915)") == "Protein Interaction"
    assert gdv.category("Biochemical Function B") == "Biochemical Function"
    assert gdv.category("Rescue  Patient cells") == "Rescue Patient cells"
    assert gdv.category("Rescue") == "rescue" and gdv.category("Expression in a mouse") == "Expression"
    assert gdv.category("Model Systems: Non-human model organism") == "Model Systems Non-human model organism"
    # A predicted category matches one entry at most.
    assert gdv.score(["Expression", "Expression", "Rescue Human"], ["Expression"]) == {"tp": 1, "fp": 2, "fn": 0, "jaccard": 1 / 3}
    assert gdv.score([], ["Expression"])["jaccard"] == 0 and gdv.score(["Expression"], ["Expression"])["jaccard"] == 1
    assert gdv.score(["Expression"], ["Rescue Human", "Expression"]) == {"tp": 1, "fp": 0, "fn": 1, "jaccard": 0.5}


def test_the_answer_is_a_json_list_of_entries():
    assert gdv.entries_of('Here: [{"Experimental Category": "Expression"}] done') == [{"Experimental Category": "Expression"}]
    assert gdv.entries_of("[]") == [] and gdv.entries_of("no list") is None and gdv.entries_of('["text"]') is None
    assert gdv.keywords('["MYO7A", "mouse"]') == ["MYO7A", "mouse"] and gdv.keywords("MYO7A, mouse") == ["MYO7A", "mouse"]


def test_the_agent_searches_the_paper_and_gives_its_entries(tmp_path):
    paper = gdv_docs.blocks(XML)
    answer = json.dumps([{"Experimental Category": "Model Systems Non-human model organism", "Explanation": "deaf mouse"}])
    post, bodies = fake_transport(['<search>["knockout", "mouse"]', "<answer>" + answer])
    llm = common.LLM("model-a", "", tmp_path / "cache.sqlite", post, reasoning="none")

    run = gdv.agent(llm, paper, "", "the task")

    assert gdv.entries_of(run["answer"])[0]["Explanation"] == "deaf mouse"
    assert run["steps"][0]["docs"] == [1] and run["steps"][0]["text"] == 'search: ["knockout", "mouse"] -> 1 passages (text in Results)'
    second = bodies[1]["messages"][1]["content"]
    assert second.startswith('the task\n[Turn 0]\n<search>["knockout", "mouse"]</search>\n\n<information>\n[1] (text, section: Results) The knockout')
    assert bodies[0]["stop"] == gdv.STOP and bodies[0]["messages"][0]["content"] == gdv.SYSTEM
    assert gdv.SYSTEM.endswith(gdv.FAIR) and "does not have to name the disease" in gdv.FAIR


def test_a_reply_that_the_harness_cannot_use_gets_a_correction(tmp_path):
    paper = gdv_docs.blocks(XML)
    replies = [
        "<answer>[]",  # an answer before a search
        "The paper shows a deaf mouse.",  # no tag
        'I search.<tool_call>\n<function=search>\n["mouse"]\n</parameter>',  # the tool format of the model
        "<answer>## Exp 1: a deaf mouse",  # not a list
        "<answer>[]",
    ]
    post, bodies = fake_transport(replies)
    run = gdv.agent(common.LLM("model-a", "", tmp_path / "cache.sqlite", post), paper, "", "the task")

    assert run["answer"] == "[]" and len(bodies) == 5
    assert [step["text"].split(":")[0] for step in run["steps"]] == ["correction", "correction", "search", "correction"]
    assert gdv.NO_SEARCH in bodies[1]["messages"][1]["content"] and gdv.NO_TAG in bodies[2]["messages"][1]["content"]
    assert gdv.NO_LIST in bodies[4]["messages"][1]["content"] and run["steps"][2]["docs"] == [1, 0, 3, 4]

    # A reply with no text: three requests, then a correction, which makes a new request.
    post, bodies = fake_transport(["", "", "", '<search>["mouse"]', "<answer>[]"])
    run = gdv.agent(common.LLM("model-c", "", tmp_path / "cache.sqlite", post), paper, "", "the task")
    assert run["answer"] == "[]" and len(bodies) == 5 and bodies[0] == bodies[2] != bodies[3]
    assert [step["text"].split(":")[0] for step in run["steps"]] == ["correction", "search"]

    # On the last turn, the reply is the answer as it is.
    post, bodies = fake_transport(["<answer>[]", "<answer>[]"])
    run = gdv.agent(common.LLM("model-b", "", tmp_path / "cache.sqlite", post), paper, "", "the task", max_turns=2)
    assert run["answer"] == "[]" and len(bodies) == 2 and bodies[1]["messages"][1]["content"].endswith(gdv.FINAL_TURN)


def test_an_input_gets_its_score_and_the_cause_of_each_missed_entry(tmp_path):
    items = {
        "k": {
            "pmid": "1",
            "gene": "MYO7A",
            "disease": "deafness",
            "moi": "AR",
            "sop": "SOP9",
            "entries": [
                {"Experimental_Category": "Model Systems Non-human model organism", "Explanation": "deaf mouse"},
                {"Experimental_Category": "Expression A", "Explanation": "western blot"},
                {"Experimental_Category": "Rescue Non-human model organism", "Explanation": "rescue, figure 5 only"},
            ],
        }
    }
    answer = json.dumps(
        [
            {"Experimental Category": "Model Systems Non-human model organism", "Explanation": "deaf mouse"},
            {"Experimental Category": "Biochemical Function", "Explanation": "western blot"},
            {"Experimental Category": "Expression", "Explanation": "the same western blot"},
            {"Experimental Category": "Protein binding", "Explanation": "a pulldown of a different gene"},
        ]
    )
    verdicts = [
        {"curator_entry": 1, "status": "matched", "agent_entry": 1},
        {"curator_entry": 2, "status": "matched", "agent_entry": 2},
        {"curator_entry": 3, "status": "not_in_text", "agent_entry": 0},
    ]
    agent_post, _ = fake_transport(['<search>["mouse"]', "<answer>" + answer])
    extra = [{"agent_entry": 3, "status": "duplicate"}, {"agent_entry": 4, "status": "not_evidence"}]
    judge_post, judge_bodies = fake_transport([json.dumps({"entries": verdicts, "extra": extra})])
    llm = common.LLM("model-a", "", tmp_path / "a.sqlite", agent_post)
    judge = common.LLM("judge", "", tmp_path / "j.sqlite", judge_post)

    lines = gdv.evaluate(llm, judge, items, ["k"], {"k": gdv_docs.blocks(XML)}, {"SOP9": "the SOP text"}, workers=1)

    # The score counts categories: the third agent entry has the category of curator entry 2.
    assert (lines[0]["tp"], lines[0]["fp"], lines[0]["fn"]) == (2, 2, 1) and lines[0]["jaccard"] == 0.4
    assert lines[0]["causes"] == ["matched", gdv.WRONG_CATEGORY, gdv.NOT_IN_TEXT]
    assert lines[0]["extra"] == [gdv.DUPLICATE, gdv.NOT_EVIDENCE]
    assert "(figure) Figure 1 Western blot" in judge_bodies[0]["messages"][0]["content"]
    numbers = gdv.summary(lines)
    assert numbers["causes"][gdv.WRONG_CATEGORY] == numbers["causes"][gdv.NOT_IN_TEXT] == numbers["causes"][gdv.DUPLICATE] == 1
    assert numbers["causes"][gdv.MISSED] == 0 and numbers["entries_with_no_sop_category"] == 1
    # Two of the three entries are in the text.
    assert abs(numbers["ceiling"] - 2 / 3) < 1e-9 and numbers["precision"] == 0.5 and numbers["recall"] == 2 / 3

    # An answer that is not a list: no judge call, and each curator entry has the cause `NO_ANSWER`.
    bad_post, _ = fake_transport(['<search>["mouse"]', "<answer>I found nothing", "<answer>still no list"])
    bad = gdv.evaluate(common.LLM("model-b", "", tmp_path / "a.sqlite", bad_post), judge, items, ["k"], {"k": gdv_docs.blocks(XML)}, {"SOP9": "s"}, 3, 1)
    assert bad[0]["jaccard"] == 0 and bad[0]["causes"] == [gdv.NO_ANSWER] * 3 and len(judge_bodies) == 1


def test_the_pilot_has_inputs_with_usable_text_only():
    items = {f"k{n}": {"pmid": str(n), "entries": [{"Experimental_Category": "Expression A"}] * (1 + n % 3)} for n in range(200)}
    usable = {str(n): n % 2 == 0 for n in range(200)}
    split = gdv.make_split(items, usable)
    keys = [key for part in split.values() for key in part]
    assert {name: len(part) for name, part in split.items()} == gdv.SIZES and len(set(keys)) == len(keys)
    assert all(usable[items[key]["pmid"]] for keys in split.values() for key in keys)
    assert split == gdv.make_split(items, usable)
    most, jaccard = gdv.reference(items, split["pilot"])
    assert most == "Expression" and 0 < jaccard <= 1


def test_the_arms_train_and_measure_the_agent_through_the_engine(tmp_path):
    import shutil
    import types

    import elench

    item = {"pmid": "1", "gene": "MYO7A", "disease": "deafness", "moi": "AR", "sop": "SOP9"}
    item["entries"] = [{"Experimental_Category": "Model Systems Non-human model organism", "Explanation": "a deaf mouse"}]
    one = {"Experimental Category": "Model Systems Non-human model organism", "Explanation": "deaf mouse"}
    two = [one, {"Experimental Category": "Expression", "Explanation": "a blot"}]
    bodies = []

    def post(body):
        # With a playbook the agent gives one entry, and without it one extra entry.
        bodies.append(body)
        prompt = body["messages"][1]["content"]
        answer = json.dumps([one] if prompt.startswith("Rules:") else two)
        text = "<answer>" + answer if "<information>" in prompt else '<search>["mouse"]'
        return {"choices": [{"message": {"content": text}}], "provider": "Fake", "usage": {"completion_tokens": 2}}

    llm = common.LLM("model-a", "", tmp_path / "llm.sqlite", post, reasoning="none")
    entries = {gdv.query(item): {"paper": gdv_docs.blocks(XML), "text": "the task"}}
    runner = gdv_arms.make_runner(llm, entries, gdv.MAX_TURNS)
    rule = "Give one entry for one experiment."
    tables = {"edits": [{"op": "add", "text": rule}]}

    with elench.Engine.with_mocks(str(tmp_path / "elench.redb"), tables, gdv_arms.THRESHOLDS) as engine:
        lines = gdv_arms.train(engine, {"k": item}, ["k"], runner, "version-1")
        rules = gdv_arms.playbook(engine)

    assert gdv_arms.train(None, {"k": item}, ["k"], runner, "version-1", stop=lambda: True) == []
    # The score without the rule is 0.5 in each of the three runs, and 1 with the rule.
    assert lines[0]["v_pre"] == 0.5 and lines[0]["outcome"] == {"status": "accepted", "v_post": 1.0}
    assert (lines[0]["rules"], rules[0]["text"]) == (1, rule) and "a deaf mouse" in lines[0]["evidence"]
    assert "(text in Results" in lines[0]["evidence"]
    decodings = {(body["temperature"], body["seed"]) for body in bodies}
    # Three runs for a score (the seed is the number of the run), and two sample runs.
    assert decodings == {(0, 0), (0, 1), (0, 2), (1.0, 1000), (1.0, 1001)}
    assert any(body["messages"][1]["content"].startswith(f"Rules:\n- {rule}\n\nthe task") for body in bodies)

    for number in range(2):
        shutil.copy(tmp_path / "elench.redb", tmp_path / f"{number}.redb")
    engines = [elench.Engine.with_mocks(str(tmp_path / f"{number}.redb"), {}, gdv_arms.THRESHOLDS) for number in range(2)]
    measured = gdv_arms.evaluate(engines, {"k": item}, ["k"], runner, "version-1")
    assert (measured[0]["jaccard"], measured[0]["turns"], measured[0]["valid"]) == (1.0, 2, True) and measured[0]["rule_tokens"] > 0

    args = types.SimpleNamespace(model="m", provider="p", reasoning="none", max_turns=20, max_tokens=4096)
    other = types.SimpleNamespace(**(vars(args) | {"reasoning": ""}))
    assert gdv_arms.runner_version(args) != gdv_arms.runner_version(other)
    assert gdv_arms.goal(item).startswith("This is a reference for the writer of the rules only. The agent never gets it")
    assert "The expert curators scored" in gdv_arms.goal(item) and "[Model Systems Non-human model organism] a deaf mouse" in gdv_arms.goal(item)


def test_the_paired_difference_has_its_interval_and_goes_into_the_result_file(tmp_path, monkeypatch):
    numbers = gdv_arms.paired([1.0, 0.5, 0.5, 0.0], [0.5, 0.5, 0.0, 0.5])
    assert (numbers["mean"], numbers["higher"], numbers["lower"], numbers["equal"]) == (0.125, 2, 1, 1)
    # The standard deviation of 0.5, 0, 0.5 and -0.5 is 0.4787: the half interval is 1.96 * 0.4787 / 2.
    assert numbers["standard_deviation"] == 0.4787 and numbers["interval_95"] == [-0.3441, 0.5941]

    monkeypatch.setattr(results, "RESULTS", tmp_path)
    arm = results.arm(correct=1, total=2)
    columns = lambda scores: {"correct": [score == 1 for score in scores], "jaccard": scores}  # noqa: E731
    meta = dict.fromkeys(results.META) | {"suite": "gdvbench", "run": "r", "split": "dev"}
    arms = {"no-rules": columns([0.0, 0.5]), "elench": columns([1.0, 0.5])}
    path = results.write({"meta": meta, "arms": dict.fromkeys(arms, arm), "per_question": {"ids": ["a", "b"], "arms": arms}})
    compared = gdv_arms.compare(path)
    assert list(compared) == ["elench minus no-rules"] and compared["elench minus no-rules"]["mean"] == 0.5
    assert json.loads(path.read_text())["comparisons"] == compared
    assert gdv_arms.ARMS["ace-style"] == {"gate_edits": False, "probe_rules": False}
