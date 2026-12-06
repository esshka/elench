"""The System 2 usage of an engine. No test calls the network."""

import elench

ZERO = {"calls": 0, "prompt_tokens": 0, "completion_tokens": 0, "reasoning_tokens": 0, "cost": 0.0}


def test_an_engine_with_mocks_has_no_llm_usage(tmp_path):
    with elench.Engine.with_mocks(str(tmp_path / "store.redb")) as engine:
        engine.add_rule("Use metric units.", 4, 1)
        assert engine.llm_usage() == ZERO


def test_an_http_engine_starts_with_no_llm_usage(tmp_path):
    llm = {"api_key": "sk-secret-llm", "model_id": "llama3:latest", "base_url": "http://localhost:1/v1"}
    with elench.Engine.with_http(str(tmp_path / "store.redb"), {"api_key": "sk-secret-jev"}, llm) as engine:
        assert engine.llm_usage() == ZERO
