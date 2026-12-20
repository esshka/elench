"""Check the paired setup and independent database copies without a release build."""

from . import performance


def test_independent_workers_use_one_setup(monkeypatch):
    seen = []

    def worker(path, nodes, phase, mode):
        assert nodes == 10000 and mode == "--atomic"
        if phase == "setup":
            assert not path.exists()
        else:
            expected = {"cold": "manifest", "verify": "edits", "diagnose": "history"}
            assert path.read_text() == expected.get(phase, "setup")
        path.write_text(phase)
        seen.append(phase)
        return {"phase": phase}

    monkeypatch.setattr(performance.local_scale, "worker", worker)
    edits, history = performance.trial(10000)
    assert edits[0] is history[0]
    assert [w["phase"] for w in edits] == ["setup", "manifest", "cold", "edits", "verify"]
    assert [w["phase"] for w in history] == ["setup", "history", "diagnose"]
    assert seen.count("setup") == 1
