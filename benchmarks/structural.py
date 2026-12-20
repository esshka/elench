"""Compare structural diffs and automatic provenance with local ingest on matched edits."""

import argparse
import json
import pathlib
import subprocess
import sys
from collections import Counter, defaultdict

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from ingest import PROBE, ROOT, counts, metrics  # noqa: E402
from provenance import FORMATS, METHODS, decode, revisions, stream  # noqa: E402
from provenance_cases import affected, changes, encode, outputs, reference, scenario, sequence  # noqa: E402


def run_probe(inputs, persist):
    proc = subprocess.run(
        [PROBE] + ([] if persist else ["--memory"]),
        input="".join(json.dumps(row, sort_keys=True) + "\n" for row in inputs),
        text=True,
        check=True,
        stdout=subprocess.PIPE,
    )
    return [json.loads(line) for line in proc.stdout.splitlines()]


def measure(before, after, logical, result):
    start, end = result
    links = {
        (note, item)
        for kind, note, source in start["edges"]
        if kind == "DependsOn"
        for item in logical[source]
    }
    assert start["edges"] == [edge for edge in end["edges"] if edge[0] == "DependsOn"]
    original, updated = outputs(before), outputs(after)
    changed = {k for k in original if original[k] != updated[k]}
    expected = affected(before, after)
    actual = set(end["dirty"])
    visible = set(end["kept"]) & original.keys()
    assert not (visible & actual)
    assert changed <= expected
    return dict(
        edges=counts(links, reference(before)),
        dirty=counts(actual, expected),
        missed=sorted(expected - actual),
        extra=sorted(actual - expected),
        absent_initial=sorted(original.keys() - set(start["kept"])),
        changed=sorted(changed),
        stale=sorted(visible & changed),
        lost=sorted(original.keys() - changed - visible),
        lost_clean=sorted(original.keys() - expected - visible),
        exact=actual == expected,
        notes=len(original),
    )


def summarize(rows):
    # Count each initial manifest once per format and seed.
    initial = [r for r in rows if r["edit"] == "reformat"]
    result = dict(pairs=len(rows), exact=sum(r["exact"] for r in rows), notes=sum(r["notes"] for r in rows))
    for name, sample in (("edges", initial), ("dirty", rows)):
        counter = Counter()
        for row in sample:
            counter.update(row[name])
        result[name] = metrics(counter)
    for name in ("absent_initial", "changed", "stale", "lost", "lost_clean"):
        sample = initial if name == "absent_initial" else rows
        result[name] = sum(len(r[name]) for r in sample)
        result[name + "_cases"] = sum(bool(r[name]) for r in sample)
    return result


def parse(fmt, data, reverse=False):
    parsed = {doc: decode(fmt, encode(fmt, records, reverse)) for doc, records in data.items()}
    assert parsed == data
    return parsed


def repeated(seeds, persist):
    histories = [list(sequence(seed)) for seed in range(seeds) for _ in FORMATS]
    inputs = [
        list(stream(parse(fmt, doc) for doc in history))
        for fmt, history in zip(FORMATS * seeds, histories, strict=True)
    ]
    results = run_probe(inputs, False)
    if persist:
        assert run_probe(inputs[: len(FORMATS)], True) == results[: len(FORMATS)]
    totals = Counter(
        histories=len(histories), saved_generations=len(inputs[0]) * len(FORMATS) if persist else 0
    )
    for history, result in zip(histories, results, strict=True):
        assert len(result) == 2 * len(history) - 1
        for i, data in enumerate(history):
            refreshed = result[2 * i]
            expected = outputs(data)
            assert refreshed["notes"] == {k: f"{k} {v}" for k, v in expected.items()}
            links = {
                (k, src.partition("/")[2] if "/" in src else src)
                for kind, k, src in refreshed["edges"]
                if kind == "DependsOn" and k in expected
            }
            assert links == reference(data)
            assert not refreshed["dirty"]
            if i:
                pending = result[2 * i - 1]
                dirty = affected(history[i - 1], data)
                assert set(pending["dirty"]) == dirty
                assert set(pending["notes"]) == expected.keys() - dirty
                for key, value in pending["notes"].items():
                    assert value == f"{key} {expected[key]}"
                totals["edits"] += 1
                totals["outputs_after_refresh"] += len(expected)
                totals["invalidated"] += len(dirty)
                totals["same_value"] += sum(outputs(history[i - 1])[key] == expected[key] for key in dirty)
    return totals


def experiment(seeds, persist, folder):
    rows = defaultdict(list)
    checked = 0
    for seed in range(seeds):
        before = scenario(seed)
        inputs, keys = [], []
        for fmt in FORMATS:
            docs = parse(fmt, before)
            for edit, after in changes(before):
                new = parse(fmt, after, edit == "reformat")
                for method in (*METHODS, "row-text-long", "cell-text-long"):
                    ops, logical, values = revisions(
                        docs, new, method.removesuffix("-long"), long_ids=method.endswith("-long")
                    )
                    assert values == outputs(before)
                    inputs.append(ops)
                    keys.append((fmt, edit, method, after, logical))
        results = run_probe(inputs, False)
        if persist and seed == 0:
            subset = [i for i, key in enumerate(keys) if key[2] == "cell-trace"]
            saved = run_probe([inputs[i] for i in subset], True)
            assert saved == [results[i] for i in subset]
            checked += 2 * len(saved)
        for (fmt, edit, method, after, logical), result in zip(keys, results, strict=True):
            row = measure(before, after, logical, result)
            rows[method].append(dict(seed=seed, format=fmt, edit=edit, **row))
        print("seed", seed, "done", flush=True)
    report = dict(seeds=seeds, formats=FORMATS, saved_generations=checked, methods={})
    report["sequence"] = repeated(seeds, persist)
    for method, sample in rows.items():
        summary = summarize(sample)
        for fmt in FORMATS:
            subset = summarize([r for r in sample if r["format"] == fmt])
            assert subset["exact"] * len(FORMATS) == summary["exact"]
            assert subset["stale"] * len(FORMATS) == summary["stale"]
        summary["edits"] = {}
        for edit in sorted({r["edit"] for r in sample}):
            batch = [r for r in sample if r["edit"] == edit]
            summary["edits"][edit] = dict(
                exact=sum(r["exact"] for r in batch),
                stale=sum(len(r["stale"]) for r in batch),
                lost=sum(len(r["lost"]) for r in batch),
            )
        report["methods"][method] = summary
        print(method, summary["exact"], "exact,", summary["stale"], "stale,", summary["lost"], "lost")
        (folder / f"{method}.jsonl").write_text("".join(json.dumps(r, sort_keys=True) + "\n" for r in sample))
    (folder / "summary.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seeds", type=int, default=8)
    parser.add_argument("--run", default="structural")
    parser.add_argument("--memory", action="store_true", help="skip the additional store replay")
    args = parser.parse_args()
    if args.seeds < 1:
        parser.error("give at least one seed")
    folder = ROOT / "runs" / args.run
    folder.mkdir(parents=True, exist_ok=True)
    experiment(args.seeds, not args.memory, folder)


if __name__ == "__main__":
    main()
