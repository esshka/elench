"""Document histories and separate reference graphs for the local ingest experiment."""

import json
import pathlib
import random
from collections import defaultdict
from dataclasses import dataclass, field

from local_ingest import Document

ROOT = pathlib.Path(__file__).resolve().parent


@dataclass
class Case:
    name: str
    group: str
    history: list = field(default_factory=list)
    expected: list = field(default_factory=list)
    ids: dict = field(default_factory=dict)

    def revision(self, docs, links):
        """Map private names to line occurrences. Only the documents go to predict()."""
        documents = []
        edges = set(self.expected[-1]["edges"]) if self.expected else set()
        for source, mode, rows in docs:
            documents.append(Document(source, mode, "\n".join(text for _, text in rows)))
            for i, (name, _) in enumerate(rows):
                self.ids.setdefault(name, f"{len(self.history) + 1}/{source}/{i}")
        self.history.append(documents)
        for kind, a, b in links:
            edges.add((kind, self.ids[a] if a else "", self.ids[b]))
        dead = {b for kind, _, b in edges if kind in ("Supersedes", "Retract")}
        notes = {a for kind, a, _ in edges if kind == "DependsOn"}
        dirty = set()
        while True:
            more = {a for kind, a, b in edges if kind == "DependsOn" and b in dead | dirty}
            if more <= dirty:
                break
            dirty |= more
        self.expected.append(
            dict(edges=edges, facts=set(self.ids.values()) - dead - notes, dirty=dirty, dead=dead)
        )


def snapshots(group, number):
    rng = random.Random(f"docs/{number}")
    a, b, c = rng.sample("Nora Paul Mia Tom Lena Anna Leon Adam".split(), 3)
    x, y, z = rng.sample("Paris Berlin Lisbon Rome Vienna Warsaw Prague".split(), 3)
    case = Case(f"{group}-{number}", group)

    def line(person, attr, value, variant=0):
        if group == "fields":
            return f"{person}.{attr} = {value}"
        if group == "sentences" or variant == 0:
            if (number + variant) % 2:
                return f"{person}'s {attr} is {value}."
            return f"The {attr} of {person} is {value}."
        forms = {
            "office": [f"{person} works in {value}.", f"{value} hosts the branch where {person} works."],
            "team": [f"{value} has {person} on staff.", f"{person} joined {value}."],
            "phone": [f"Call {person} at {value}.", f"Dial {value} to reach {person}."],
        }
        return forms[attr][(number + variant) % 2]

    primary = {
        "office": line(a, "office", x),
        "team": line(a, "team", "North"),
        "phone": line(a, "phone", 430),
        "other": line(b, "office", x),
        "unit": line(b, "team", "North"),
        "third": line(c, "office", y),
        "third-unit": line(c, "team", "South"),
    }
    peer = [("copy", line(b, "office", x, 1)), ("conflict", line(c, "office", z, 1))]
    if group == "fields":
        notes = [
            ("plan", f"Trip: check {a}.office and {a}.team"),
            ("next", f"Dispatch: use Trip and {a}.phone"),
            ("stable", f"Audit: check {c}.team and {b}.team"),
            ("call", f"Call: use {a}.phone"),
        ]
    elif group == "sentences":
        notes = [
            ("plan", f"Trip: check {a}'s office and {a}'s team."),
            ("next", f"Dispatch: use Trip and the phone of {a}."),
            ("stable", f"Audit: check {c}'s team and {b}'s team."),
            ("call", f"Call: use {a}'s phone."),
        ]
    else:
        notes = [
            ("plan", f"Trip: send the North group to {x} for {a}."),
            ("next", f"Dispatch: call {a} on 430 to arrange the trip."),
            ("stable", f"Audit: compare {b} in North with {c} in South."),
            ("call", f"Call: reach {a} on 430."),
        ]
    links = [("Supports", "copy", "other"), ("Contradicts", "conflict", "third")]
    for name, inputs in [
        ("plan", ["office", "team"]),
        ("next", ["plan", "phone"]),
        ("stable", ["third-unit", "unit"]),
        ("call", ["phone"]),
    ]:
        links.extend(("DependsOn", name, dep) for dep in inputs)

    def main():
        rows = list(primary.items())
        rng.shuffle(rows)
        return "main", "snapshot", rows

    case.revision([main(), ("peer", "snapshot", peer), ("notes", "notes", notes)], links)
    case.revision([main()], [])
    original = primary.pop("office")
    primary.pop("team")
    primary.update(moved=line(a, "office", z, 1), joined=line(a, "team", "West", 1))
    case.revision([main()], [("Supersedes", "moved", "office"), ("Supersedes", "joined", "team")])
    primary.pop("phone")
    primary["new"] = line(c, "phone", 430, 1)
    case.revision([main()], [("Retract", "", "phone")])
    primary.pop("moved")
    primary["back"] = original
    case.revision([main()], [("Supersedes", "back", "moved")])
    return case


def addenda(independent=False):
    distractors = defaultdict(list)
    for line in (ROOT / "drm_gen_distractors.jsonl").read_text().splitlines():
        row = json.loads(line)
        distractors[row["template"]].append(row["facts"])
    for line in (ROOT / "drm_gen.jsonl").read_text().splitlines():
        row = json.loads(line)
        rng = random.Random(row["id"])
        case = Case(row["id"], "addenda")
        facts = [(f"f{i}", text) for i, text in enumerate(row["facts"])]
        options = distractors[row["template"]]
        other = rng.choice(options)
        facts.extend((f"x{i}", text) for i, text in enumerate(other))
        rng.shuffle(facts)
        notes = [(f"d{i}", note["text"]) for i, note in enumerate(row["derived"])]
        edges = [
            ("DependsOn", f"d{i}", dep) for i, note in enumerate(row["derived"]) for dep in note["depends_on"]
        ]
        case.revision([("main", "snapshot", facts), ("notes", "notes", notes)], edges)
        if independent:
            case.name += "-new"
            text = rng.choice([entry for entry in options if entry != other])[0]
            case.revision([("main", "append", [("new", text)])], [])
            yield case
            continue
        previous = row["changes"]
        for i, update in enumerate(row["updates"]):
            key = f"u{i}"
            case.revision([("main", "append", [(key, update["text"])])], [("Supersedes", key, previous)])
            case.expected[-1]["changed_text"] = {
                case.ids[name]
                for (name, text), new in zip(notes, update["derived"], strict=True)
                if text != new
            }
            previous = key
        yield case
