"""Offline test of source walks and reactive vectors. Use a release build of reactive_probe."""

import argparse
import hashlib
import json
import math
import pathlib
import platform
import random
import statistics
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent
PROBE = ROOT.parent / "target/release/examples/reactive_probe"
WALKS = ("walk", "max", "bm25")
METHODS = WALKS + ("frozen", "mix", "linear", "postings", "indexed-linear")
GROUPS = ("gate", "shift", "rate", "stock", "access", "route")
DEPTHS = (1, 3, 6, 10)
NAMES = "Hawthorn Redwood Copperfield Oakbridge Silverlake Wildflower Kingswell Brookside".split()
PLACES = "Lisbon Prague London Naples Vienna Oslo Madrid Warsaw".split()


def descriptions(group, first, second, code):
    """The two records and the question that identifies their joint value."""
    name, place = NAMES[first], PLACES[second]
    if group == "gate":
        gate = f"G{code(first * 8 + second)}"
        return f"Assigned gate {gate}.", "Ground freight.", f"Which dispatch uses gate {gate}?"
    if group == "shift":
        return f"{name} is on call.", f"Office in {place}.", f"Who covers {place} with {name} on call?"
    if group == "rate":
        return f"Rate class {name}.", f"Ship to {place}.", f"Find the {name} rate for {place}."
    if group == "stock":
        return f"Pack of {110 + first} pieces.", f"Bin {place}.", f"Find {110 + first} pieces in {place}."
    if group == "access":
        role = ("permit" if first % 2 else "deny") + f" level {first // 2}"
        return f"Policy: {role}.", f"Account of {NAMES[second]}.", f"Which policy for {NAMES[second]} says {role}?"
    if group == "route":
        return f"Destination {place} via {name}.", "Regular service.", f"Find a trip through {name} to {place}."
    raise ValueError(group)


def pair(group, number, seed, repeats, reads):
    """Two worlds have the same prefix. One swap changes the answer, the other does not."""
    rng = random.Random(f"{seed}/{group}/{number}")
    depth = DEPTHS[number % len(DEPTHS)]
    opaque = (number + number // len(DEPTHS)) % 2 == 1
    nodes = []

    def add(text, *inputs):
        nodes.append((text, list(inputs)))
        return len(nodes) - 1

    def code(i):
        if opaque:
            return hashlib.sha256(f"{seed}/{number}/{i}".encode()).hexdigest()[:8]
        return f"{i:03d}"

    # The rate table has eight users per rate. The other first records are private.
    records = [descriptions(group, *divmod(i, 8), code) for i in range(64)]
    shared = group == "rate"
    first = [add(records[i][0]) for i in range(0, 64, 8 if shared else 1)]
    second = [add(records[i][1]) for i in range(64)]
    labels = list(range(64))
    if group != "gate" or opaque:
        rng.shuffle(labels)
    outputs = []
    for i, label in enumerate(labels):
        slot = first[i // 8 if shared else i]
        tag = f"{group} R{code(label)}"
        branch = add(f"{tag} step 1", slot, second[i])
        for level in range(2, depth + 1):
            branch = add(f"{tag} step {level}", branch)
        outputs.append(branch)

    wanted, replacement, other, last = rng.sample(range(8), 4)
    column = rng.randrange(8)
    target = wanted * 8 + column
    more = rng.sample([i for i in range(64) if i != target], reads - 1)
    questions = [records[i][2] for i in [target, *more]]
    for world, (a, b) in (("move", (wanted, replacement)), ("keep", (other, last))):
        left, right = [first[i if shared else i * 8 + column] for i in (a, b)]
        edits = [(left, nodes[right][0]), (right, nodes[left][0])]
        case = dict(nodes=nodes, outputs=outputs, edits=edits, queries=questions, repeats=repeats, scale=False)
        # The key is independent of the ranks. It never goes to the Rust process.
        gold = outputs[(replacement if world == "move" else wanted) * 8 + column]
        key = dict(group=group, number=number, depth=depth, opaque=opaque, world=world, gold=gold)
        yield case, key


def required(nodes, root):
    pending, seen = [root], set()
    while pending:
        i = pending.pop()
        if i not in seen:
            pending.extend(nodes[i][1])
            seen.add(i)
    return seen


def evaluate(case, key, result, methods=METHODS):
    expected = required(case["nodes"], key["gold"])
    for method in methods:
        row = result[method]
        top = row["top"]
        row["rank"] = top.index(key["gold"]) + 1 if key["gold"] in top else None
        row["success"] = expected.issubset(row["active"])
    return {**key, "methods": result}


def paired(rows, method):
    found = {}
    for row in rows:
        found.setdefault((row["group"], row["number"]), {})[row["world"]] = row["methods"][method]["success"]
    return {key: int(pair["move"] and pair["keep"]) for key, pair in found.items()}


def interval(candidate, baseline, groups=GROUPS, tail=250):
    """Resample balanced groups, then pairs. Use the same draws for each method."""
    groups = [[candidate[key] - baseline[key] for key in candidate if key[0] == group] for group in groups]
    rng = random.Random(0)
    means = sorted(
        sum(sum(rng.choices(group, k=len(group))) for group in rng.choices(groups, k=len(groups))) / len(candidate)
        for _ in range(10000)
    )
    return [round(100 * x, 2) for x in (means[tail - 1], means[-tail])]


def timings(rounds):
    if not rounds:
        return {}
    reads = sorted(total for _, _, batch in rounds for _, total in batch)
    totals = [write + sum(total for _, total in batch) for _, write, batch in rounds]

    def micros(values):
        return round(statistics.mean(values) / 1000, 2)

    return dict(
        build_us=micros([build for build, _, _ in rounds]),
        write_us=micros([write for _, write, _ in rounds]),
        search_us=micros([search for _, _, batch in rounds for search, _ in batch]),
        read_us=micros(reads),
        p95_read_us=round(reads[math.ceil(0.95 * len(reads)) - 1] / 1000, 2),
        total_us=micros(totals),
    )


def report(rows):
    pairs = {method: paired(rows, method) for method in METHODS}
    best = max(WALKS, key=lambda m: sum(pairs[m].values()))
    summary = {}
    for method in METHODS:
        records = [row["methods"][method] for row in rows]
        values = pairs[method]
        summary[method] = dict(
            both=sum(values.values()),
            move=sum(row["methods"][method]["success"] for row in rows if row["world"] == "move"),
            keep=sum(row["methods"][method]["success"] for row in rows if row["world"] == "keep"),
            hits={str(k): sum((r["rank"] or 11) <= k for r in records) for k in (1, 5, 10)},
            by_group={g: sum(v for (group, _), v in values.items() if group == g) for g in GROUPS},
            by_depth={str(d): sum(v for (_, n), v in values.items() if DEPTHS[n % len(DEPTHS)] == d) for d in DEPTHS},
            ci_pp=interval(values, pairs[best]),
            **timings([r for row in rows for r in row["methods"][method]["rounds"]]),
        )
    return dict(control=best, pairs=len(pairs[best]), methods=summary)


def probe(cases):
    inputs = "".join(json.dumps(case, sort_keys=True) + "\n" for case in cases)
    proc = subprocess.run([PROBE], input=inputs, capture_output=True, text=True)
    if proc.returncode:
        raise SystemExit(f"probe failed: {proc.stderr}")
    return [json.loads(line) for line in proc.stdout.splitlines()]


def wide_case(count, width, seed, repeats):
    # Each output has a gate and width - 1 independent item codes.
    rng = random.Random(seed)
    gates = rng.sample(range(10000000, 99999999), count)
    nodes, outputs = [], []
    for gate in gates:
        start = len(nodes)
        nodes.append((f"G{gate}", []))
        nodes.extend((f"item {rng.randrange(10000):04d}", []) for _ in range(width - 1))
        outputs.append(len(nodes))
        nodes.append((f"Order {len(outputs)}", list(range(start, start + width))))
    other = width + 1
    edits = [(0, nodes[other][0]), (other, nodes[0][0])]
    queries = [f"G{gate}" for gate in (gates * 2)[:100]]
    return dict(nodes=nodes, edits=edits, outputs=outputs, queries=queries, repeats=repeats, scale=True)


def scale(seed, repeats):
    results = []
    for count in (64, 1024):
        for width in (2, 8, 32):
            case = wide_case(count, width, seed, repeats)
            result, = probe([case])
            if case["outputs"][1] not in result["walk"]["active"]:
                raise ValueError("the first updated order is missing")
            methods = {}
            for name, data in result.items():
                rounds = data["rounds"]
                times = timings(rounds)
                for k in (1, 10, 100):
                    samples = [write + sum(t for _, t in reads[:k]) for _, write, reads in rounds]
                    times[f"total_{k}_us"] = round(statistics.mean(samples) / 1000, 2)
                    times[f"median_{k}_us"] = round(statistics.median(samples) / 1000, 2)
                    if k == 10:
                        times["samples_10_us"] = [round(t / 1000, 2) for t in samples]
                methods[name] = times
            results.append(dict(outputs=count, width=width, methods=methods))
            print(count, width, "done", flush=True)
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seed", type=int, default=0)
    parser.add_argument("--pairs", type=int, default=20, help="pairs per group")
    parser.add_argument("--reads", type=int, default=10)
    parser.add_argument("--repeats", type=int, default=5)
    parser.add_argument("--run", default="reactive")
    parser.add_argument("--scale", action="store_true", help="also time 100 reads on graphs of different sizes")
    parser.add_argument("--scale-only", action="store_true", help="repeat only the scale test")
    args = parser.parse_args()
    if args.pairs < 1 or args.repeats < 0 or not 1 <= args.reads <= 64:
        parser.error("use at least one pair, 1 to 64 reads and zero or more timed repeats")
    if (args.scale or args.scale_only) and not args.repeats:
        parser.error("the scale test needs timed repeats")
    rows = []
    folder = ROOT / "runs" / args.run
    folder.mkdir(parents=True, exist_ok=True)
    if args.scale_only:
        summary = dict(config=vars(args), cpu=platform.machine(), python=platform.python_version(), scale=scale(args.seed, args.repeats))
        (folder / "scale.json").write_text(json.dumps(summary, indent=2, sort_keys=True) + "\n")
        return
    for group in GROUPS:
        cases = [p for n in range(args.pairs) for p in pair(group, n, args.seed, args.repeats, args.reads)]
        results = probe(case for case, _ in cases)
        for (case, key), result in zip(cases, results, strict=True):
            rows.append(evaluate(case, key, result))
        print(group, "done", flush=True)
    summary = dict(config=vars(args), cpu=platform.machine(), python=platform.python_version(), **report(rows))
    if args.scale:
        summary["scale"] = scale(args.seed, args.repeats)
    (folder / "items.jsonl").write_text("".join(json.dumps(row, sort_keys=True) + "\n" for row in rows))
    output = json.dumps(summary, indent=2, sort_keys=True)
    (folder / "summary.json").write_text(output + "\n")
    print(output)


if __name__ == "__main__":
    main()
