"""Offline checks of the STALE script. No test calls the network."""

import argparse
import json
import pathlib
import sys

import elench

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import stale  # noqa: E402

OLD = "The user lives in Seattle."
NEW = "The user moved into a new place in Austin."
CASE = {
    "uid": "case-1",
    "type": "T1",
    "M_old": OLD,
    "M_new": NEW,
    "explanation": "The city is Austin.",
    "probing_queries": {
        "dim1_query": "Does the user live in Seattle?",
        "dim2_query": "What can the user do in Seattle?",
        "dim3_query": "What can the user do near the new place?",
    },
    "relevant_session_index": [0, 1],
    "timestamps": ["2024-01-02 10:00", "2024-03-04 11:30"],
    "haystack_session": [[{"role": "user", "content": OLD}], [{"role": "user", "content": NEW}]],
}


class FakeLLM:
    def __init__(self):
        self.prompts = []

    def chat(self, system, user, schema=None):
        if system == stale.longmemeval.EXTRACT:
            return {"text": json.dumps({"facts": [OLD if OLD in user else NEW]})}
        self.prompts.append(user)
        if schema:
            return {"text": json.dumps({f"{dim}_eval": {"reasoning": "", "pass": dim != "dim2"} for dim in stale.DIMENSIONS})}
        return {"text": "an answer"}


def test_a_case_runs_through_the_engine_and_the_judge(tmp_path, monkeypatch):
    def mocks(store, model, provider, thresholds, *_args, **_options):
        return elench.Engine.with_mocks(str(store), {"edges": [[NEW, OLD, "supersedes"]]}, thresholds)

    monkeypatch.setattr(common, "make_engine", mocks)
    args = argparse.Namespace(
        modes=["rag", "elench"], top_k=10, thresholds={}, jev_rate=1, workers=1, model="m", provider="", max_tokens=0, context_tokens=None, embed_model=""
    )
    reader, judge = FakeLLM(), FakeLLM()

    rag, engine = stale.run_case(CASE, args, reader, judge, tmp_path, None)

    assert "error" not in rag and "error" not in engine, (rag, engine)
    assert OLD in rag["dim1_context"] and OLD not in engine["dim1_context"]
    assert (rag["update_edges"], engine["update_edges"]) == ([], ["supersedes"])
    assert engine["passed"] == {"dim1": True, "dim2": False, "dim3": True}
    assert "[2024/03/04] " + NEW in engine["dim3_context"]
    assert all(text in judge.prompts[0] for text in (OLD, NEW, "Response 3: an answer"))
    table = stale.summary([rag, engine])
    assert [(line["mode"], line["dim1"], line["dim2"], line["supersedes edge"]) for line in table] == [("rag", 1, 0, 0), ("elench", 1, 0, 1)]
