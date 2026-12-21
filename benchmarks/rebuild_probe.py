"""Compares the two rebuild prompts of the engine on the same requests.

    plain       `RECOMPUTE`: all items that the author read, in one list
    from-reads  `RECOMPUTE_FROM_READS`: the used items and the other items, in two lists

    python -I benchmarks/rebuild_probe.py --provider alibaba

Set `unchanged`: `control` scenarios. An item that the author read and did not use
changes, so the conclusion must stay. Set `forgotten`: the first conclusion of `update` and
`multi-update` scenarios. The author did not name the fact that changes, so the rebuild
must use an item that is not in the used list.

The prompts come from `llm.rs`. The items come from the graph and the BM25 search of the
engine, with the text of the conclusion as the query. Code checks each answer. Each
answer gets a class: `same` (the text did not change), `reworded` (each value of
the correct text is there, and no other number), `added` (also a number that the correct
text does not have) and `wrong` (a value is missing).
"""

import argparse
import collections
import concurrent.futures
import functools
import json
import math
import pathlib
import re
import sys
import tempfile
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import drm_gen  # noqa: E402

PROMPTS = {"plain": "RECOMPUTE", "from-reads": "RECOMPUTE_FROM_READS"}
SCHEMA = {
    "type": "object",
    "properties": {"text": {"type": "string"}, "cited": {"type": "array", "items": {"type": "integer"}}},
    "required": ["text", "cited"],
    "additionalProperties": False,
}


def prompt(name):
    """A prompt constant of the engine. A line of a Rust text can end with a backslash."""
    source = (common.ROOT.parent / "crates" / "runtime" / "src" / "llm.rs").read_text()
    text = re.search(rf'^const {name}: &str = "(.*?)";$', source, re.S | re.M).group(1)
    return re.sub(r"\\\n\s*", "", text)


def cases(seeds, limit, groups=42):
    """One case for each conclusion whose author read the fact that changes."""
    import elench

    for seed in seeds:
        pool = drm_gen.pool(seed)
        for row in drm_gen.scenarios(seed):
            if row["kind"] == "cosmetic":
                continue
            others = drm_gen.distractors(row, groups, pool)
            old_fact, new_fact = row["facts"][int(row["changes"][1:])], row["updates"][0]["text"]
            with tempfile.TemporaryDirectory() as folder:
                engine = elench.Engine.with_mocks(f"{folder}/store.redb", {})
                texts = row["facts"] + [text for group in others for text in group["facts"]]
                added = engine.ingest_batch([{"text": text, "source": "s", "event_time": 1} for text in texts], 1)["facts"]
                ids = {text: fact["id"] for text, fact in zip(texts, added)}
                for number, group in enumerate(others):
                    engine.add_derived(group["conclusion"]["text"], [ids[text] for text in group["facts"]], 1, number + 2)
                forgotten = row["kind"] != "control"
                for level, derived in enumerate(row["derived"][:1] if forgotten else row["derived"]):
                    names = {f"f{n}": text for n, text in enumerate(row["facts"])} | {f"d{n}": one["text"] for n, one in enumerate(row["derived"])}
                    used = [names[name] for name in derived["depends_on"] if not (forgotten and name == row["changes"])]
                    read = {item["text"]: item["id"] for item in engine.search(derived["text"], limit)["items"]} | {old_fact: ids[old_fact]}
                    read = {text: node for text, node in read.items() if text != derived["text"]}
                    # The engine gives the items in id order. A conclusion of the chain has no id here.
                    read |= {text: ids.get(text, text) for text in used}
                    engine.add_derived(derived["text"], [ids[row["facts"][0]]], 1, 100 + level)
                    swap = lambda text: new_fact if text == old_fact else text  # noqa: E731
                    order = [swap(text) for text in sorted(read, key=read.get)]
                    yield {
                        "id": f"{seed}/{row['id']}/{level}",
                        "set": "forgotten" if forgotten else "unchanged",
                        "template": row["template"],
                        "old": derived["text"],
                        "wanted": row["updates"][0]["derived"][level],
                        "changes": f"Replaced: {old_fact}\nBy: {new_fact}",
                        "new_fact": new_fact,
                        "order": order,
                        "used": [text for text in order if text in map(swap, used)],
                        "only_read": [text for text in order if text not in map(swap, used)],
                    }
                engine.close()


def request(case, name):
    """The user message of the engine, and its items in the order of their indexes."""
    lists = {"evidence": case["order"]}
    if name == "from-reads":
        lists = {"used": case["used"], "only_read": case["only_read"]}
    items, body = [], {"changes": case["changes"], "old_conclusion": case["old"]}
    for key, texts in lists.items():
        body[key] = [{"index": len(items) + place, "text": text} for place, text in enumerate(texts)]
        items += texts
    return json.dumps(body, sort_keys=True, separators=(",", ":"), ensure_ascii=False), items


def values(text):
    """The numbers of a text, and its names: the words with a capital that are not first."""
    return collections.Counter(re.findall(r"\d+(?::\d+)?", text) + re.findall(r"(?<=[a-z,] )[A-Z][a-z]+", text))


def verdict(case, text):
    wanted, got = values(case["wanted"]), values(text)
    if text.strip() == case["wanted"].strip():
        return "same"
    if set(wanted) - set(got):
        return "wrong"
    return "added" if {one for one in got if one[0].isdigit()} - set(wanted) else "reworded"


def ask(case, llm, prompts):
    out = dict(case)
    for name, system in prompts.items():
        user, items = request(case, name)
        try:
            answer = json.loads(llm.chat(system, user, schema=SCHEMA)["text"])
            cited = [items[index] for index in answer["cited"] if 0 <= index < len(items)]
            out[name] = {"text": answer["text"], "class": verdict(case, answer["text"]), "cites_change": case["new_fact"] in cited}
        except (RuntimeError, ValueError, KeyError) as error:
            out[name] = {"text": "", "class": "error", "cites_change": False, "error": str(error)}
    return out


def sign_test(higher, lower):
    """The two-sided probability of such a split of the unequal pairs with no real difference."""
    total = higher + lower
    tail = sum(math.comb(total, count) for count in range(min(higher, lower) + 1)) / 2**total
    return min(1.0, 2 * tail)


def summary(rows):
    bad = lambda row, name: row[name]["class"] in ("wrong", "error")  # noqa: E731
    for group in ("unchanged", "forgotten"):
        of = [row for row in rows if row["set"] == group]
        if not of:
            continue
        lines = []
        for name in PROMPTS:
            count = collections.Counter(row[name]["class"] for row in of)
            lines.append({"prompt": name, "cases": len(of)} | {one: count[one] for one in ("same", "reworded", "added", "wrong", "error")})
            lines[-1]["cites the change"] = sum(row[name]["cites_change"] for row in of)
        print(f"\n{group}\n" + common.table(lines, list(lines[0])))
        fixed = sum(bad(row, "plain") and not bad(row, "from-reads") for row in of)
        broken = sum(bad(row, "from-reads") and not bad(row, "plain") for row in of)
        print(f"from-reads repairs {fixed} and breaks {broken}: sign test p = {sign_test(fixed, broken):.4f}")


def main():
    parser = argparse.ArgumentParser(description="The two rebuild prompts on the same requests.")
    parser.add_argument("--seeds", default="2,3,4,5", help="the seeds of the `unchanged` set")
    parser.add_argument("--forgotten-seeds", default="2", help="the seeds of the `forgotten` set")
    parser.add_argument("--search-limit", type=int, default=15)
    parser.add_argument("--model", default=common.DEFAULT_MODEL)
    parser.add_argument("--provider", default="")
    parser.add_argument("--run", default="rebuild-probe")
    parser.add_argument("--workers", type=int, default=16)
    parser.add_argument("--estimate", action="store_true", help="print the number of calls and stop")
    common.run_arguments(parser)
    args = parser.parse_args()
    started = time.monotonic()
    seeds, forgotten = ([int(seed) for seed in text.split(",") if seed] for text in (args.seeds, args.forgotten_seeds))
    todo = [case for case in cases(sorted({*seeds, *forgotten}), args.search_limit) if int(case["id"].split("/")[0]) in (forgotten if case["set"] == "forgotten" else seeds)]
    print(f"{dict(collections.Counter(case['set'] for case in todo))}, calls: {len(todo) * len(PROMPTS)}")
    if args.estimate:
        return 0
    llm = common.LLM(args.model, args.provider, args.cache_dir / "llm_cache.sqlite", max_tokens=args.max_tokens)
    prompts = {name: prompt(constant) for name, constant in PROMPTS.items()}
    with concurrent.futures.ThreadPoolExecutor(args.workers) as workers:
        rows = list(workers.map(functools.partial(ask, llm=llm, prompts=prompts), todo))
    folder = common.RUNS / args.run
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "rebuild_probe.jsonl").write_text("".join(json.dumps(row) + "\n" for row in rows))
    summary(rows)
    common.usage_report(started, [llm])
    return 0


if __name__ == "__main__":
    sys.exit(main())
