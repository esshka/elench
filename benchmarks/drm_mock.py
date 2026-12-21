"""Mock models for the generated suite of derived memories. They make no network call.

The mock models are ideal: each update supersedes the value before it, each rebuild gives
the text of the generator, and the agent selects the correct sources from the items that
it gets. The graph, the BM25 search and the MCP server are the real ones.
"""

import json
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402


def tables(row):
    """The answers of the mock oracles: each update supersedes the value before it, and
    each rebuild gives the text of the generator."""
    previous, texts = row["facts"][int(row["changes"][1:])], [derived["text"] for derived in row["derived"]]
    edges, rewrites = [], []
    for update in row["updates"]:
        edges.append([update["text"], previous, "supersedes"])
        rewrites += [[old, new] for old, new in zip(texts, update["derived"])]
        previous, texts = update["text"], update["derived"]
    return {"edges": edges, "rewrites": rewrites}


def fake_llm(cache_path, row, groups, empty=False):
    """The reader gives its memory text back. The judge says yes if the value of the
    correct answer is in the response. The agent selects the sources of the generator, and
    its search query is the text of the conclusion."""
    import drm_gen_run

    bodies = []

    def post(body):
        bodies.append(body)
        text = body["messages"][-1]["content"]
        if text.startswith("Items:"):
            facts, conclusions = drm_gen_run.session_one(row, groups)
            names = dict(facts + conclusions) | {f"d{level}": derived["text"] for level, derived in enumerate(row["derived"])}
            level = [derived["text"] for derived in row["derived"]].index(text.rsplit("Conclusion: ", 1)[1])
            wanted = {names[name] for name in row["derived"][level]["depends_on"]}
            lines = [line.split(". ", 1) for line in text.splitlines() if ". " in line]
            answer = json.dumps({"depends_on": [] if empty else [int(place) for place, item in lines if item in wanted]})
        elif text.startswith("Conclusion to record: "):
            answer = json.dumps({"queries": [text.removeprefix("Conclusion to record: ")]})
        elif "Is the model response correct?" in text:
            gold, response = text.split("Correct Answer: ")[1].split("\n\nModel Response: ")
            answer = "yes" if gold.split()[0].lower() in response.lower() else "no"
        else:
            answer = text.split("\n\nQuestion: ")[0]
        return {"choices": [{"message": {"content": answer}}], "provider": "Fake", "usage": {"prompt_tokens": 7, "completion_tokens": 3}}

    return common.LLM("model", "", cache_path, post), bodies
