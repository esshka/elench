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
DRM_GEN = "drm-gen-gen-prompts4.json"
READ_LOG = "drm-gen-read-log-full.json"
READ_LOG_NEW = "drm-gen-read-log-seed1.json"
LONGMEMEVAL = "longmemeval-s20-knowledge-update.json"
RACE_TEST = "race-bioasq-race-test.json"
GDV = "gdvbench-gdv-arms-2-test.json"

# The drm_mini files keep fractions only. The question counts are in benchmarks/NOTEBOOK.md
# ("Distractor run"): 20 scenarios, 14 of them updates and 6 cosmetic.
DRM_COUNTS = {
    "SourceUpdate": 20,
    "DerivedUpdate": 14,
    "derived, cosmetic": 6,
    "new fact in context": 14,
    "old conclusion in context": 14,
}

# Numbers of the generated suite that its result file does not have, from
# benchmarks/NOTEBOOK.md. `read_by_person` is condition 3 of the rule for a real gap: a
# person read the 20 scenarios on 2026-12-20. `earlier_wording` is the run with the
# prompt set `prompts-3` of the Jev client ("Result: the change stays").
DRM_GEN_NOTEBOOK = {
    "manifests_equal": {"correct": 140, "total": 168},
    "read_by_person": True,
    "earlier_wording": {"wrong_supersedes": 74, "rebuilds_of_others": 101, "other": {"correct": 145, "total": 168}},
}
DRM_GEN_NET = 11
# The kinds where the new value changes the answer about the last conclusion.
DRM_GEN_GAP = ("update", "multi-update")

# Numbers that no result file has. Lock time: README.md (900 facts,
# 7164 edges, 10 candidates). Store sizes: benchmarks/NOTEBOOK.md (s-probe, s-probe2).
MEASURED_ELSEWHERE = {
    "lock_ms_after": {"value": 1.1},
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


def cells(table, kinds, depth=None):
    """The sum of a table with `<kind>/<depth>` keys and `<count> of <total>` values."""
    correct = total = 0
    for key, value in table.items():
        kind, level = key.split("/")
        if value and kind in kinds and depth in (None, int(level)):
            done, _, of = value.partition(" of ")
            correct, total = correct + int(done), total + int(of)
    return {"correct": correct, "total": total}


def drm_gen(data):
    arms = []
    for arm in ("full", "rag", "elench-missing-edge", "elench-agent-manifest", "elench"):
        values = data["arms"][arm]
        extra = values["extra"]
        tables = extra["by kind and depth"]
        arms.append({
            "arm": arm,
            "update": cells(tables["correct"], DRM_GEN_GAP),
            "by_depth": [cells(tables["correct"], DRM_GEN_GAP, depth) for depth in (1, 2, 3)],
            "stale": cells(tables["stale conclusion in context"], DRM_GEN_GAP),
            "context_tokens": r(extra["context tokens, derived update"], 2),
            "errors": values["errors"],
            "wrong_supersedes": extra["wrong supersedes"],
            "rebuilds_of_others": extra["rebuild calls, distractors"],
            "calls_made_cosmetic": extra["rebuild calls, cosmetic"],
            "calls_saved_cosmetic": extra["calls saved, cosmetic"],
            "false_invalidations": extra["false invalidations"],
            # The question about a different person, in all scenarios and in the
            # scenarios with a wrong edge to that person.
            "other": {"correct": count(extra["other person"], extra["scenarios"]), "total": extra["scenarios"]},
            "other_wrong_edge": {"correct": count(extra["other person, wrong edge"], extra["wrong edge to the person"]) or 0, "total": extra["wrong edge to the person"]},
        })
    pairs = {}
    for name, pair in data["comparisons"].items():
        low, high = pair["interval_95"]
        net = pair["higher"] - pair["lower"]
        # The two conditions on the numbers of the rule in benchmarks/NOTEBOOK.md ("The
        # rules, written before the first paid call").
        if net >= DRM_GEN_NET and low > 0:
            verdict = "higher"
        elif -net >= DRM_GEN_NET and high < 0:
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
    all_rows = data["arms"]["full"]["extra"]["by kind and depth"]["correct"]
    return {
        "arms": arms,
        "pairs": pairs,
        "net": DRM_GEN_NET,
        "scenarios": {kind: cells(all_rows, (kind,))["total"] for kind in ("update", "multi-update", "cosmetic", "control")},
        "distractors": 42,
        "context_top_k": data["meta"]["thresholds"]["context_top_k"],
        **DRM_GEN_NOTEBOOK,
    }


def read_log(data):
    """The modes where the MCP server records what the agent reads."""
    out = {}
    for arm, values in data["arms"].items():
        extra = values["extra"]
        out[arm] = {
            "update": cells(extra["by kind and depth"]["correct"], DRM_GEN_GAP),
            "rebuild_calls": extra["rebuild calls, all"],
            "errors": values["errors"],
        }
    return out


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
        # An error row has the score 0: the rule of benchmarks/NOTEBOOK.md for the test set.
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
        # The rule of benchmarks/NOTEBOOK.md ("The rule for the test set").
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
        ("drm_gen", DRM_GEN, drm_gen),
        ("read_log", READ_LOG, read_log),
        ("read_log_new", READ_LOG_NEW, read_log),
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
