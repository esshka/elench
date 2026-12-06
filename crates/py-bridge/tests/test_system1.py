"""The System 1 client of an engine with real clients. No test calls the network."""

import pytest

import elench

LLM = {"api_key": "sk-secret-llm", "model_id": "llama3:latest", "base_url": "http://localhost:1/v1"}
OPENAI = {"kind": "openai", "api_key": "sk-secret-s1", "model_id": "small-2026-01-01", "base_url": "http://localhost:1/v1"}


def engine(tmp_path, system1):
    return elench.Engine.with_http(str(tmp_path / "elench.redb"), system1, LLM)


def test_the_kind_openai_makes_an_openai_client_for_system_1(tmp_path):
    with engine(tmp_path, OPENAI) as openai:
        assert "openai-s1+prompts-1+http://localhost:1/v1+small-2026-01-01" in repr(openai)
        assert "secret" not in repr(openai)
        # A rule uses no oracle.
        assert openai.add_rule("Cite the source.", 4, 1)["generation"] == 1


def test_the_kind_jev_is_the_default(tmp_path):
    for number, jev in enumerate(({"api_key": "sk-secret-jev"}, {"kind": "jev", "api_key": "sk-secret-jev"})):
        folder = tmp_path / str(number)
        folder.mkdir()
        with engine(folder, jev) as with_jev:
            assert "jev-1.14.0+prompts-3" in repr(with_jev)


def test_a_bad_system_1_config_is_a_value_error_that_does_not_show_the_key(tmp_path):
    for bad, cause in (
        (dict(OPENAI, kind="local"), "`kind` must be `jev` or `openai`"),
        (dict(OPENAI, kind=7), "`kind` must be `jev` or `openai`"),
        # The Jev client has a default model. The OpenAI client has none.
        ({"kind": "openai", "api_key": "sk-secret-s1"}, "model_id"),
        (dict(OPENAI, model_id=" "), "the model id is empty"),
        (dict(OPENAI, task_temperature=0.5), "`task_temperature` is not a key of a System 1 config"),
        (dict(OPENAI, extra_body={"seed": 1}), "`extra_body` cannot have `seed`"),
        (dict(OPENAI, temperature=1), "temperature"),
        ({"kind": "jev", "api_key": "sk-secret-jev", "extra_body": {}}, "extra_body"),
    ):
        with pytest.raises(ValueError, match="jev_config|model id|extra_body") as error:
            engine(tmp_path, bad)
        assert cause in str(error.value)
        assert "secret" not in str(error.value)
