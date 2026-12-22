"""Two checks of the STALE pilot, from its saved facts: does a search by meaning find the
old fact for the new one, and does Jev see the change if it gets the correct pair? It
makes embedding calls and Jev calls (small, paid), and changes nothing in the engine.

    python -I benchmarks/stale_probe.py > benchmarks/analysis/stale_probe.json
"""

import concurrent.futures
import json
import math
import pathlib
import re
import sys
import tempfile
import time
import urllib.request

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import longmemeval  # noqa: E402
import noul_probe  # noqa: E402
import owner_probe  # noqa: E402
import stale  # noqa: E402
import wording_probe  # noqa: E402

EMBEDDERS = ("openai/text-embedding-3-small", "qwen/qwen3-embedding-8b")
MIN_COSINE, RRF_K = 0.25, 60  # the defaults of the engine
STILL = {
    "type": "noul",
    "question": "`existing_statement` was true at an earlier time. `new_statement` is true now. Can `existing_statement` still be true now?",
    "true": "The two can be true now, or they are about different things.",
    "false": "The new statement shows, directly or by common sense, that the existing statement is not true any more.",
}
COMMON_WORDS = {"user", "that", "this", "have", "with", "from", "been", "their", "they", "when", "before", "assistant"}


def words(text):
    return {word for word in re.findall(r"[a-z0-9]+", text.lower()) if len(word) > 3} - COMMON_WORDS


def nearest(facts, statement):
    """The fact with the most words of the statement. An approximate label."""
    return max(facts, key=lambda fact: len(words(fact["text"]) & words(statement)))


def unit(vector):
    length = math.sqrt(math.sumprod(vector, vector))
    return [value / length for value in vector]


def embed(model, texts):
    file = common.RUNS / "stale-probe" / (common.digest([model, texts]) + ".json")
    if file.exists():
        return json.loads(file.read_text())
    started = time.monotonic()
    body = json.dumps({"model": model, "input": texts}).encode()
    headers = {"Authorization": "Bearer " + common.env_key("OPEN_ROUTER_API_KEY"), "Content-Type": "application/json"}
    for attempt in range(4):
        try:
            request = urllib.request.Request(common.OPENROUTER + "/embeddings", body, headers)
            with urllib.request.urlopen(request, timeout=120) as response:
                answer = json.loads(response.read())
            rows = sorted(answer["data"], key=lambda row: row["index"])
            assert len(rows) == len(texts)
            COST.append((answer.get("usage") or {}).get("cost") or 0)
            vectors = [unit(row["embedding"]) for row in rows]
            file.parent.mkdir(parents=True, exist_ok=True)
            file.write_text(json.dumps(vectors))
            print(f"{model}: {len(texts)} texts, {time.monotonic() - started:.1f} s, try {attempt + 1}", file=sys.stderr, flush=True)
            return vectors
        except (OSError, KeyError) as error:
            problem = error
    raise RuntimeError(f"no embeddings: {problem}")


COST = []


def place(order, index):
    return order.index(index) + 1 if index in order else None


def ranks(query_vector, vectors, lexical, old):
    """The place of the old fact by cosine alone, and with the RRF of the engine."""
    cosine = [math.sumprod(query_vector, vector) for vector in vectors]
    by_cosine = sorted((i for i, score in enumerate(cosine) if score >= MIN_COSINE), key=lambda i: -cosine[i])
    fused = {}
    for order in (lexical, by_cosine):
        for position, index in enumerate(order, start=1):
            fused[index] = fused.get(index, 0) + 1 / (RRF_K + position)
    return place(by_cosine, old), place(sorted(fused, key=lambda i: -fused[i]), old), by_cosine


def questions(old):
    still = {
        "type": "noul",
        "instructions": {"question": STILL["question"], "existing_statement": old},
        "criteria": {"true": STILL["true"], "false": STILL["false"]},
    }
    return {"engine": owner_probe.question("named", old), "still": still}


def ask(new, olds):
    asked = {f"{i}/{name}": question for i, old in enumerate(olds) for name, question in questions(old).items()}
    answers = noul_probe.post({"model": owner_probe.MODEL, "state": {"new_statement": new}, "questions": asked}, True)
    return [{"engine": answers[f"{i}/engine"]["probabilities"], "still": answers[f"{i}/still"]["noul"]} for i in range(len(olds))]


def probe(case, llm):
    import elench

    item = stale.as_item(case)
    facts = longmemeval.extract(llm, item)
    of = lambda source: [f for f in facts if f["source"] == source and not common.about_assistant(f["text"])]  # noqa: E731
    old, new = nearest(of(item["old_session"]), case["M_old"]), nearest(of(item["answer_session_ids"][0]), case["M_new"])
    before = [fact for fact in facts if fact["time"] < new["time"]]
    at = before.index(old)
    with tempfile.TemporaryDirectory() as folder, elench.Engine.with_mocks(folder + "/bm25.redb") as engine:
        batch = [{"text": f["text"], "source": f["source"], "event_time": f["time"], "relate": False} for f in before]
        ids = {report["id"]: i for i, report in enumerate(engine.ingest_batch(batch, 1)["facts"])}
        lexical = [ids[found["id"]] for found in engine.search(new["text"], len(before))["items"]]
    row = {"uid": case["uid"], "type": case["type"], "old": old["text"], "new": new["text"], "facts": len(before), "bm25": place(lexical, at)}
    texts = [fact["text"] for fact in before] + [new["text"]]
    for model in EMBEDDERS:
        chunks = [texts[i : i + 200] for i in range(0, len(texts), 200)]
        *vectors, query = [vector for chunk in chunks for vector in embed(model, chunk)]
        cosine, hybrid, order = ranks(query, vectors, lexical, at)
        row[model] = {"cosine": cosine, "hybrid": hybrid}
        near = order[:9]
    # The nearest other facts are the controls: most of them can still be true.
    controls = [before[i]["text"] for i in near if i != at][:8]
    row["pair"], *others = ask(new["text"], [old["text"], *controls])
    row["controls"] = [{"old": text, **answer} for text, answer in zip(controls, others)]
    (row["statements"],) = ask(case["M_new"], [case["M_old"]])
    return row


def main():
    cases = {case["uid"]: case for case in json.loads((common.ROOT / "data" / "stale_400.json").read_text())}
    items = [json.loads(line) for line in (common.RUNS / "stale-pilot" / "stale_items.jsonl").read_text().splitlines()]
    uids = [item["uid"] for item in items if item["mode"] == "elench" and "error" not in item]

    def closed(_body):
        raise RuntimeError("the facts must come from the cache of the pilot")

    llm = common.LLM(common.DEFAULT_MODEL, "alibaba", common.SHARED / "llm_cache.sqlite", closed)
    with concurrent.futures.ThreadPoolExecutor(12) as pool:
        rows = list(pool.map(lambda uid: probe(cases[uid], llm), uids))
    print('{"rows": [\n' + ",\n".join(json.dumps(row, ensure_ascii=False) for row in rows) + "\n]}")

    first = lambda places: sum(place is not None and place <= 8 for place in places)  # noqa: E731
    table = [{"search": "bm25", "in the first 8": first([row["bm25"] for row in rows]), "of": len(rows)}]
    for model in EMBEDDERS:
        for way in ("cosine", "hybrid"):
            table.append({"search": f"{model} {way}", "in the first 8": first([row[model][way] for row in rows]), "of": len(rows)})
    print(common.table(table, list(table[0])), file=sys.stderr)
    groups = {
        "facts, correct pair": [row["pair"] for row in rows],
        "STALE statements": [row["statements"] for row in rows],
        "controls": [control for row in rows for control in row["controls"]],
    }
    table = [
        {
            "pairs": name,
            "of": len(group),
            "engine: supersedes": sum(wording_probe.is_update(answer["engine"]) for answer in group),
            "engine: contradicts": sum(answer["engine"]["contradicts"] >= 0.8 for answer in group),
            **{f"still true < {limit}": sum(answer["still"] < limit for answer in group) for limit in (0.5, 0.2, 0.1)},
        }
        for name, group in groups.items()
    ]
    print(common.table(table, list(table[0])), file=sys.stderr)
    print(f"embedding cost: ${sum(COST):.4f}", file=sys.stderr)


if __name__ == "__main__":
    main()
