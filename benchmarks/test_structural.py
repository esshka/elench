"""Offline tests of document identity, trace coverage and the independent edit oracle."""

import pathlib
import sys

import pytest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import structural as s  # noqa: E402
from provenance import Reader, calculate, stream  # noqa: E402


@pytest.mark.parametrize("fmt", s.FORMATS)
def test_order_and_missing_fields_survive_format_changes(fmt):
    data = s.scenario(0)
    before = s.parse(fmt, data)
    after = s.parse(fmt, data, reverse=True)
    assert before == after
    assert "discount" not in after["orders"]["A"]
    ops, _, _ = s.revisions(before, after, "cell-trace")
    assert not any(ops[1][k] for k in ("facts", "links", "removed"))


@pytest.mark.parametrize(
    "fmt,text",
    [
        ("json", '[{"id":"A","cost":2,"cost":3}]'),
        ("csv", "id,cost\nA,2\nA,3"),
        ("markdown", "| id | cost | cost |\n| --- | --- | --- |\n| A | 2 | 3 |"),
        ("yaml", '- id: "A"\n  cost: 2\n  cost: 3'),
    ],
)
def test_ambiguous_identity_fails(fmt, text):
    with pytest.raises(ValueError):
        s.decode(fmt, text)


def test_trace_matches_the_spec_and_does_not_see_the_next_edit():
    data = s.scenario(1)
    initial = s.revisions(data, data, "cell-trace")[0][0]
    for _, after in s.changes(data):
        ops, _, _ = s.revisions(data, after, "cell-trace")
        assert initial == ops[0]
        reader = Reader(after, "cell-trace")
        calculate(reader)
        assert reader.values == s.outputs(after)
        assert {(key, dep) for key, deps in reader.traces.items() for dep in deps} == s.reference(after)


def test_absence_and_membership_have_separate_versions():
    data = s.scenario(0)
    edits = dict(s.changes(data))
    for kind, watch in [("missing-field", "orders/A/discount"), ("insert-row", "orders/*")]:
        guarded, _, _ = s.revisions(data, edits[kind], "cell-trace")
        basic, _, _ = s.revisions(data, edits[kind], "cell-reads")
        edge = (f"2/{watch}", f"1/{watch}", "Supersedes")
        assert edge in guarded[1]["links"]
        assert edge not in basic[1]["links"]


def test_equal_outputs_still_have_affected_inputs():
    data = s.scenario(1)
    after = dict(s.changes(data))["cancel"]
    assert s.outputs(data) == s.outputs(after)
    assert s.affected(data, after) == {"A subtotal", "A invoice", "A review", "payment total"}


def test_equal_invoice_switches_to_the_new_rate():
    history = list(s.sequence(0))
    assert s.outputs(history[1]) == s.outputs(history[2])
    ops = list(stream(history))
    text, deps = ops[4]["refresh"]["A invoice"]
    assert text == ops[2]["refresh"]["A invoice"][0]
    assert "3/fees/express/charge" in deps
    assert "1/fees/standard/charge" not in deps
    assert "A invoice" not in s.affected(history[2], history[3])
    assert "A invoice" in s.affected(history[3], history[4])
