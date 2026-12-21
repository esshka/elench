"""Check release assertions without loading a local binding."""

import pytest

from .baseline import FIXTURES, python_session
from .rc_report import stats


def test_release_median_and_range():
    assert stats([6, 1, 4, 9, 2]) == [4, 1, 9]


@pytest.mark.parametrize(
    "version,expected", [("0.3.0-rc.1", "0.3.0rc1"), ("0.2.0", "0.2.0")]
)
def test_python_version_is_explicit(monkeypatch, version, expected):
    import json
    from . import baseline

    def fake(_command, request):
        assert json.loads(request)["version"] == expected
        return ["[]"]

    monkeypatch.setattr(baseline, "invoke", fake)
    assert python_session("python", "store", {}, version) == []
    assert FIXTURES["version"] == "0.2.0"
