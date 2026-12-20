"""Four retrieval methods and controls. No model, network, training or answer cache."""

import argparse
import itertools
import json
import pathlib
import platform
import random
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import reactive as pilot  # noqa: E402

METHODS = ("postings", "multi", "sparse", "roles", "query", "role-walk")
GROUPS = ("journey", "review", "inventory", "desk", "ticket", "audit")
ROLES = {
    "journey": ("from", "via", "hub", "to"),
    "review": ("owner", "reviewer", "manager", "backup"),
}


def records(group, rng, opaque):
    """Eight blocks of eight records. Move a record only within its block."""
    rows = []
    pool = pilot.PLACES if group in ("journey", "inventory", "ticket") else pilot.NAMES

    def name(i):
        return f"K{(i * 137 + 443) % 997:03d}" if opaque else pool[i]

    for block in range(8):
        if group in ROLES:
            # Each block has one set of names in eight different roles.
            options = list(itertools.combinations(range(8), 4))
            choices = rng.sample(list(itertools.permutations(options[block * 8])), 8)
            for order in choices:
                rows.append([f"{role}: {name(i)}" for role, i in zip(ROLES[group], order, strict=True)])
        else:
            for i in range(8):
                if group in ("inventory", "desk"):
                    # Other columns have similar values but do not identify the target.
                    role = "bin" if group == "inventory" else "member"
                    extra = [f"{k}: {name(rng.randrange(8))}" for k in ("prior", "spare", "plan", "next", "old", "alt")]
                    rows.append([f"{role}: {name(i)}", f"unit: {block + 100}", *extra])
                else:
                    # The first input is far from the result. Recent facts are close to it.
                    role = "site" if group == "ticket" else "agent"
                    extra = [f"note {name(rng.randrange(8))}" for _ in range(9)]
                    rows.append([f"{role}: {name(i)}", f"batch: {block + 100}", *extra])
    return rows


def question(group, record, reverse):
    fields = record[:4 if group in ROLES else 2]
    terms = [field.split(": ") for field in fields]
    if reverse:
        text = ", ".join(f"{value} as {role}" for role, value in terms)
    else:
        text = ", ".join(f"{role} {value}" for role, value in terms)
    return f"Find the {group} with {text}."


def challenge(group, number, seed, repeats, reads):
    rng = random.Random(f"repr/{seed}/{group}/{number}")
    depth = pilot.DEPTHS[number % len(pilot.DEPTHS)]
    # Vary both factors across depths. Each block of four has all combinations.
    opaque = bool((number + number // 4) % 2)
    reverse = bool((number // 2 + number // 4) % 2)
    data = records(group, rng, opaque)
    nodes, outputs, sources = [], [], []

    def add(text, inputs):
        nodes.append((text, inputs))
        return len(nodes) - 1

    labels = rng.sample(range(10000, 99999), len(data))
    for record, label in zip(data, labels, strict=True):
        slots = [add(text, []) for text in record]
        sources.append(slots)
        # One side input at each later level for ticket and audit.
        first = len(slots) - depth + 1 if group in ("ticket", "audit") else len(slots)
        parent = add(f"R{label} step 1", slots[:first])
        for level in range(2, depth + 1):
            side = slots[first + level - 2:first + level - 1]
            parent = add(f"R{label} step {level}", [parent, *side])
        outputs.append(parent)

    start = rng.randrange(8) * 8
    target, moved, left, right = rng.sample(range(start, start + 8), 4)
    more = rng.sample([i for i in range(64) if i != target], reads - 1)
    queries = [question(group, data[i], reverse) for i in [target, *more]]
    for world, a, b, goal in (("move", target, moved, moved), ("keep", left, right, target)):
        edits = []
        for x, y in zip(sources[a], sources[b], strict=True):
            if nodes[x][0] != nodes[y][0]:
                edits.extend([(x, nodes[y][0]), (y, nodes[x][0])])
        case = dict(nodes=nodes, outputs=outputs, queries=queries, edits=edits, repeats=repeats, scale=False)
        key = dict(group=group, number=number, depth=depth, opaque=opaque, reverse=reverse, world=world, gold=outputs[goal])
        yield case, key


def summarize(rows, groups, methods):
    baseline = pilot.paired(rows, "postings")
    summary = {}
    for method in methods:
        values = pilot.paired(rows, method)
        items = [r["methods"][method] for r in rows]
        by_group = {g: sum(v for (group, _), v in values.items() if group == g) for g in groups}
        by_form = {
            form: sum(values[r["group"], r["number"]] for r in rows if r["world"] == "move" and r.get("reverse") == reverse)
            for form, reverse in (("role_first", False), ("value_first", True))
        } if "reverse" in rows[0] else {}
        summary[method] = dict(
            both=sum(values.values()),
            wins=sum(v > baseline[k] for k, v in values.items()),
            losses=sum(v < baseline[k] for k, v in values.items()),
            by_group=by_group,
            by_form=by_form,
            by_depth={str(d): sum(v for (_, n), v in values.items() if pilot.DEPTHS[n % len(pilot.DEPTHS)] == d) for d in pilot.DEPTHS},
            hits={str(k): sum((item["rank"] or 11) <= k for item in items) for k in (1, 5, 10)},
            ci_pp=pilot.interval(values, baseline, groups, tail=62),
            **pilot.timings([run for item in items for run in item["rounds"]]),
        )
    return dict(pairs=len(baseline), control="postings", methods=summary)


def run(args, groups, make, methods):
    rows = []
    for group in groups:
        cases = [p for n in range(args.pairs) for p in make(group, n, args.seed, args.repeats, args.reads)]
        output = pilot.probe(dict(case, representations=True, diagnostics=args.diagnostics) for case, _ in cases)
        for (case, key), result in zip(cases, output, strict=True):
            rows.append(pilot.evaluate(case, key, result, methods))
        print(group, "done", flush=True)
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--pairs", type=int, default=20)
    parser.add_argument("--reads", type=int, default=10)
    parser.add_argument("--repeats", type=int)
    parser.add_argument("--diagnostics", action="store_true", help="parse fields and add the per-word walk")
    parser.add_argument("--run", default="representations")
    args = parser.parse_args()
    methods = METHODS + ("word-walk",) if args.diagnostics else METHODS
    if args.repeats is None:
        args.repeats = len(methods)
    if args.pairs < 1 or args.repeats < 0 or not 1 <= args.reads <= 64:
        parser.error("use at least one pair, 1 to 64 reads and zero or more timed repeats")
    folder = pilot.ROOT / "runs" / args.run
    folder.mkdir(parents=True, exist_ok=True)
    report = dict(config=vars(args), cpu=platform.machine(), python=platform.python_version())
    for name, groups, make in (("challenge", GROUPS, challenge), ("pilot", pilot.GROUPS, pilot.pair)):
        rows = run(args, groups, make, methods)
        (folder / f"{name}.jsonl").write_text("".join(json.dumps(row, sort_keys=True) + "\n" for row in rows))
        report[name] = summarize(rows, groups, methods)
        print(name, {m: row["both"] for m, row in report[name]["methods"].items()}, flush=True)
    (folder / "summary.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")


if __name__ == "__main__":
    main()
