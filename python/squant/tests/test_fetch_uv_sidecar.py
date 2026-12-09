"""`scripts/fetch_uv_sidecar.py`: every mismatch fails and nothing is written (§6.1 incr. 3)."""

from __future__ import annotations

import hashlib
import importlib.util
import io
import zipfile
from pathlib import Path

import pytest

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "fetch_uv_sidecar.py"
_spec = importlib.util.spec_from_file_location("fetch_uv_sidecar", SCRIPT)
assert _spec is not None and _spec.loader is not None
fus = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(fus)

TARGET = "x86_64-pc-windows-msvc"
EXE = b"MZ fake uv executable"


def archive(exe: bytes = EXE) -> bytes:
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w") as zf:
        zf.writestr("uv.exe", exe)
        zf.writestr("uvx.exe", b"other")
    return buf.getvalue()


def downloader(blob: bytes, published: str | None = None):
    def download(url: str, limit: int = 0) -> bytes:  # noqa: ARG001
        if url.endswith(".sha256"):
            digest = published or hashlib.sha256(blob).hexdigest()
            return f"{digest}  uv-{TARGET}.zip\n".encode()
        assert url == f"{fus.RELEASES}/0.13.13/uv-{TARGET}.zip"
        return blob

    return download


def test_pin_file_covers_the_release_targets() -> None:
    version, pins = fus.load_pin()
    assert version == "0.13.13"
    assert set(pins) >= {"x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-apple-darwin"}
    assert all(len(v) == 64 for v in pins.values())


def test_verified_executable_is_returned() -> None:
    pins = {TARGET: hashlib.sha256(EXE).hexdigest()}
    assert fus.sidecar(TARGET, "0.13.13", pins, downloader(archive())) == EXE


def test_archive_checksum_mismatch_fails() -> None:
    pins = {TARGET: hashlib.sha256(EXE).hexdigest()}
    with pytest.raises(fus.SidecarError, match="published"):
        fus.sidecar(TARGET, "0.13.13", pins, downloader(archive(), published="0" * 64))


def test_executable_pin_mismatch_fails() -> None:
    pins = {TARGET: "f" * 64}
    with pytest.raises(fus.SidecarError, match="pinned"):
        fus.sidecar(TARGET, "0.13.13", pins, downloader(archive()))


def test_unknown_target_fails() -> None:
    with pytest.raises(fus.SidecarError, match="no SHA-256 pinned"):
        fus.sidecar("riscv64-unknown-linux-gnu", "0.13.13", {}, downloader(archive()))


def test_main_writes_nothing_on_mismatch(tmp_path: Path, monkeypatch) -> None:
    monkeypatch.setattr(fus, "fetch", downloader(archive(b"tampered")))
    out = tmp_path / "binaries"
    assert fus.main(["--target", TARGET, "--out", str(out)]) == 1
    assert not out.exists() or not any(out.iterdir())
