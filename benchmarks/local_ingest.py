"""Local document ingestion for the offline experiment. No expected edges or model calls."""

import re
from dataclasses import dataclass
from functools import lru_cache

STOP = set("a an the of is are was were now to on for as and in at by with from s".split())


@lru_cache(maxsize=8192)
def words(text):
    return frozenset(re.findall(r"\w+", text.casefold())) - STOP


def overlap(a, b):
    left, right = words(a), words(b)
    return 2 * len(left & right) / max(1, len(left) + len(right))


@lru_cache(maxsize=8192)
def field(text):
    """Read a single owner, attribute and value. Unknown syntax gives no field."""
    text = text.strip().casefold().rstrip(".")
    match = re.fullmatch(r"(\w+)(?:\.|'s )(\w+)(?:\s*=\s*| is (?:now )?)(.+)", text)
    if match:
        return match[1], match[2], match[3]
    match = re.fullmatch(r"(?:the )?(\w+) of (\w+) is (?:now )?(.+)", text)
    if match:
        return match[2], match[1], match[3]
    return None


def similarity(a, b, parse):
    if parse and (x := field(a)) and (y := field(b)):
        return float(x[:2] == y[:2])
    return overlap(a, b)


def relation(a, b, parse, later):
    if similarity(a, b, parse) < 0.55:
        return None
    if parse and field(a) and field(b):
        equal = field(a) == field(b)
    else:
        equal = words(a) == words(b)
    if equal:
        return "Supports"
    return "Supersedes" if later else "Contradicts"


def dependencies(text, facts, notes, parse):
    content = text.partition(":")[2] or text
    if parse:
        refs = set()
        for key, fact in facts.items():
            if x := field(fact):
                owner, attr, _ = x
                if re.search(rf"\b{owner}(?:\.|'s ){attr}\b|\b{attr} of {owner}\b", content.casefold()):
                    refs.add(key)
        for key, note in notes.items():
            name, colon, _ = note.partition(":")
            if colon and name.casefold() in words(content):
                refs.add(key)
        if refs:
            return sorted(refs)
    ranked = sorted((-overlap(text, value), key) for key, value in (facts | notes).items())
    return [key for score, key in ranked[:2] if score < 0]


@dataclass(frozen=True)
class Document:
    source: str
    mode: str
    text: str


def owner(text):
    match = re.search(r"(?:^|\bof )([Tt]he user|(?!(?:The|One|Each|A)\b)[A-Z][a-z]+)\b", text)
    return match[1].casefold() if match else None


def predict(history, parse, guarded=False):
    """Process each revision in order. Unchanged lines keep their old identity."""
    current, notes, seen = {}, {}, {}
    for time, documents in enumerate(history, 1):
        revision = dict(time=time, facts=[], links=[], notes=[], removed=[])
        for doc in documents:
            lines = {
                line.strip(): f"{time}/{doc.source}/{i}"
                for i, line in enumerate(doc.text.splitlines())
                if line.strip()
            }
            if doc.mode == "notes":
                facts = {key: text for (_, text), key in current.items()}
                for text, key in lines.items():
                    deps = sorted(facts | notes) if guarded else dependencies(text, facts, notes, parse)
                    if deps:
                        revision["notes"].append((key, text, deps))
                        notes[key] = text
                continue

            assert doc.mode in ("snapshot", "append")
            old = {text: key for (source, text), key in current.items() if source == doc.source}
            added = {text: key for text, key in lines.items() if text not in old}
            # A snapshot can retract a line. An addendum must find a match on its own.
            candidates = old if doc.mode == "append" else {t: k for t, k in old.items() if t not in lines}
            choices = sorted(
                (-similarity(a, b, parse), a, b)
                for a in added
                for b in candidates
                if not guarded or owner(a) == owner(b)
                if relation(a, b, parse, later=True) == "Supersedes"
            )
            used, replaced = set(), set()
            for _, a, b in choices:
                if a not in used and b not in replaced:
                    revision["links"].append((added[a], candidates[b], "Supersedes"))
                    used.add(a)
                    replaced.add(b)
            for text, key in candidates.items():
                if text in replaced or doc.mode == "snapshot":
                    del current[doc.source, text]
                    if text not in replaced:
                        revision["removed"].append(key)
            for text, key in added.items():
                revision["facts"].append((key, doc.source, text))
                for (source, other), peer in current.items():
                    if source != doc.source and seen[peer] == time:
                        if kind := relation(text, other, parse, later=False):
                            revision["links"].append((key, peer, kind))
                current[doc.source, text] = key
                seen[key] = time
        yield revision
