"""Per-project ``squant_scratch`` store (§4.10).

``sq.scratch()`` returns a read-write DuckDB connection to ``<scratch>/scratch.duckdb``, locked
down (SPEC-0009 §4.3 A2-r4: only the scratch dir, and the own project when it is writable, are
reachable; no extension; configuration locked). It never attaches the production DuckDB file and
never gives DuckDB a production Parquet path (§4.10 A2-r4). Production data is available only as
read-only relations ``pit_<dataset>`` registered over the SDK's own pyarrow scans and cut at the
process's ceiling C (rows known after C are absent; a macro ``realtime_end`` after C reads as
NULL). Python objects are not scanned by name: register them with ``con.register(name, obj)``.
The store is quota-limited (``SQUANT_SCRATCH_QUOTA_BYTES``):
once usage exceeds the quota, every further write raises :class:`ScratchQuotaExceeded` (an
``OSError``); a write that crosses the quota is applied, then raises, and is the last one accepted.
"""

from __future__ import annotations

import json
import os
from datetime import datetime
from pathlib import Path
from typing import Any

import duckdb
import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.dataset as ds

from squant._runtime import job as _job
from squant.data import _parquet_root, datetime_ns, lock_down
from squant.errors import ScratchQuotaExceeded

# Datasets with a point-in-time column exposed as `pit_<name>` (§4.10 A2-r4): name -> PIT column.
PIT_DATASETS = {
    "raw_ohlcv": "known_at_ns",
    "corporate_actions": "known_at",
    "macro_pit_vintages": "known_at",
    "fundamentals_pit": "known_at",
    "entity_map": "known_at",
    "index_membership_pit": "known_at",
    "estimates_pit": "known_at",
    "holdings_pit": "known_at",
    "peers": "known_at",
}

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
    """Quota-checked DuckDB connection to the scratch store.

    Only the methods below are exposed (no passthrough to the raw connection); ``cursor()``
    returns another quota-checked wrapper. The quota is checked before every statement and
    after it (with a checkpoint), so once usage exceeds the quota every later statement fails.
    Bound: one statement can overshoot the quota by the size of what it wrote, and plain file
    writes into ``artifacts/`` or ``tmp/`` are only counted at the next statement, the next
    :func:`write_artifact` and the host's next dispatch check for this project.
    """

    __slots__ = ("_con", "_root", "_pit")

    def __init__(self, con: duckdb.DuckDBPyConnection, root: Path, pit: dict[str, Any]) -> None:
        self._con = con
        self._root = root
        self._pit = pit
        for name, relation in pit.items():
            con.register(name, relation)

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

    def cursor(self) -> ScratchConnection:
        return ScratchConnection(self._con.cursor(), self._root, self._pit)

    def register(self, name: str, python_object: Any) -> ScratchConnection:
        """Registers a DataFrame/Arrow object as a view (no replacement scans, §4.3)."""
        if name.startswith("pit_"):
            raise ValueError("the pit_ prefix is reserved for production relations")
        self._con.register(name, python_object)
        return self

    def fetchall(self) -> list[Any]:
        return self._con.fetchall()

    def fetchone(self) -> Any:
        return self._con.fetchone()

    def fetchmany(self, size: int = 1) -> list[Any]:
        return self._con.fetchmany(size)

    def to_arrow_table(self) -> Any:
        return self._con.to_arrow_table()

    @property
    def description(self) -> Any:
        return self._con.description

    def close(self) -> None:
        self._con.close()

    def __enter__(self) -> ScratchConnection:
        return self

    def __exit__(self, *exc: object) -> None:
        self.close()


def ceiling_ns() -> int:
    """The process's ceiling C: the job's ``as_of_ceiling``, a kernel's ``SQUANT_AS_OF_CEILING``,
    else the current instant (never later than now)."""
    ctx = _job.current()
    if ctx is not None:
        return ctx.as_of_ceiling_ns
    value = os.environ.get("SQUANT_AS_OF_CEILING")
    now = datetime_ns(datetime.now().astimezone())
    if value:
        try:
            if value.isdigit():
                return min(int(value), now)
            return min(datetime_ns(datetime.fromisoformat(value.replace("Z", "+00:00"))), now)
        except ValueError:
            pass
    return now


def _pit_relations(c_ns: int) -> dict[str, Any]:
    """`pit_<dataset>` relations over the SDK's own pyarrow scans, cut at C (§4.10 A2-r4)."""
    root = _parquet_root()
    if root is None:
        return {}
    out: dict[str, Any] = {}
    c_ts = pa.scalar(c_ns, pa.timestamp("ns", tz="UTC"))
    for name, column in PIT_DATASETS.items():
        files = sorted(str(p) for p in (root / name).glob("**/*.parquet"))
        if not files:
            continue
        dataset = ds.dataset(files, format="parquet")
        if column not in dataset.schema.names:
            continue
        bound = pa.scalar(c_ns, pa.int64()) if column == "known_at_ns" else c_ts
        known = dataset.filter(ds.field(column) <= bound)
        if name == "macro_pit_vintages" and "realtime_end" in dataset.schema.names:
            # A revision made after C must not be visible: realtime_end > C reads as NULL.
            table = known.to_table()
            end = table.column("realtime_end")
            masked = pc.if_else(pc.greater(end, c_ts), pa.nulls(len(end), end.type), end)
            known = table.set_column(table.schema.get_field_index("realtime_end"), "realtime_end", masked)
        out["pit_" + name] = known
    return out


def scratch() -> ScratchConnection:
    """Read-write, locked-down scratch DuckDB with read-only `pit_*` production relations."""
    root = scratch_dir()
    con = duckdb.connect(str(root / "scratch.duckdb"))
    dirs = [str(root)]
    project = os.environ.get("SQUANT_PROJECT_ROOT")
    try:
        writable = json.loads(os.environ.get("SQUANT_WRITABLE_ROOTS") or "[]")
    except ValueError:
        writable = []
    if project and isinstance(writable, list) and project in writable:
        dirs.append(project)
    lock_down(con, dirs)
    return ScratchConnection(con, root, _pit_relations(ceiling_ns()))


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
