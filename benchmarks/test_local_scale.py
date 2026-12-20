"""The scale report uses the total of each trial before it takes the median."""

import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import local_scale  # noqa: E402


def test_totals_keep_the_timing_pairs_and_memory_units():
    def sample(name, elapsed):
        return dict(
            name=name,
            ms=elapsed,
            nodes=10000,
            generation=1,
            rss_kib=2048,
            allocated_bytes=2**20,
            file_bytes=3 * 2**20,
        )

    def trial(write, refresh):
        stages = [sample("load", write), sample("derive", refresh)]
        for name in ("one", "bulk", "shared"):
            stages.extend([sample(name, write), sample(name + "_refresh", refresh)])
        return [dict(phase="edits", peak_mib=4, stages=stages)]

    report = local_scale.summarize([trial(1, 10), trial(10, 1), trial(4, 4)])
    assert report["edit_and_refresh_ms"]["one"] == report["initial_ms"] == 11
    assert report["peak_mib"]["edits"] == 4
    row = report["stages"]["one"]
    assert row["ms"] == 4
    assert row["rss_mib"] == 2
    assert row["allocated_mib"] == 1
    assert row["file_mib"] == 3

    combined = trial(4, 9)
    combined[0]["stages"] = [s for s in combined[0]["stages"] if not s["name"].endswith("_refresh")]
    atomic = local_scale.summarize([combined], atomic=True)
    assert atomic["edit_and_refresh_ms"] == {"one": 4, "bulk": 4, "shared": 4}
    assert atomic["initial_ms"] == 13

    combined[0]["stages"].extend(
        [sample("open", 2), sample("open_first", 0.25), sample("open_graph", 20)]
    )
    lazy = local_scale.summarize([combined], atomic=True)
    assert lazy["open_to_read_ms"] == 2.25
    assert lazy["open_to_graph_ms"] == 22.25
