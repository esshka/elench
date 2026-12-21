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


def test_exchange_accepts_only_the_golden_order(tmp_path):
    import base64
    import json

    from .exchange import encode, restore
    from .portable_identity import ORDER

    manifest = (ORDER / "context.lock").read_bytes()
    pack = b"ELP1" + b"".join(p.read_bytes() for p in sorted((ORDER / "objects").iterdir()))
    for name in ("rust", "python"):
        folder = tmp_path / name
        folder.mkdir()
        (folder / "context.lock").write_bytes(manifest)
        (folder / "objects.pack").write_bytes(pack)
    data = encode(tmp_path)
    restore(tmp_path / "copy", data)
    assert encode(tmp_path / "copy") == data
    invalid = json.loads(data)
    invalid["rust"]["../marker"] = base64.b64encode(b"private").decode()
    with pytest.raises(ValueError):
        restore(tmp_path / "invalid", json.dumps(invalid))
    assert not (tmp_path / "invalid").exists()
    (tmp_path / "rust" / "objects.pack").write_bytes(pack + b"private")
    with pytest.raises(ValueError):
        encode(tmp_path)
