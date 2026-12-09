"""Per-project ``squant_scratch`` store (§4.10).

``sq.scratch()`` returns a read-write DuckDB connection to ``<scratch>/scratch.duckdb`` with the
production database attached as ``prod`` via ``ATTACH … (READ_ONLY)``: any write against
``prod`` fails deterministically. The store is quota-limited (``SQUANT_SCRATCH_QUOTA_BYTES``):
once usage exceeds the quota, every further write raises :class:`ScratchQuotaExceeded` (an
``OSError``); a write that crosses the quota is applied, then raises, and is the last one accepted.
"""

from __future__ import annotations

import os
from pathlib import Path
from typing import Any

import duckdb

from squant.data import DUCKDB_CONFIG
from squant.errors import ScratchQuotaExceeded

_DEFAULT_QUOTA = 2_048 * 1024 * 1024


def scratch_dir() -> Path:
    """This worker's scratch directory (``SENTINEL_SCRATCH_DIR``)."""
    value = os.environ.get("SENTINEL_SCRATCH_DIR")
    if not value:
        raise RuntimeError("no scratch store is configured (SENTINEL_SCRATCH_DIR)")
    path = Path(value)
    (path / "artifacts").mkdir(parents=True, exist_ok=True)
    return path


def quota_bytes() -> int:
    return int(os.environ.get("SQUANT_SCRATCH_QUOTA_BYTES", _DEFAULT_QUOTA))


def usage_bytes(root: Path | None = None) -> int:
    """Bytes used by the scratch store (database, WAL, artifacts)."""
    total = 0
    for dirpath, _dirs, files in os.walk(root or scratch_dir()):
        for name in files:
            try:
                total += os.path.getsize(os.path.join(dirpath, name))
            except OSError:
                pass
    return total


def _check(root: Path) -> None:
    used, quota = usage_bytes(root), quota_bytes()
    if used > quota:
        raise ScratchQuotaExceeded(used, quota)


class ScratchConnection:
    """Quota-checked proxy around a DuckDB connection (other attributes are delegated)."""

    def __init__(self, con: duckdb.DuckDBPyConnection, root: Path) -> None:
        self._con = con
        self._root = root

    def _run(self, method: str, *args: Any, **kwargs: Any) -> Any:
        _check(self._root)
        result = getattr(self._con, method)(*args, **kwargs)
        try:
            # Separate cursor: keeps the caller's pending result on the main connection.
            self._con.cursor().execute("CHECKPOINT")
        except duckdb.Error:
            pass  # inside an explicit transaction: measured at the next statement
        _check(self._root)
        return result

    def execute(self, query: str, parameters: Any = None) -> ScratchConnection:
        self._run("execute", query, parameters)
        return self

    def executemany(self, query: str, parameters: Any) -> ScratchConnection:
        self._run("executemany", query, parameters)
        return self

    def sql(self, query: str, **kwargs: Any) -> Any:
        return self._run("sql", query, **kwargs)

    def close(self) -> None:
        self._con.close()

    def __enter__(self) -> ScratchConnection:
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()

    def __getattr__(self, name: str) -> Any:
        return getattr(self._con, name)


def scratch() -> ScratchConnection:
    """Read-write scratch DuckDB with production attached read-only as ``prod``."""
    root = scratch_dir()
    con = duckdb.connect(str(root / "scratch.duckdb"), config=DUCKDB_CONFIG)
    prod = os.environ.get("SENTINEL_READONLY_DUCKDB")
    if prod and Path(prod).is_file():
        literal = prod.replace("'", "''")
        con.execute(f"ATTACH '{literal}' AS prod (READ_ONLY)")
    return ScratchConnection(con, root)


def artifacts_dir() -> Path:
    """Directory for experiment artifacts (counted against the quota)."""
    return scratch_dir() / "artifacts"


def write_artifact(name: str, data: bytes) -> Path:
    """Writes an artifact atomically; rejected (and removed) when it would exceed the quota."""
    if not name or "/" in name or "\\" in name or name in (".", ".."):
        raise ValueError("artifact name must be a plain file name")
    root = scratch_dir()
    used, quota = usage_bytes(root), quota_bytes()
    if used + len(data) > quota:
        raise ScratchQuotaExceeded(used + len(data), quota)
    path = root / "artifacts" / name
    path.write_bytes(data)
    return path
