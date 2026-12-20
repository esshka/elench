"""Offline tests for local document histories. The Rust example tests storage and the lock."""

import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import ingest  # noqa: E402
from local_ingest import Document, dependencies, predict, relation  # noqa: E402


def test_independent_sources_and_competing_updates():
    assert relation("Rae.city = Rome", "The city of Rae is Rome.", True, False) == "Supports"
    assert relation("Rae.city = Rome", "Rae's city is Oslo.", True, False) == "Contradicts"
    assert relation("Rae.city = Rome", "Rae's city is Oslo.", True, True) == "Supersedes"
    assert relation("Rae.city = Rome", "Sam.city = Rome", True, True) is None
    assert relation("Rae.city = Rome", "Rae.hub = Rome", True, True) is None


def test_reorder_delete_and_return_have_distinct_effects():
    docs = [
        [Document("one", "snapshot", text)]
        for text in (
            "Rae.city = Rome\nSam.city = Rome",
            "Sam.city = Rome\nRae.city = Rome",
            "Sam.city = Oslo",
            "Sam.city = Rome",
        )
    ]
    _, same, changed, back = predict(docs, True)
    assert same == dict(time=2, facts=[], notes=[], links=[], removed=[])
    assert changed["removed"] == ["1/one/0"]
    assert changed["links"] == [("3/one/0", "1/one/1", "Supersedes")]
    assert back["links"] == [("4/one/0", "3/one/0", "Supersedes")]


def test_empty_manifest_is_an_abstention_and_a_reference_can_use_a_note():
    assert dependencies("No shared words.", {"a": "Paris"}, {}, True) == []
    assert dependencies(
        "Check Order and Sol's city", {"a": "Sol.city = Bern"}, {"b": "Order: book"}, True
    ) == ["a", "b"]
    docs = [[Document("one", "snapshot", "Paris"), Document("memo", "notes", "Something else")]]
    assert next(predict(docs, True))["notes"] == []


def test_reference_graph_and_documents_are_separate():
    case = ingest.snapshots("fields", 2)
    assert case.expected[1] == case.expected[0]
    assert case.expected[2]["dirty"] == {case.ids["plan"], case.ids["next"]}
    assert case.expected[3]["dirty"] - case.expected[2]["dirty"] == {case.ids["call"]}
    assert case.ids["office"] != case.ids["back"]
    assert all(set(vars(doc)) == {"source", "mode", "text"} for docs in case.history for doc in docs)
    assert list(predict(case.history[:2], True)) == list(predict(case.history, True))[:2]


def test_new_owner_is_a_matched_control_with_no_replacements():
    for base, new in zip(ingest.addenda(), ingest.addenda(independent=True), strict=True):
        assert base.history[0] == new.history[0]
        assert len(new.history) == 2
        assert new.expected[1]["edges"] == new.expected[0]["edges"]
        assert new.expected[1]["facts"] - new.expected[0]["facts"] == {new.ids["new"]}
        assert new.history[1][0].text not in new.history[0][0].text.splitlines()
        assert not new.expected[1]["dirty"]
        assert all(not r["removed"] for r in predict(base.history, True))


def test_owner_guard_blocks_a_match_between_people():
    docs = [
        [Document("one", "snapshot", "The home of Mia stands by the park.")],
        [Document("one", "append", "The home of Vera stands by the park.")],
    ]
    assert list(predict(docs, True))[-1]["links"]
    assert not list(predict(docs, True, guarded=True))[-1]["links"]


def test_edge_counts_keep_direction_and_empty_precision():
    edge = ("Supersedes", "new", "old")
    wrong = ("Supersedes", "old", "new")
    assert ingest.counts({wrong}, {edge}) == dict(tp=0, fp=1, fn=1)
    result = ingest.metrics(ingest.counts(set(), {edge}))
    assert result["precision"] is None and result["recall"] == 0
