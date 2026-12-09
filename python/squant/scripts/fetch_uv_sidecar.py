"""Places the pinned `uv` sidecar for a release build (SPEC-0009 §6.1 increment 3, §4.5).

    python python/squant/scripts/fetch_uv_sidecar.py --target <triple> --out apps/desktop/src-tauri/binaries/

Downloads the `uv` archive of the version pinned in ``python/squant/uv-runtime.toml`` for the
target, checks it against the ``<archive>.sha256`` file published with the release, extracts the
executable, checks it against the SHA-256 pinned in ``uv-runtime.toml`` and writes
``uv-<target-triple>[.exe]`` (the ``bundle.externalBin`` naming). Any mismatch exits non-zero and
writes nothing. Stdlib only.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import os
import sys
import tarfile
import tomllib
import urllib.request
import zipfile
from pathlib import Path

RELEASES = "https://github.com/astral-sh/uv/releases/download"
PIN_FILE = Path(__file__).resolve().parents[1] / "uv-runtime.toml"
MAX_ARCHIVE_BYTES = 256 * 1024 * 1024


class SidecarError(Exception):
    pass


def load_pin(path: Path = PIN_FILE) -> tuple[str, dict[str, str]]:
    with path.open("rb") as fh:
        data = tomllib.load(fh)
    version = data.get("version")
    hashes = data.get("sha256")
    if not isinstance(version, str) or not isinstance(hashes, dict):
        raise SidecarError(f"{path}: needs `version` and a [sha256] table")
    return version, {str(k): str(v).lower() for k, v in hashes.items()}


def archive_name(target: str) -> str:
    return f"uv-{target}.zip" if "windows" in target else f"uv-{target}.tar.gz"


def exe_name(target: str) -> str:
    return "uv.exe" if "windows" in target else "uv"


def fetch(url: str, limit: int = MAX_ARCHIVE_BYTES) -> bytes:
    if not url.startswith("https://"):
        raise SidecarError(f"refusing non-HTTPS URL {url}")
    with urllib.request.urlopen(url, timeout=120) as resp:  # noqa: S310 - https only, checked above
        data = resp.read(limit + 1)
    if len(data) > limit:
        raise SidecarError(f"{url}: larger than {limit} bytes")
    return data


def published_sha256(text: str) -> str:
    token = text.strip().split()[0].lower() if text.strip() else ""
    if len(token) != 64 or any(c not in "0123456789abcdef" for c in token):
        raise SidecarError(f"unreadable published checksum {text[:80]!r}")
    return token


def extract(archive: bytes, target: str) -> bytes:
    """Returns the bytes of the `uv` executable inside the release archive."""
    wanted = exe_name(target)
    if archive_name(target).endswith(".zip"):
        with zipfile.ZipFile(io.BytesIO(archive)) as zf:
            names = [n for n in zf.namelist() if n.rsplit("/", 1)[-1] == wanted]
            if len(names) != 1:
                raise SidecarError(f"expected one {wanted} in the archive, found {names}")
            return zf.read(names[0])
    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as tf:
        members = [m for m in tf.getmembers() if m.isfile() and m.name.rsplit("/", 1)[-1] == wanted]
        if len(members) != 1:
            raise SidecarError(f"expected one {wanted} in the archive, found {[m.name for m in members]}")
        fh = tf.extractfile(members[0])
        if fh is None:
            raise SidecarError(f"cannot read {members[0].name}")
        return fh.read()


def sidecar(target: str, version: str, pins: dict[str, str], download=fetch) -> bytes:
    """Downloads and verifies; returns the executable bytes (nothing is written here)."""
    if target not in pins:
        raise SidecarError(f"no SHA-256 pinned for target {target} in uv-runtime.toml")
    archive_url = f"{RELEASES}/{version}/{archive_name(target)}"
    archive = download(archive_url)
    expected_archive = published_sha256(download(archive_url + ".sha256", 4096).decode("utf-8", "replace"))
    got = hashlib.sha256(archive).hexdigest()
    if got != expected_archive:
        raise SidecarError(f"{archive_name(target)}: SHA-256 {got} != published {expected_archive}")
    exe = extract(archive, target)
    got = hashlib.sha256(exe).hexdigest()
    if got != pins[target]:
        raise SidecarError(f"{exe_name(target)} for {target}: SHA-256 {got} != pinned {pins[target]}")
    return exe


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("--target", required=True, help="Rust target triple, e.g. x86_64-pc-windows-msvc")
    parser.add_argument("--out", required=True, type=Path, help="directory for uv-<triple>[.exe]")
    args = parser.parse_args(argv)
    try:
        version, pins = load_pin()
        exe = sidecar(args.target, version, pins, fetch)
    except (SidecarError, OSError, tomllib.TOMLDecodeError) as exc:
        print(f"fetch_uv_sidecar: {exc}", file=sys.stderr)
        return 1
    args.out.mkdir(parents=True, exist_ok=True)
    suffix = ".exe" if "windows" in args.target else ""
    dest = args.out / f"uv-{args.target}{suffix}"
    tmp = dest.with_name(dest.name + ".partial")
    tmp.write_bytes(exe)
    if not suffix:
        os.chmod(tmp, 0o755)
    os.replace(tmp, dest)
    print(f"fetch_uv_sidecar: wrote {dest} (uv {version}, sha256 {pins[args.target]})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
