"""Writes docs/data/results.json from the result files in benchmarks/results/.

Run it from any folder after a benchmark run:

    python3 docs/build_data.py

Standard library only. The output has sorted keys and no timestamp, so a second run
with the same inputs gives the same bytes.
"""

import argparse
import json
import pathlib
import re
import subprocess

ROOT = pathlib.Path(__file__).resolve().parent.parent

DRM = "drm-mini-drm-distract.json"
LONGMEMEVAL = "longmemeval-s20-knowledge-update.json"
RACE_TEST = "race-bioasq-race-test.json"
GDV = "gdvbench-gdv-arms-2-test.json"

# The drm_mini files keep fractions only. The question counts are in benchmarks/README.md
# ("Distractor run"): 20 scenarios, 14 of them updates and 6 cosmetic.
DRM_COUNTS = {
    "SourceUpdate": 20,
    "DerivedUpdate": 14,
    "derived, cosmetic": 6,
    "new fact in context": 14,
    "old conclusion in context": 14,
}

# Numbers that no result file has. Lock times: README.md (900 facts,
# 7164 edges, 10 candidates). Store sizes: benchmarks/README.md (s-probe, s-probe2).
MEASURED_ELSEWHERE = {
    "lock_ms_after": {"value": 1.1},
    "lock_ms_before": {"value": 10.9},
    "lock_graph": {"facts": 900},
    "store_mb_fact_generations": {"value": 143},
    "store_mb_session_generations": {"value": 8.9},
}

GDV_GAP = 0.05
GDV_PAIRS = ("elench minus no-rules", "elench minus ace-style", "ace-style minus no-rules")


def count(fraction, total):
    """A fraction of the file back to a count. A count that is not whole is an error."""
    if fraction is None:
        return None
    value = fraction * total
    assert abs(value - round(value)) < 1e-6, f"{fraction} * {total} is not a count"
    return round(value)


def r(value, digits=4):
    return None if value is None else round(value, digits)


def mean(values):
    return sum(values) / len(values)


def drm(data):
    order = ["full", "rag-facts-only", "rag", "elench"]
    arms = []
    for arm in order:
        values = data["arms"][arm]
        extra = values["extra"]
        row = {"arm": arm, "context_tokens": r(values["context_tokens"], 2)}
        for key, total in DRM_COUNTS.items():
            row[key] = {"correct": count(extra.get(key), total), "total": total}
        row["calls_saved"] = extra.get("calls saved")
        row["supersedes_to_distractor"] = extra.get("supersedes to distractor")
        arms.append(row)
    return {"arms": arms, "distractors": 42, "context_top_k": data["meta"]["thresholds"]["context_top_k"]}


def longmemeval(data):
    order = ["rag-k5", "elench-k5", "elench-history-k5", "rag-k10", "elench-k10", "elench-history-k10"]
    arms = []
    for arm in order:
        values = data["arms"][arm]
        extra = values["extra"]
        arms.append({
            "arm": arm,
            "correct": values["correct"],
            "total": values["total"],
            "facts": r(extra["facts"], 1),
        })
    return {"arms": arms}


def race(data):
    order = ["no-rules", "elench", "elench-full", "ace-style"]
    arms = []
    for arm in order:
        values = data["arms"].get(arm)
        if values is None:
            continue
        arms.append({
            "arm": arm,
            "correct": values["correct"],
            "total": values["total"],
            "gold_retrieved": values["gold_retrieved"],
            "rules": values["rules"],
            "playbook_tokens": values["playbook_tokens"],
            "rule_tokens_in_context": r(values["extra"].get("rule_tokens_in_context"), 1),
        })
    return {"arms": arms}


def gdv(data):
    per = data["per_question"]["arms"]
    gold = [tp + fn for tp, fn in zip(per["no-rules"]["tp"], per["no-rules"]["fn"])]
    arms = []
    for arm in ("no-rules", "ace-style", "elench"):
        values, rows = data["arms"][arm], per[arm]
        extra = values["extra"]
        assert [tp + fn for tp, fn in zip(rows["tp"], rows["fn"])] == gold, f"{arm}: other curator entries"
        # An error row has the score 0: the rule of benchmarks/README.md for the test set.
        scores = [score or 0 for score in rows["jaccard"]]
        arms.append({
            "arm": arm,
            "jaccard": r(values["accuracy"]),
            "precision": r(extra["precision"]),
            "recall": r(extra["recall"]),
            "fp": extra["fp"],
            "fn": extra["fn"],
            "entries": r(extra["entries_for_one_answer"], 2),
            "jaccard_one": r(mean([s for s, g in zip(scores, gold) if g == 1])),
            "jaccard_many": r(mean([s for s, g in zip(scores, gold) if g > 1])),
            "total": values["total"],
            "rules": values["rules"],
            "playbook_tokens": values["playbook_tokens"],
        })
    pairs = {}
    for name in GDV_PAIRS:
        pair = data["comparisons"][name]
        low, high = pair["interval_95"]
        # The rule of benchmarks/README.md ("The rule for the test set").
        if pair["mean"] >= GDV_GAP and low > 0:
            verdict = "higher"
        elif pair["mean"] <= -GDV_GAP and high < 0:
            verdict = "lower"
        else:
            verdict = "no real gap"
        pairs[name] = {
            "n": pair["inputs"],
            "mean": pair["mean"],
            "ci_low": low,
            "ci_high": high,
            "higher": pair["higher"],
            "lower": pair["lower"],
            "equal": pair["equal"],
            "verdict": verdict,
        }
    return {
        "arms": arms,
        "pairs": pairs,
        "gap": GDV_GAP,
        "curator_entries": r(mean(gold), 2),
        "inputs_one": gold.count(1),
        "inputs_many": sum(g > 1 for g in gold),
    }


def rust_tests():
    """`#[test]` and `#[tokio::test]` in the workspace. `#[ignore]` tests call real APIs."""
    total = ignored = 0
    for path in sorted((ROOT / "crates").rglob("*.rs")):
        text = path.read_text()
        total += len(re.findall(r"#\[(?:tokio::)?test\b", text))
        ignored += len(re.findall(r"#\[ignore\b", text))
    return {"total": total, "ignored": ignored, "offline": total - ignored}


def repo_url():
    try:
        url = subprocess.run(
            ["git", "-C", str(ROOT), "remote", "get-url", "origin"],
            capture_output=True, text=True, check=True,
        ).stdout.strip()
    except (OSError, subprocess.CalledProcessError):
        return None
    url = re.sub(r"^git@([^:]+):", r"https://\1/", url)
    return re.sub(r"\.git$", "", url) or None


def build(folder):
    out = {
        "measured_elsewhere": MEASURED_ELSEWHERE,
        "rust_tests": rust_tests(),
        "repo_url": repo_url(),
    }
    for key, name, make in (
        ("drm", DRM, drm),
        ("longmemeval", LONGMEMEVAL, longmemeval),
        ("race_test", RACE_TEST, race),
        ("gdvbench", GDV, gdv),
    ):
        out[key] = make(json.loads((folder / name).read_text()))
    return out


def main():
    parser = argparse.ArgumentParser(description="Write docs/data/results.json.")
    parser.add_argument("--results-dir", type=pathlib.Path, default=ROOT / "benchmarks" / "results")
    parser.add_argument("--out", type=pathlib.Path, default=ROOT / "docs" / "data" / "results.json")
    args = parser.parse_args()
    data = build(args.results_dir)
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(data, indent=1, sort_keys=True, ensure_ascii=False) + "\n")
    print(f"wrote {args.out}")


if __name__ == "__main__":
    main()
