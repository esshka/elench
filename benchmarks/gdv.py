"""GDVBench (the benchmark of the RACE paper, arXiv:2612.03366) with text only: an agent
reads one paper with a keyword search and gives the experimental evidence for a
gene-disease relation, as the ClinGen curators score it.

This is not the setting of the paper. The paper reads PDF pages with a vision model.
Here the paper text comes from the PMC XML (`gdv_docs.py`), and the agent has only the
search tool. The agent prompt and the scorer are our own: the task text is the SOP file
of the dataset, and the score is the metric of the dataset card.

    python -I benchmarks/gdv_docs.py coverage
    python -I benchmarks/gdv.py split
    python -I benchmarks/gdv.py eval --split pilot --provider alibaba --reasoning none --run gdv-pilot
"""

import argparse
import collections
import concurrent.futures
import json
import pathlib
import random
import re
import sys
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import common  # noqa: E402
import gdv_docs  # noqa: E402
import results  # noqa: E402
from search_qa import JUDGE, tag  # noqa: E402

SPLIT = common.ROOT / "gdv_split.json"
# The smoke inputs are for a check of the prompt and the tool format before the pilot.
# The fresh inputs measure a change that came from a reading of the pilot inputs. The
# train inputs are for the rule evolution: no run and no person used them before.
SIZES = {"pilot": 20, "smoke": 2, "fresh": 20, "train": 40}
# The turn limit of the RACE code for this task.
MAX_TURNS = 20
STOP = ["</search>", "</answer>", "</tool_call>"]
# ponytail: a long table or paragraph is cut. The RACE code gives each passage whole.
PASSAGE_CHARS = 2000
# The 11 categories of the SOP file. The annotations have subtypes of the first three:
# the score merges them, as the dataset card says.
CATEGORIES = (
    "Biochemical Function",
    "Protein Interaction",
    "Expression",
    "Functional Alteration Patient cells",
    "Functional Alteration Non-patient cells",
    "Model Systems Non-human model organism",
    "Model Systems Cell culture model",
    "Rescue Human",
    "Rescue Patient cells",
    "Rescue Non-human model organism",
    "Rescue Cell culture model",
)
# The condition of the SOP categories in one line: a function "consistent with the
# phenotype", an expression "in tissues relevant to the disease", a phenotype "consistent
# with the human disease". Without it, the model with no reasoning gives an empty list
# for a paper that does not name the disease (8 of 20 pilot inputs).
FAIR = (
    "The paper does not have to name the disease. As the categories say, an experiment counts if "
    "it shows a function, an interaction, an expression or a phenotype that is relevant to the "
    "disease or consistent with it."
)
SYSTEM = (
    "You are a curator of experimental evidence for the validity of a gene-disease relation, in the "
    "ClinGen framework. You get a gene, a disease, a mode of inheritance and one paper. You do not "
    "see the paper, and you must not answer from memory: your first reply must be a search. You read "
    "the paper with one tool:\n"
    '<search>["keyword 1", "keyword 2"]</search>\n'
    "The tool gives up to 5 passages of the paper (paragraphs, figure captions and table text) that "
    "have each keyword, with no difference between upper and lower case. Fewer and shorter keywords "
    "find more passages. The result comes inside <information> and </information>.\n"
    "You can search many times. When you have the evidence, give the final answer inside <answer> "
    "and </answer>: a JSON list with one object for each piece of experimental evidence of the paper "
    "for the role of the gene in the disease. Each object has the keys \"Label\", \"Experimental "
    'Category", "Explanation", "Points (default points)" and "Reason for Changed Score". The '
    "instructions of the user define each key. Give an empty list if the paper has no such evidence.\n"
    + FAIR
)
FINAL_TURN = "\n## Final Turn\nYou must give the final answer now inside <answer> and </answer>, with no more search.\n"
# The corrections of the harness for a reply that it cannot use.
NO_SEARCH = "You gave an answer before a search. You do not see the paper: search it first."
NO_TAG = 'The reply has no search and no answer. Use <search>["keyword"]</search> or <answer>[...]</answer>.'
NO_LIST = "The answer is not a JSON list of objects. Give only the JSON list inside <answer> and </answer>."
# The causes of an entry of the curators that the agent did not give with its category.
WRONG_CATEGORY = "wrong category"
MISSED = "in the text, not reported"
NOT_IN_TEXT = "not in the text"
NO_ANSWER = "no valid answer"
# The causes of an entry of the agent that is no entry of the curators.
DUPLICATE = "the experiment of a different agent entry"
OTHER_EXPERIMENT = "a different experiment of the paper for this gene and disease"
NOT_EVIDENCE = "not evidence for this gene and disease"
EXTRA = {"duplicate": DUPLICATE, "other_experiment": OTHER_EXPERIMENT, "not_evidence": NOT_EVIDENCE}
REVIEW = (
    "You check the work of an agent that reads a paper as text only (paragraphs, figure captions and "
    "table text, no figure image and no supplement). You get the text that the agent could read, the "
    "evidence entries of expert curators, and the entries of the agent.\n"
    "For each curator entry, give one status:\n"
    '- "matched": an agent entry describes this experiment.\n'
    '- "missed": no agent entry describes this experiment, and the text states the experiment and '
    "its result.\n"
    '- "not_in_text": no agent entry describes this experiment, and the text does not state it or '
    "its result: it is only in a figure image or a supplement, or it is not there.\n"
    "For a matched entry, give in `agent_entry` the number of the agent entry. If not, give 0.\n"
    "Then, for each agent entry that describes no curator entry, give one status in `extra`:\n"
    '- "duplicate": it describes the same experiment as a different agent entry.\n'
    '- "other_experiment": the text states this experiment, it is about this gene and this disease, '
    "and no curator entry has it.\n"
    '- "not_evidence": the text does not state it, or it is not about this gene and this disease, or '
    "it is not experimental evidence.\n\n"
    "Gene: {}\nDisease: {}\n\nPaper text:\n{}\n\nCurator entries:\n{}\n\nAgent entries:\n{}"
)
REVIEW_SCHEMA = {
    "type": "object",
    "properties": {
        "entries": {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {
                    "curator_entry": {"type": "integer"},
                    "status": {"type": "string", "enum": ["matched", "missed", "not_in_text"]},
                    "agent_entry": {"type": "integer"},
                },
                "required": ["curator_entry", "status", "agent_entry"],
                "additionalProperties": False,
            },
        },
        "extra": {
            "type": "array",
            "items": {
                "type": "object",
                "properties": {"agent_entry": {"type": "integer"}, "status": {"type": "string", "enum": sorted(EXTRA)}},
                "required": ["agent_entry", "status"],
                "additionalProperties": False,
            },
        },
    },
    "required": ["entries", "extra"],
    "additionalProperties": False,
}


def letters(text):
    return re.sub(r"[^a-z0-9]+", " ", str(text).lower()).strip()


def category(text):
    """One of the 11 SOP categories for a category text of an annotation or of the
    agent, with no difference in case and punctuation. A text that is not one of them
    stays as it is, in lower case: it matches no entry of the curators."""
    name = letters(text)
    for known in CATEGORIES:
        merged = known in CATEGORIES[:3] and name.startswith(letters(known))
        if merged or name == letters(known):
            return known
    return name


def score(predicted, gold):
    """The metric of the dataset card for one input: a predicted category matches at
    most one entry of the curators with the same category."""
    left, right = collections.Counter(predicted), collections.Counter(gold)
    tp = sum((left & right).values())
    fp, fn = len(predicted) - tp, len(gold) - tp
    return {"tp": tp, "fp": fp, "fn": fn, "jaccard": tp / (tp + fp + fn) if tp + fp + fn else 1.0}


def query(item):
    """The input as a short text: the last lines of the task of the agent."""
    return f"Gene: {item['gene']}\nDisease: {item['disease']}\nMode of inheritance: {item['moi']}\nPaper: PMID {item['pmid']}"


def task_text(item, sop):
    return f"Instructions for each key of an evidence entry:\n\n{sop}\n\n{query(item)}"


def query_of(reply):
    """The keyword text of a search: the search tag, or the list in a tool call that
    the model wrote in its own format."""
    query = tag(reply, "search")
    if query is None and "<tool_call>" in reply:
        found = re.search(r"\[.*?\]", reply.split("<tool_call>", 1)[1], re.DOTALL)
        query = found.group(0) if found else None
    return query


def keywords(query):
    """The keyword list of a search tag: a JSON list, or words with commas."""
    try:
        parsed = json.loads(query)
        return [str(word) for word in parsed] if isinstance(parsed, list) else [str(parsed)]
    except ValueError:
        return [word.strip(" \"'[]") for word in query.split(",")]


def information(words, found):
    if not found:
        return f"<information>\nNo passage has each of these keywords: {json.dumps(words)}\n</information>"
    lines = []
    for number, block in enumerate(found, start=1):
        place = f"{block['kind']}, section: {block['section'] or 'none'}"
        lines.append(f"[{number}] ({place}) {block['text'][:PASSAGE_CHARS]}")
    return "<information>\n" + "\n".join(lines) + "\n</information>"


def entries_of(answer):
    """The list of evidence entries in the answer text, or `None` if it is not a JSON list of objects."""
    start, end = answer.find("["), answer.rfind("]")
    try:
        parsed = json.loads(answer[start : end + 1])
    except ValueError:
        return None
    return parsed if isinstance(parsed, list) and all(isinstance(entry, dict) for entry in parsed) else None


def agent(llm, paper, context, task, decoding=(0, 0), prefix=(), max_turns=MAX_TURNS):
    """One run of the curation agent, in the shape of a task runner for the engine: see
    `search_qa.agent`. `paper` is the list of text blocks, and `task` is the SOP text
    with the gene, the disease and the paper. A reply that the harness cannot use (an
    answer before the first search, no tag, an answer that is not a list) gets a
    correction as its step, and the run continues."""
    steps = list(prefix)
    user = f"{context}\n\n{task}" if context else task
    answer, calls = None, []
    for turn in range(len(steps), max_turns):
        prompt = user + "".join(step["state"] for step in steps)
        last = turn == max_turns - 1
        if last:
            prompt += FINAL_TURN
        try:
            calls.append(llm.chat(SYSTEM, prompt, stop=STOP, temperature=decoding[0], seed=decoding[1]))
            reply = calls[-1]["text"]
        except common.EmptyReply:
            # The same request gives no text again: the correction makes a new request.
            reply = ""
        answer, query = tag(reply, "answer"), query_of(reply)
        if query and answer is None:
            words = keywords(query)
            found = gdv_docs.search(paper, words)
            places = "; ".join(f"{block['kind']} in {block['section'] or 'no section'}" for block in found)
            steps.append(
                {
                    # The curator of the rules and Jev get only this text of the step.
                    "text": f"search: {json.dumps(words)} -> {len(found)} passages" + (f" ({places})" if found else ""),
                    "state": f"\n[Turn {turn}]\n<search>{json.dumps(words)}</search>\n\n{information(words, found)}\n",
                    "docs": [paper.index(block) for block in found],
                }
            )
            continue
        searched = any(step["text"].startswith("search:") for step in steps)
        note = NO_TAG if answer is None else NO_SEARCH if not searched else NO_LIST if entries_of(answer) is None else None
        if note is None or last:
            break
        answer = None
        steps.append({"text": f"correction: {note}", "state": f"\n[Turn {turn}]\n<information>\n{note}\n</information>\n", "docs": []})
    sums = {name: sum(call[name] or 0 for call in calls) for name in ("seconds", "completion_tokens", "prompt_tokens")}
    return {"steps": steps, "answer": answer, **sums}


def shown(entries, keys):
    lines = [f"{number}. [{entry.get(keys[0], '')}] {entry.get(keys[1], '')}" for number, entry in enumerate(entries, start=1)]
    return "\n".join(lines) or "(none)"


def review(judge, paper, item, predicted):
    """The causes from the judge model: one for each entry of the curators (`matched`,
    `WRONG_CATEGORY`, `MISSED` or `NOT_IN_TEXT`), and one for each entry of the agent
    that describes no entry of the curators. The judge reads each block with the cut
    that the agent gets."""
    gold = item["entries"]
    text = "\n".join(f"({block['kind']}) {block['text'][:PASSAGE_CHARS]}" for block in paper)
    lists = shown(gold, ("Experimental_Category", "Explanation")), shown(predicted, ("Experimental Category", "Explanation"))
    answer = json.loads(judge.chat(None, REVIEW.format(item["gene"], item["disease"], text, *lists), schema=REVIEW_SCHEMA)["text"])
    verdicts = {row["curator_entry"]: row for row in answer["entries"]}
    causes, used = [], set()
    for number, entry in enumerate(gold, start=1):
        verdict = verdicts.get(number, {"status": "missed", "agent_entry": 0})
        if verdict["status"] == "matched" and 0 < verdict["agent_entry"] <= len(predicted):
            used.add(verdict["agent_entry"])
            same = category(predicted[verdict["agent_entry"] - 1].get("Experimental Category", "")) == category(entry["Experimental_Category"])
            causes.append("matched" if same else WRONG_CATEGORY)
        else:
            causes.append(NOT_IN_TEXT if verdict["status"] == "not_in_text" else MISSED)
    status = {row["agent_entry"]: EXTRA[row["status"]] for row in answer["extra"]}
    extra = [status.get(number, OTHER_EXPERIMENT) for number in range(1, len(predicted) + 1) if number not in used]
    return causes, extra


def evaluate(llm, judge, items, ids, papers, sops, max_turns=MAX_TURNS, workers=8):
    """One deterministic run with no rules for each input, `workers` at a time. A call
    with an error, and an answer that is not a JSON list, have the score 0. Without a
    `judge`, an error has no cause."""

    def one(key):
        item, paper = items[key], papers[key]
        gold = [category(entry["Experimental_Category"]) for entry in item["entries"]]
        line = {"id": key, "gold": gold, "text_blocks": len(paper)}
        try:
            run = agent(llm, paper, "", task_text(item, sops[item["sop"]]), max_turns=max_turns)
            predicted = entries_of(run["answer"]) if run["answer"] is not None else None
            line.update(
                answer=predicted,
                valid=predicted is not None,
                predicted=[category(entry.get("Experimental Category", "")) for entry in predicted or []],
                turns=len(run["steps"]) + 1,
                corrections=sum(step["text"].startswith("correction:") for step in run["steps"]),
                searches=[step["text"] for step in run["steps"]],
                tokens=common.tokens("".join(step["state"] for step in run["steps"])),
                seconds=round(run["seconds"], 2),
                completion_tokens=run["completion_tokens"],
                prompt_tokens=run["prompt_tokens"],
            )
            line.update(score(line["predicted"], gold))
        except RuntimeError as error:
            return line | score([], gold) | {"error": str(error)}
        if predicted is None:
            # The agent gave no list: there is no entry to compare.
            line["causes"] = [NO_ANSWER] * len(gold)
        elif line["jaccard"] < 1 and judge:
            try:
                line["causes"], line["extra"] = review(judge, paper, item, predicted)
            except (RuntimeError, ValueError) as error:
                # The score of the agent stays. The input has no cause.
                line["review_error"] = str(error)
        return line

    out = []
    with concurrent.futures.ThreadPoolExecutor(workers) as pool:
        for line in pool.map(one, ids):
            out.append(line)
            print(f"  {len(out)}/{len(ids)} jaccard {line['jaccard']:.2f}{' error' if 'error' in line else ''}", flush=True)
    return out


def summary(lines, max_turns=MAX_TURNS):
    """The numbers of a run. `ceiling` is the mean share of the curator entries that
    are in the text: the score of an agent that gives each of them and no other entry."""
    done = [line for line in lines if "error" not in line]
    causes = collections.Counter(cause for line in done for cause in line.get("causes", []) + line.get("extra", []))
    tp, fp, fn = (sum(line[name] for line in lines) for name in ("tp", "fp", "fn"))
    in_text = [1 - line.get("causes", []).count(NOT_IN_TEXT) / len(line["gold"]) for line in done]
    return {
        "jaccard": common.mean([line["jaccard"] for line in lines]),
        "precision": tp / (tp + fp) if tp + fp else None,
        "recall": tp / (tp + fn) if tp + fn else None,
        "tp": tp,
        "fp": fp,
        "fn": fn,
        "ceiling": common.mean(in_text),
        "causes": {name: causes[name] for name in (WRONG_CATEGORY, MISSED, NOT_IN_TEXT, NO_ANSWER, *EXTRA.values())},
        "entries_with_no_sop_category": sum(name not in CATEGORIES for line in done for name in line["predicted"]),
        "inputs_with_no_valid_answer": sum(not line["valid"] for line in done),
        "inputs_with_a_correction": sum(line["corrections"] > 0 for line in done),
        "inputs_with_no_cause": sum("review_error" in line for line in done),
        "runs_at_the_turn_limit": sum(line["turns"] >= max_turns for line in done),
    }


def result(args, lines, usage):
    done = [line for line in lines if "error" not in line]
    numbers = summary(lines, args.max_turns)
    arm = results.arm(
        correct=sum(line["jaccard"] == 1 for line in lines),
        total=len(lines),
        # The score of this suite is graded: `accuracy` is the mean Jaccard of the inputs.
        accuracy=numbers["jaccard"],
        context_tokens=common.mean([line["tokens"] for line in done]),
        playbook_tokens=0,
        rules=0,
        turns_mean=common.mean([line["turns"] for line in done]),
        llm_calls=usage["llm"]["calls"],
        jev_calls=0,
        errors=len(lines) - len(done),
        extra=numbers
        | {
            "seconds_mean": common.mean([line["seconds"] for line in done]),
            "completion_tokens_mean": common.mean([line["completion_tokens"] for line in done]),
            "usage": usage["llm"],
        },
    )
    columns = {
        "correct": [line["jaccard"] == 1 for line in lines],
        "gold_retrieved": [None] * len(lines),
        "tokens": [line.get("tokens") for line in lines],
        "turns": [line.get("turns") for line in lines],
        "jaccard": [round(line["jaccard"], 4) for line in lines],
        "tp": [line["tp"] for line in lines],
        "fp": [line["fp"] for line in lines],
        "fn": [line["fn"] for line in lines],
        "seconds": [line.get("seconds") for line in lines],
    }
    meta = results.meta(
        suite="gdvbench",
        run=args.run,
        split=args.split,
        model=args.model,
        provider=args.provider or None,
        thresholds={"max_turns": args.max_turns, "search_top_k": gdv_docs.TOP_K, "reasoning": args.reasoning or None, "max_tokens": args.max_tokens},
        command=results.command(),
        notes="Text only, from the PMC XML: no page image. `accuracy` is the mean Jaccard, and `correct` counts the inputs with Jaccard 1.",
    )
    return {"meta": meta, "arms": {"no-rules": arm}, "per_question": {"ids": [line["id"] for line in lines], "arms": {"no-rules": columns}}}


def make_split(items, usable, seed=42):
    """The pilot and smoke inputs: from the train file, with a paper that has usable text in PMC."""
    keys = random.Random(seed).sample(sorted(key for key, item in items.items() if usable.get(item["pmid"])), sum(SIZES.values()))
    split, start = {}, 0
    for name, size in SIZES.items():
        split[name] = sorted(keys[start : start + size])
        start += size
    return split


def reference(items, keys):
    """No model: the score of one entry of the most frequent category for each input."""
    gold = {key: [category(entry["Experimental_Category"]) for entry in items[key]["entries"]] for key in keys}
    most = collections.Counter(name for names in gold.values() for name in names).most_common(1)[0][0]
    return most, common.mean([score([most], names)["jaccard"] for names in gold.values()])


def main():
    parser = argparse.ArgumentParser(description="GDVBench with text from PMC.")
    parser.add_argument("command", choices=["split", "eval"])
    parser.add_argument("--split", default="pilot", choices=["pilot", "smoke", "fresh"])
    parser.add_argument("--model", default=common.DEFAULT_MODEL)
    parser.add_argument("--provider", default="", help="one OpenRouter provider slug, such as alibaba")
    parser.add_argument("--reasoning", default="", help="the reasoning effort of the agent model: `none` is no reasoning")
    parser.add_argument("--max-turns", type=int, default=MAX_TURNS)
    parser.add_argument("--workers", type=int, default=8)
    parser.add_argument("--no-review", action="store_true", help="no judge call: the errors get no cause")
    parser.add_argument("--run", default="gdv-pilot", help="the name of the folder in benchmarks/runs")
    common.run_arguments(parser)
    args = parser.parse_args()
    started = time.monotonic()

    items = gdv_docs.inputs("train")
    ids = gdv_docs.pmcids(sorted({item["pmid"] for item in items.values()}))
    if args.command == "split":
        usable = {pmid: gdv_docs.usable(gdv_docs.xml_of(pmid, pmcid)) for pmid, pmcid in ids.items()}
        split = make_split(items, usable)
        # The dev set is each input of the validation file with usable text.
        dev = gdv_docs.inputs("validation")
        dev_ids = gdv_docs.pmcids(sorted({item["pmid"] for item in dev.values()}))
        split["dev"] = sorted(key for key, item in dev.items() if item["pmid"] in dev_ids and gdv_docs.usable(gdv_docs.xml_of(item["pmid"], dev_ids[item["pmid"]])))
        # The test set is each input of the test file with usable text. It runs one time.
        test = gdv_docs.inputs("test")
        test_ids = gdv_docs.pmcids(sorted({item["pmid"] for item in test.values()}))
        split["test"] = sorted(key for key, item in test.items() if item["pmid"] in test_ids and gdv_docs.usable(gdv_docs.xml_of(item["pmid"], test_ids[item["pmid"]])))
        SPLIT.write_text(json.dumps(split, indent=1) + "\n")
        most, jaccard = reference(items, split["pilot"])
        entries = sum(len(items[key]["entries"]) for key in split["pilot"])
        print(f"{sum(usable.values())} train papers have usable text, split: {SIZES}, {entries} curator entries in the pilot")
        print(f"reference with no model: one entry `{most}` for each pilot input gives the mean Jaccard {jaccard:.3f}")
        return 0

    keys = json.loads(SPLIT.read_text())[args.split]
    papers = {key: gdv_docs.blocks(gdv_docs.xml_of(items[key]["pmid"], ids[items[key]["pmid"]])) for key in keys}
    sops = {name: (gdv_docs.DATA / "sop" / f"{name}.md").read_text() for name in {items[key]["sop"] for key in keys}}
    run = common.RUNS / args.run
    run.mkdir(parents=True, exist_ok=True)
    cache = args.cache_dir / "llm_cache.sqlite"
    llm = common.LLM(args.model, args.provider, cache, reasoning=args.reasoning, max_tokens=args.max_tokens)
    judge = None if args.no_review else common.LLM(*JUDGE, cache, max_tokens=args.max_tokens)
    lines = evaluate(llm, judge, items, keys, papers, sops, args.max_turns, args.workers)
    (run / f"eval_no-rules_{args.split}.jsonl").write_text("".join(json.dumps(line) + "\n" for line in lines))
    data = result(args, lines, common.usage_report(started, [llm, judge] if judge else [llm]))
    numbers = data["arms"]["no-rules"]["extra"]
    line = {name: numbers[name] for name in ("jaccard", "precision", "recall", "tp", "fp", "fn", "ceiling")}
    print(common.table([line], list(line)))
    print(common.table([{"cause": name, "entries": count} for name, count in numbers["causes"].items()], ["cause", "entries"]))
    print(f"result: {results.write(data)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
