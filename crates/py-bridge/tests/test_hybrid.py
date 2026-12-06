"""The hybrid retriever of an engine: BM25 and embeddings. No test calls the network."""

import pytest

import elench

PARIS = "The office is in Paris."
# No word of this text is a word of `PARIS` or of `SEATS`.
HQ = "Our headquarters moved to Berlin."
SEATS = "Reserve seats for a trip."
EDGES = {"edges": [[HQ, PARIS, "supersedes"]]}
VECTORS = [[PARIS, [1.0, 0.0]], [HQ, [0.9, 0.1]]]
JEV = {"api_key": "sk-secret-jev"}
LLM = {"api_key": "sk-secret-llm", "model_id": "llama3:latest", "base_url": "http://localhost:1/v1"}
EMBED = {"api_key": "sk-secret-embed", "model_id": "embed-2026-01-01", "base_url": "http://localhost:1/v1"}


def update(engine):
    """Paris, a plan made from Paris, then the headquarters in Berlin."""
    paris = engine.ingest_fact(PARIS, "user", 1, 1)
    plan = engine.add_derived(SEATS, [paris["id"]], 2, 2)
    return paris, plan, engine.ingest_fact(HQ, "user", 3, 3)


def test_bm25_alone_does_not_find_a_paraphrase_with_no_shared_word(tmp_path):
    with elench.Engine.with_mocks(str(tmp_path / "elench.redb"), EDGES) as engine:
        _, _, berlin = update(engine)
        assert (berlin["edges"], berlin["dirtied"]) == ([], [])
        assert "embeddings" not in repr(engine)


def test_the_mock_vectors_find_the_paraphrase_and_the_plan_becomes_dirty(tmp_path):
    with elench.Engine.with_mocks(str(tmp_path / "elench.redb"), dict(EDGES, embeddings=VECTORS)) as engine:
        paris, plan, berlin = update(engine)
        assert berlin["edges"] == [{"from": berlin["id"], "to": paris["id"], "kind": "supersedes"}]
        assert berlin["dirtied"] == [plan["id"]]
        assert [node["id"] for node in engine.dirty_derived()] == [plan["id"]]
        assert "embeddings=\"mock-embed\"" in repr(engine)

        # A context has the fact with the meaning of the query, and not the replaced fact.
        lock = engine.build_context_lock("state", HQ)
        assert [node["text"] for node in lock["active_nodes"]] == [HQ]

    # A batch gives the same edge, and an empty table gives the order of BM25.
    with elench.Engine.with_mocks(str(tmp_path / "batch.redb"), dict(EDGES, embeddings=VECTORS)) as engine:
        facts = [{"text": PARIS, "source": "user", "event_time": 1}, {"text": HQ, "source": "user", "event_time": 2}]
        assert engine.ingest_batch(facts, 3)["facts"][1]["edges"][0]["kind"] == "supersedes"
    with elench.Engine.with_mocks(str(tmp_path / "empty.redb"), dict(EDGES, embeddings=[])) as engine:
        assert update(engine)[2]["edges"] == []


def test_an_embed_config_gives_the_hybrid_retriever_with_no_network_call(tmp_path):
    def engine(embed):
        return elench.Engine.with_http(str(tmp_path / "elench.redb"), JEV, LLM, None, None, embed)

    with engine(dict(EMBED, dimensions=256, rrf_k=10, min_cosine=0.4)) as hybrid:
        assert "embeddings=\"openai-embed+http://localhost:1/v1+embed-2026-01-01+d256\"" in repr(hybrid)
        assert "secret" not in repr(hybrid)
        # A fact with `relate=False` asks for no vector.
        assert hybrid.ingest_fact(PARIS, "user", 1, 1, 1.0, False)["generation"] == 1
    with engine(None) as lexical:
        assert "embeddings" not in repr(lexical)

    for bad, cause in (
        ({"api_key": "sk-secret-embed"}, "model_id"),
        (dict(EMBED, model_id=" "), "the model id is empty"),
        (dict(EMBED, dimensions=0), "dimensions is 0: it must be more than 0"),
        (dict(EMBED, rrf_k=-1), "rrf_k is -1: it must be 0 or more"),
        (dict(EMBED, min_cosine=2), "min_cosine is 2: it must be in [-1, 1]"),
        (dict(EMBED, temperature=0), "temperature"),
    ):
        with pytest.raises(ValueError) as error:
            engine(bad)
        assert cause in str(error.value)
        assert "secret" not in str(error.value)
