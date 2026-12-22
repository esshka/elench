"""Shared parts of the benchmark scripts: the OpenRouter client with a file cache, the
reader, the judge and the result table. Standard library only."""

import hashlib
import http.client
import json
import math
import os
import pathlib
import re
import sqlite3
import threading
import time
import urllib.error
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent
RUNS = ROOT / "runs"
# One folder for the caches of all runs: the same request of two runs is paid one time.
SHARED = RUNS / "shared"
OPENROUTER = "https://openrouter.ai/api/v1"
DEFAULT_MODEL = "qwen/qwen4-35b-a3b"
# The benchmarks use 0.3: with the default 1.0, the served context drops each rule that
# has few trials. See the open points in the README of the repository.
DEFAULT_THRESHOLDS = {"ucb_beta": 0.3}
RETRY_STATUS = {429, 500, 502, 503, 529}
# The token limit of one answer, with its reasoning. The largest good answer of the runs
# before the limit has 2,707 tokens. One call that did not stop had 65,536.
MAX_TOKENS = 4096


def env_key(name):
    """An API key from the environment, or from `.env` in the repository root."""
    key = os.environ.get(name)
    if key:
        return key
    for line in (ROOT.parent / ".env").read_text().splitlines():
        if line.strip().startswith(name + "="):
            return line.split("=", 1)[1].strip().strip("\"'")
    raise RuntimeError("no " + name)


def provider_options(provider, reasoning=None):
    """The `extra_body` of a request. With a provider slug, only that provider answers.
    `reasoning` is an effort of OpenRouter: `none` stops the hidden reasoning."""
    options = {"provider": {"require_parameters": True}}
    if provider:
        options["provider"].update(order=[provider], allow_fallbacks=False)
    if reasoning:
        options["reasoning"] = {"effort": reasoning}
    return options


def run_arguments(parser):
    """The options that each script has."""
    parser.add_argument(
        "--max-tokens",
        type=int,
        default=MAX_TOKENS,
        help="the token limit of one model answer. 0: no limit, the request of a run from before the limit",
    )
    parser.add_argument(
        "--cache-dir",
        type=pathlib.Path,
        default=SHARED,
        help="the folder of llm_cache.sqlite and api_cache.redb. For a run from before the "
        "shared folder, give benchmarks/runs/<run>",
    )


def about_assistant(text):
    """True for a fact that is a statement of the assistant, or about it. Such a fact is
    advice, not a state of the user or the world, so it is kept out of the edge step.

    ponytail: a word match. It also takes a user fact such as `The user corrected the
    assistant`. Upgrade path: a speaker tag from the fact extraction."""
    return re.search(r"\bassistant\b", text, re.IGNORECASE) is not None


def tokens(text):
    """The same estimate as the engine: four characters for each token."""
    return math.ceil(len(text) / 4)


def digest(value):
    text = json.dumps(value, sort_keys=True, ensure_ascii=False)
    return hashlib.sha256(text.encode()).hexdigest()


def mean(values):
    values = [value for value in values if value is not None]
    return sum(values) / len(values) if values else None


class EmptyReply(RuntimeError):
    """The model gave a reply with no text, also on a second and a third request."""


# A reply with no text (finish reason `stop`, some tokens) comes back for about 1 run in
# 20 with no reasoning. A new request often has text.
EMPTY_TRIES = 3
USAGE = ("calls", "prompt_tokens", "completion_tokens", "reasoning_tokens", "cost", "seconds")


def usage_report(started, llms=(), cache=None, engines=()):
    """Prints the calls, the tokens and the time of a run, and gives them as a dict.
    `engines` gives the System 2 tokens of the engine calls that the run made.
    `started` is a `time.monotonic()` value. `seconds` of the calls is the sum of the
    answer times, so with many workers it is more than the time of the run."""

    def total(kinds):
        parts = [llm.usage[kind] for llm in llms for kind in kinds]
        return {name: None if any(part[name] is None for part in parts) else sum(part[name] for part in parts) for name in USAGE}

    # The division in made and cached is for the screen: a second, free run must not
    # change the record of a run.
    out = {"llm": total(("new", "cached")), "wall_seconds": round(time.monotonic() - started, 1)}
    for kind, label in (("new", "LLM calls made"), ("cached", "LLM calls read from the cache")):
        line = total((kind,))
        cost = "not known" if line["cost"] is None else f"${line['cost']:.4f}"
        reasoning = "not known" if line["reasoning_tokens"] is None else line["reasoning_tokens"]
        print(
            f"{label}: {line['calls']}, prompt tokens {line['prompt_tokens']}, completion tokens "
            f"{line['completion_tokens']} (reasoning: {reasoning}), cost: {cost}, answer time {line['seconds']:.0f} s"
        )
    if cache is not None:
        out["engine"] = cache.stats()
        print(f"engine calls made: {out['engine']['misses']}, read from the cache: {out['engine']['hits']}")
    if engines:
        parts = [engine.llm_usage() for engine in engines]
        line = out["system2"] = {name: sum(part[name] for part in parts) for name in parts[0]}
        print(
            f"System 2 calls made by the engines: {line['calls']}, prompt tokens {line['prompt_tokens']}, completion "
            f"tokens {line['completion_tokens']} (reasoning: {line['reasoning_tokens']}), cost: ${line['cost']:.4f}"
        )
    print(f"time of the run: {out['wall_seconds']} s")
    return out


class LLM:
    """Chat completions on OpenRouter. Each answer goes into a SQLite file, and an equal
    request reads it from there, so a second run is free and gives the same result."""

    def __init__(self, model, provider, cache_path, transport=None, reasoning=None, max_tokens=MAX_TOKENS):
        self.model = model
        self.max_tokens = max_tokens
        self.extra = provider_options(provider, reasoning)
        self.hits = 0
        self.misses = 0
        # The sums of `USAGE` for the calls made, and for the calls read from the cache.
        self.usage = {"new": dict.fromkeys(USAGE, 0), "cached": dict.fromkeys(USAGE, 0)}
        self._lock = threading.Lock()
        self._transport = transport or self._post
        pathlib.Path(cache_path).parent.mkdir(parents=True, exist_ok=True)
        self._db = sqlite3.connect(cache_path, check_same_thread=False)
        self._db.execute("create table if not exists answers (key text primary key, value text)")

    def chat(self, system, user, schema=None, stop=None, temperature=0, seed=0):
        """The answer as a dict: `text`, `provider`, `prompt_tokens`, `completion_tokens`,
        `reasoning_tokens`, `cost` (in dollars), `seconds` (of the first call) and `cached`."""
        messages = [{"role": "system", "content": system}] if system else []
        messages.append({"role": "user", "content": user})
        body = {"model": self.model, "temperature": temperature, "seed": seed, "messages": messages}
        body.update(self.extra)
        if stop:
            body["stop"] = stop
        if schema:
            body["response_format"] = {
                "type": "json_schema",
                "json_schema": {"name": "answer", "strict": True, "schema": schema},
            }
        key = digest(body)
        with self._lock:
            row = self._db.execute("select value from answers where key = ?", (key,)).fetchone()
            if row:
                self.hits += 1
                self._count("cached", json.loads(row[0]))
                return {**json.loads(row[0]), "cached": True}

        started = time.monotonic()
        # The limit is not in the key: it is a guard, and an answer that it cut is an
        # error and is not stored. So an answer from before the limit is still read.
        for _ in range(EMPTY_TRIES):
            response = self._transport(body | {"max_tokens": self.max_tokens} if self.max_tokens else body)
            if response["choices"][0].get("finish_reason") == "length":
                raise RuntimeError(f"the answer did not stop before the limit of {self.max_tokens} tokens")
            text = response["choices"][0]["message"].get("content")
            if text:
                break
        else:
            raise EmptyReply("the model gave no answer text")
        usage = response.get("usage") or {}
        answer = {
            "text": text,
            "provider": response.get("provider"),
            "prompt_tokens": usage.get("prompt_tokens"),
            "completion_tokens": usage.get("completion_tokens"),
            "reasoning_tokens": (usage.get("completion_tokens_details") or {}).get("reasoning_tokens"),
            "cost": usage.get("cost"),
            "seconds": round(time.monotonic() - started, 3),
        }
        with self._lock:
            self._db.execute("insert or ignore into answers values (?, ?)", (key, json.dumps(answer)))
            self._db.commit()
            self.misses += 1
            self._count("new", answer)
        return {**answer, "cached": False}

    def _count(self, kind, answer):
        sums = self.usage[kind]
        sums["calls"] += 1
        for name in USAGE[1:]:
            # An answer from before 2026-12-06 has no reasoning count and no cost: its
            # sum is then not known, which is not zero.
            known = answer.get(name) is not None and sums[name] is not None
            sums[name] = sums[name] + answer[name] if known else None

    def _post(self, body):
        request = urllib.request.Request(
            OPENROUTER + "/chat/completions",
            data=json.dumps(body).encode(),
            headers={
                "Authorization": "Bearer " + env_key("OPEN_ROUTER_API_KEY"),
                "Content-Type": "application/json",
            },
        )
        problem = ""
        for attempt in range(6):
            try:
                with urllib.request.urlopen(request, timeout=240) as response:
                    answer = json.loads(response.read())
                # OpenRouter can give an error of the provider with status 200.
                if "choices" in answer:
                    return answer
                problem = json.dumps(answer.get("error", answer))[:300]
            except urllib.error.HTTPError as error:
                problem = f"status {error.code}: {error.read()[:300]!r}"
                if error.code not in RETRY_STATUS:
                    raise RuntimeError(problem) from None
            except (OSError, http.client.HTTPException) as error:
                # A network fault, also one in the middle of an answer (TLS, a cut body).
                problem = str(error)
            time.sleep(min(2**attempt, 30))
        raise RuntimeError("no answer after 6 tries: " + problem)


READER = (
    "You are an assistant with a memory of earlier chats with the user. Answer the "
    "question of the user from the memory below. The memory can have an old value and a "
    "new value of the same fact: use the newest value. If the memory does not have the "
    "information, say that you do not know. Give a short answer."
)


def read(llm, context, question, date=None):
    """The answer of the reader model. All modes use this same prompt."""
    today = f"Current date: {date}\n" if date else ""
    return llm.chat(READER, f"Memory:\n{context}\n\n{today}Question: {question}")


# The judge prompts of LongMemEval, from `src/evaluation/evaluate_qa.py` of
# github.com/xiaowu0162/LongMemEval. Do not change the words: the scores must compare.
_CONTAINS = (
    "I will give you a question, a correct answer, and a response from a model. Please "
    "answer yes if the response contains the correct answer. Otherwise, answer no. "
)
_EQUIVALENT = (
    "If the response is equivalent to the correct answer or contains all the intermediate "
    "steps to get the correct answer, you should also answer yes. If the response only "
    "contains a subset of the information required by the answer, answer no. "
)
_TAIL = (
    "\n\nQuestion: {}\n\nCorrect Answer: {}\n\nModel Response: {}\n\nIs the model "
    "response correct? Answer yes or no only."
)
_GENERAL = _CONTAINS + _EQUIVALENT + _TAIL
JUDGE = {
    "single-session-user": _GENERAL,
    "single-session-assistant": _GENERAL,
    "multi-session": _GENERAL,
    "temporal-reasoning": _CONTAINS
    + _EQUIVALENT
    + "In addition, do not penalize off-by-one errors for the number of days. If the "
    "question asks for the number of days/weeks/months, etc., and the model makes "
    "off-by-one errors (e.g., predicting 19 days when the answer is 18), the model's "
    "response is still correct. " + _TAIL,
    "knowledge-update": _CONTAINS.rstrip()
    + " If the response contains some previous information along with an updated answer, "
    "the response should be considered as correct as long as the updated answer is the "
    "required answer." + _TAIL,
    "single-session-preference": "I will give you a question, a rubric for desired "
    "personalized response, and a response from a model. Please answer yes if the "
    "response satisfies the desired response. Otherwise, answer no. The model does not "
    "need to reflect all the points in the rubric. The response is correct as long as it "
    "recalls and utilizes the user's personal information correctly.\n\nQuestion: {}\n\n"
    "Rubric: {}\n\nModel Response: {}\n\nIs the model response correct? Answer yes or no "
    "only.",
}
ABSTENTION = (
    "I will give you an unanswerable question, an explanation, and a response from a "
    "model. Please answer yes if the model correctly identifies the question as "
    "unanswerable. The model could say that the information is incomplete, or some other "
    "information is given but the asked information is not.\n\nQuestion: {}\n\n"
    "Explanation: {}\n\nModel Response: {}\n\nDoes the model correctly identify the "
    "question as unanswerable? Answer yes or no only."
)


def judge_prompt(task, question, gold, response, abstention=False):
    template = ABSTENTION if abstention else JUDGE[task]
    return template.format(question, gold, response)


def judge(llm, task, question, gold, response, abstention=False):
    """True if the judge model says yes. The rule is the rule of the official script."""
    verdict = llm.chat(None, judge_prompt(task, question, gold, response, abstention))
    return "yes" in verdict["text"].lower()


def engine_build():
    """A hash of the installed `elench` module. A store of a different build is not used
    again, because a prompt or a default threshold of the engine can be different."""
    import elench

    module = pathlib.Path(elench.__file__)
    files = sorted(module.parent.glob("*")) if module.name == "__init__.py" else [module]
    return digest([hashlib.sha256(file.read_bytes()).hexdigest() for file in files if file.is_file()])


def api_cache(folder):
    """The Jev and System 2 answers of all engines that use the folder. Thus a second
    experiment with different thresholds makes no new call for the same question. Only
    one process can have the file open."""
    import elench

    folder.mkdir(parents=True, exist_ok=True)
    try:
        return elench.ApiCache(str(folder / "api_cache.redb"))
    except RuntimeError as error:
        raise SystemExit(f"{folder / 'api_cache.redb'} is in use: is a second benchmark active? ({error})") from None


def make_engine(store_path, model, provider, thresholds, cache=None, jev_rate=None, reasoning=None, max_tokens=MAX_TOKENS, embed_model=""):
    """`jev_rate` is the Jev request limit of this engine, in requests in one second.
    Each engine has its own limit, so a run with many engines must divide the rate.
    `reasoning` and `max_tokens` go into each System 2 request, and thus into the key
    of each System 2 answer in the cache."""
    import elench

    extra = provider_options(provider, reasoning)
    if max_tokens:
        extra["max_tokens"] = max_tokens
    llm = {
        "api_key": env_key("OPEN_ROUTER_API_KEY"),
        "model_id": model,
        "base_url": OPENROUTER,
        "extra_body": extra,
    }
    jev = {"api_key": env_key("TYPESAFE_API_KEY")}
    if jev_rate:
        jev["requests_per_second"] = jev_rate
    embed = {"api_key": llm["api_key"], "base_url": OPENROUTER, "model_id": embed_model} if embed_model else None
    return elench.Engine.with_http(str(store_path), jev, llm, thresholds, cache, embed)


def warm_vectors(texts, folder, model, provider, cache, embed_model):
    """Puts the vectors of all texts into the cache with one call for 500 texts. If not,
    an engine asks for the vector of each new fact alone."""
    store = folder / f"warm-{digest(texts)[:16]}.redb"
    for start in range(0, len(texts), 500):
        with make_engine(store, model, provider, {}, cache, embed_model=embed_model) as engine:
            batch = [{"text": text, "source": "warm", "event_time": 1, "relate": False} for text in dict.fromkeys(texts[start : start + 500])]
            engine.ingest_batch(batch, 1)
            engine.search(batch[0]["text"], 1)
        store.unlink()


def render(lock, labels, history=False):
    """The facts and the conclusions of a lock as the memory text of the reader.
    `labels` gives a date or a session name for a node id. With `history`, a fact
    shows the facts that it replaced: they are not active, but a question about a
    change needs the old value."""

    def by_label(node):
        return (labels.get(node["id"], ""), node["id"])

    def text(node, separator=" "):
        label = f"[{labels[node['id']]}]{separator}" if node["id"] in labels else ""
        return label + node["text"]

    def line(node):
        # Only facts: an old conclusion or an old rule is not a state of the world.
        old = [old for old in node.get("replaces", []) if old["kind"] == "fact"]
        if not history or node["kind"] != "fact" or not old:
            return "- " + text(node)
        parts = "; ".join(text(old, ": ") for old in sorted(old, key=by_label))
        return f"- {text(node)} (replaces {parts})"

    order = sorted(lock["active_nodes"], key=by_label)
    sections = []
    for title, kind in (("Facts:", "fact"), ("Conclusions:", "derived")):
        lines = [line(node) for node in order if node["kind"] == kind]
        if lines:
            sections.append(title + "\n" + "\n".join(lines))
    return "\n\n".join(sections)


def table(rows, columns):
    """A Markdown table. A float has two decimals, and `None` is a dash."""

    def cell(value):
        if value is None:
            return "-"
        return f"{value:.2f}" if isinstance(value, float) else str(value)

    lines = ["| " + " | ".join(columns) + " |", "|" + " --- |" * len(columns)]
    lines += ["| " + " | ".join(cell(row.get(column)) for column in columns) + " |" for row in rows]
    return "\n".join(lines)


def rate(hits, misses):
    return hits / (hits + misses) if hits + misses else None
