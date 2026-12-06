"""A task runner in Python: `evolve_rules_step` and `run_task` with `runner`. No test
calls the network."""

import threading
import time

import elench
import pytest

CITE = "Cite the source."
VERSION = "agent-1"


def make(tmp_path, tables=None, thresholds=None, name="store.redb"):
    return elench.Engine.with_mocks(str(tmp_path / name), tables or {}, thresholds or {})


def agent(calls, good=lambda context, decoding: CITE in context):
    """A runner of two steps that records each call."""

    def run(context, task, decoding, prefix):
        calls.append({"context": context, "task": task, "decoding": decoding, "prefix": prefix})
        steps = list(prefix)
        for number in range(len(steps), 2):
            steps.append({"text": f"search {number}", "state": f"state {number}", "docs": [number]})
        return {"steps": steps, "answer": "good" if good(context, decoding) else "bad"}

    return run


def score(answer, steps):
    return float(answer == "good")


def test_a_python_runner_makes_each_run_of_a_step(tmp_path):
    calls = []
    engine = make(tmp_path, {"edits": [{"op": "add", "text": CITE}]})

    report = engine.evolve_rules_step("Which city?", "Give the city.", score, 1, runner=agent(calls), runner_version=VERSION)

    assert report["v_pre"] == 0 and report["outcome"] == {"status": "accepted", "v_post": 1.0}
    assert "- search 0 (step score" in report["evidence"] and "state 0" not in report["evidence"]
    assert calls[0]["decoding"] == {"sample": False, "number": 0} and calls[0]["prefix"] == []
    assert calls[0]["task"] == "Which city?" and calls[0]["context"] == ""
    # The sample runs go at the same time, so their order is not fixed.
    samples = sorted(calls[1:4], key=lambda call: call["decoding"]["number"])
    assert [call["decoding"] for call in samples] == [{"sample": True, "number": number} for number in range(3)]
    # A prefix has the text and the state of each step, and no other key of the runner.
    seed = [{"text": f"search {number}", "state": f"state {number}"} for number in range(2)]
    assert all(call["prefix"] == seed[: len(call["prefix"])] for call in samples)
    assert CITE in calls[4]["context"]


def test_the_runs_of_a_runner_come_from_the_cache_the_second_time(tmp_path):
    calls = []
    engine = make(tmp_path)
    for _ in range(2):
        run = engine.run_task("Which city?", runner=agent(calls), runner_version=VERSION)
        assert (run["answer"], run["steps"]) == ("bad", ["search 0", "search 1"])
    assert len(calls) == 1
    # A different version is a different runner: its runs are not in the cache.
    engine.run_task("Which city?", runner=agent(calls), runner_version="agent-2")
    assert len(calls) == 2


def test_the_runs_of_one_score_go_at_the_same_time(tmp_path):
    active, most = [0], [0]
    lock = threading.Lock()

    def slow(context, task, decoding, prefix):
        with lock:
            active[0] += 1
            most[0] = max(most[0], active[0])
        time.sleep(0.2)
        with lock:
            active[0] -= 1
        # Only the run with the number 1 is good: the score is the mean of three runs.
        return {"steps": [], "answer": "good" if decoding == {"sample": False, "number": 1} else "bad"}

    engine = make(tmp_path, thresholds={"eval_runs": 3, "min_gain": 0.1})
    started = time.monotonic()
    report = engine.evolve_rules_step("Which city?", "Give the city.", score, 1, runner=slow, runner_version=VERSION)

    assert report["v_pre"] == pytest.approx(1 / 3)
    # 3 runs for the score and 3 sample runs: two groups, each at the same time.
    assert most[0] == 3 and time.monotonic() - started < 1.0


def test_a_runner_needs_a_version_and_good_settings(tmp_path):
    engine = make(tmp_path)
    for version in (None, " "):
        with pytest.raises(ValueError, match="runner_version"):
            engine.run_task("Which city?", runner=agent([]), runner_version=version)
    for bad in ({"eval_runs": 0}, {"min_gain": 1.5}, {"min_gain": -0.1}):
        with pytest.raises(ValueError):
            make(tmp_path, thresholds=bad, name="bad.redb")


def test_an_exception_in_the_runner_comes_back_and_changes_nothing(tmp_path):
    engine = make(tmp_path)

    def broken(context, task, decoding, prefix):
        raise KeyError("no such task")

    with pytest.raises(KeyError, match="no such task"):
        engine.evolve_rules_step("Which city?", "Give the city.", score, 1, runner=broken, runner_version=VERSION)
    with pytest.raises(ValueError, match="result of the runner"):
        engine.run_task("Which city?", runner=lambda *arguments: {"answer": 1}, runner_version=VERSION)
    assert engine.head_generation() is None
    # The run with an error is not in the cache: a good runner of the same version runs.
    calls = []
    engine.run_task("Which city?", runner=agent(calls), runner_version=VERSION)
    assert len(calls) == 1


def test_a_runner_that_calls_its_engine_is_an_error_not_a_hang(tmp_path):
    engine = make(tmp_path)
    other = make(tmp_path, name="other.redb")

    def calls_engine(context, task, decoding, prefix):
        other.rules()  # a different engine is permitted
        engine.rules()
        return {"steps": [], "answer": "x"}

    with pytest.raises(RuntimeError, match="must not call"):
        engine.run_task("Which city?", runner=calls_engine, runner_version=VERSION)
