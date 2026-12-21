import pytest

from .scalable import MODES, SCALABLE, SIZES, check, modes
from .scalable_report import validate


def trial(stage, n):
    data = {
        mode: dict(digest="output", bytes=100, selected=n, select_ms=3, open_ms=2, peak_mib=1)
        for mode in MODES
    }
    for mode in modes(n, stage):
        if mode == "limit":
            data[mode] = {"save": {"refused": "limit exceeded", "peak_mib": 1}}
            continue
        digest = "edited" if mode == "archive" else "output"
        size = 25 if mode == "thin" else 50
        data[mode] = dict(
            bytes=size + 10,
            pack=size,
            manifest=10,
            save={"id": mode},
            decision=dict(digest=digest, id=mode),
            full=dict(digest=digest, id=mode),
        )
        if mode == "archive":
            data[mode]["save"].update(
                a="export",
                digest=digest,
                repeat=dict(objects=0, bytes=0),
                initial=dict(bytes=20),
                added=dict(bytes=5),
            )
    return data


def test_compare_all_revisions():
    data = {
        "sha256": dict(zip(SCALABLE, range(6), strict=True)),
        "limit_s": 120,
        "series": {str(n): {s: [trial(s, n) for _ in range(5)] for s in SCALABLE} for n in SIZES},
    }
    validate(data)
    data["series"]["1000000"]["stream"][2]["export"].update(pack=51, bytes=61)
    with pytest.raises(ValueError, match="identity"):
        validate(data)


def test_archive_needs_a_new_version_and_a_free_repeat():
    data = trial("archive", 10000)
    data["archive"]["save"]["repeat"]["bytes"] = 1
    with pytest.raises(ValueError, match="reuse"):
        check(data, 10000, "archive")


def test_no_silent_omission_or_offline_difference():
    data = trial("base", 100000)
    data["limit"]["save"] = {"timeout_s": 120}
    with pytest.raises(ValueError, match="refusal"):
        check(data, 100000, "base")
    data = trial("decision", 100000)
    data["thin"]["decision"]["digest"] = "other"
    with pytest.raises(ValueError, match="offline"):
        check(data, 100000, "decision")
