import json
from pathlib import Path

import pytest

from . import receipts
from .receipt_report import scenarios
from .scalable import modes


def test_batched_calls_require_identical_ids_and_payloads():
    data = {
        "workers": dict(zip(receipts.STAGES, range(3), strict=True)),
        "series": {
            str(n): {
                stage: [
                    dict.fromkeys(receipts.TIMES, 1)
                    | dict(items=n, id="original", digest="a", bytes=17)
                    for _ in range(5)
                ]
                for stage in receipts.STAGES
            }
            for n in receipts.SIZES
        },
    }
    receipts.validate(data)
    data["series"]["1000000"]["rules"][4]["digest"] = "other"
    with pytest.raises(ValueError, match="output changed"):
        receipts.validate(data)


def test_update_oracle_is_independent_from_what_the_graph_knows():
    fixtures = [dict(id="example", updates=[{}], kind="update")]
    rows = [
        dict(
            id="example",
            arm=arm,
            step=0,
            last=True,
            kind="update",
            known_stale=0,
            receipt="a",
            external_stale=int(arm == "missing"),
            correct=arm != "missing",
            hits=1,
            gold=2,
            declared=1,
        )
        for arm in ["agent", "full", "missing"]
    ]
    result = scenarios(rows, fixtures)
    assert result["missing"]["correct_changed"] == 0
    assert result["missing"]["stale_nodes"] == 1
    with pytest.raises(ValueError, match="incomplete"):
        scenarios(rows[:-1], fixtures)
    rows[1]["known_stale"] = 1
    with pytest.raises(ValueError, match="unresolved"):
        scenarios(rows, fixtures)


def test_recorded_edges_only_reference_prior_facts_and_outputs():
    path = Path(__file__).resolve().parent
    manifest = json.loads((path / "agent-edges.json").read_text())
    fixtures = [json.loads(s) for s in (path.parent / "drm_gen.jsonl").read_text().splitlines()]
    assert set(manifest) == {case["id"] for case in fixtures}
    for case in fixtures:
        keys = {f"f{i}" for i in range(len(case["facts"]))}
        rows = manifest[case["id"]]
        assert len(rows) == len(case["derived"])
        for i, inputs in enumerate(rows):
            assert inputs and set(inputs) <= keys
            keys.add(f"d{i}")
    assert modes(1000000, "archive") == ["export", "thin", "archive"]
