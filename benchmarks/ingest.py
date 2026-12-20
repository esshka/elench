"""Measure offline relation inference and the effect of document edits on Elench."""

import argparse
import json
import pathlib
import subprocess
import sys
from collections import Counter

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from ingest_cases import ROOT, addenda, snapshots  # noqa: E402
from local_ingest import predict, relation  # noqa: E402

PROBE = ROOT.parent / "target/release/examples/ingest_probe"
KINDS = ("Supersedes", "Contradicts", "Supports", "DependsOn", "Retract")


def counts(actual, expected):
    return Counter(tp=len(actual & expected), fp=len(actual - expected), fn=len(expected - actual))


def metrics(count):
    tp, fp, fn = (count[k] for k in ("tp", "fp", "fn"))

    def ratio(n, d):
        return round(n / d, 4) if d else None

    return dict(
        tp=tp,
        fp=fp,
        fn=fn,
        precision=ratio(tp, tp + fp),
        recall=ratio(tp, tp + fn),
        f1=ratio(2 * tp, 2 * tp + fp + fn),
    )


def score(group, parse, log, guarded=False):
    revisions = [json.dumps(list(predict(case.history, parse, guarded)), sort_keys=True) for case in group]
    proc = subprocess.run(
        [PROBE], input="\n".join(revisions) + "\n", text=True, stdout=subprocess.PIPE, check=True
    )
    edges = {kind: Counter() for kind in KINDS}
    dirty = Counter()
    result = Counter(
        histories=len(group),
        exact=0,
        revisions=0,
        updates=0,
        exact_facts=0,
        exact_dirty=0,
        stale_fact_locks=0,
        stale_note_locks=0,
        missing_clean_note_locks=0,
        inconsistent_locks=0,
        missing_current=0,
    )
    for case, line in zip(group, proc.stdout.splitlines(), strict=True):
        exact = True
        actual = json.loads(line)
        for step, (row, gold) in enumerate(zip(actual, case.expected, strict=True)):
            result["revisions"] += 1
            got = set(map(tuple, row["edges"]))
            wanted = gold["edges"]
            facts, invalid, kept = (set(row[k]) for k in ("facts", "dirty", "kept"))
            conflicts = [(a, b) for kind, a, b in wanted if kind == "Contradicts"]
            inconsistent = any(a in kept and b in kept for a, b in conflicts)
            stale_facts, stale_notes = kept & gold["dead"], kept & gold["dirty"]
            clean_notes = {a for kind, a, _ in wanted if kind == "DependsOn"} - gold["dirty"]
            absent_notes = clean_notes - kept
            # Either member of a true conflict can be absent from the lock.
            missing = gold["facts"] - kept
            for a, b in conflicts:
                if a in kept or b in kept:
                    missing -= {a, b}
            if step:
                result["updates"] += 1
                result["exact_facts"] += facts == gold["facts"]
                result["exact_dirty"] += invalid == gold["dirty"]
                result["stale_fact_locks"] += bool(stale_facts)
                result["stale_note_locks"] += bool(stale_notes)
                result["missing_clean_note_locks"] += bool(absent_notes)
                if "changed_text" in gold:
                    result["changed_text_updates"] += bool(gold["changed_text"])
                    result["old_text_locks"] += bool(kept & gold["changed_text"])
                result["inconsistent_locks"] += inconsistent
                result["missing_current"] += bool(missing)
                dirty.update(counts(invalid, gold["dirty"]))
            correct = (
                got == wanted
                and facts == gold["facts"]
                and invalid == gold["dirty"]
                and not (stale_facts or stale_notes or inconsistent or missing or absent_notes)
            )
            exact &= correct
            if not correct:
                log.append(
                    dict(
                        case=case.name,
                        step=step + 1,
                        extra=sorted(got - wanted),
                        missed=sorted(wanted - got),
                        missing_current=sorted(missing),
                        stale_facts=sorted(stale_facts),
                        stale_notes=sorted(stale_notes),
                        absent_notes=sorted(absent_notes),
                        inconsistent=inconsistent,
                        wrong_dirty=sorted(invalid ^ gold["dirty"]),
                        wrong_facts=sorted(facts ^ gold["facts"]),
                    )
                )
        for kind, counter in edges.items():
            counter.update(counts({e for e in got if e[0] == kind}, {e for e in wanted if e[0] == kind}))
        result["exact"] += exact
    return dict(
        result, edges={kind: metrics(counter) for kind, counter in edges.items()}, dirty=metrics(dirty)
    )


def labelled_pairs(parse):
    rows = json.loads((ROOT / "analysis/holdout.json").read_text())["rows"]
    pairs = [r for r in rows if r["label"] is not None and r["new_time"] > r["old_time"]]
    selected = {i for i, r in enumerate(pairs) if relation(r["new"], r["old"], parse, True) == "Supersedes"}
    return dict(pairs=len(pairs), **metrics(counts(selected, {i for i, r in enumerate(pairs) if r["label"]})))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--run", default="local-ingest")
    parser.add_argument("--controls", action="store_true", help="check new owners and conservative manifests")
    args = parser.parse_args()
    folder = ROOT / "runs" / args.run
    folder.mkdir(parents=True, exist_ok=True)
    if args.controls:
        errors = []
        new = list(addenda(independent=True))
        report = {}
        for name, cases, guard in (
            ("local_new", new, False),
            ("guarded_new", new, True),
            ("guarded_addenda", list(addenda()), True),
        ):
            report[name] = score(cases, True, errors, guard)
            print(name, "done", flush=True)
            (folder / f"{name}.jsonl").write_text(
                "".join(json.dumps(r, sort_keys=True) + "\n" for r in errors)
            )
            errors.clear()
        (folder / "controls.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
        return
    groups = {
        name: [snapshots(name, i) for i in range(32)] for name in ("fields", "sentences", "paraphrases")
    }
    groups["addenda"] = list(addenda())
    report = {}
    for method, parse in (("overlap", False), ("local", True)):
        errors = []
        report[method] = dict(labelled_pairs=labelled_pairs(parse))
        for name, cases in groups.items():
            result = score(cases, parse, errors)
            report[method][name] = result
            print(method, name, result["exact"], "/", len(cases), "histories correct", flush=True)
        (folder / f"{method}.jsonl").write_text("".join(json.dumps(r, sort_keys=True) + "\n" for r in errors))
    (folder / "summary.json").write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")


if __name__ == "__main__":
    main()
