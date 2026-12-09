"""Point-in-time data accessors (Rule D3) over Sentinel's immutable, read-only storage.

``sq.macro`` and ``sq.prices`` require an explicit ``as_of_date`` (and ``sq.prices`` an explicit
adjustment mode). Both filter strictly by ``known_at <= as_of_date`` and, inside a job, reject an
``as_of_date`` later than the job's ``as_of_ceiling``. Data is read from the Parquet partitions
written by ``sentinel-storage`` under ``SENTINEL_PARQUET_ROOT``; the production DuckDB file is
only ever opened ``read_only=True``.

Every DuckDB connection this package opens is locked down before first use (SPEC-0009 §4.3
A2-r4): external access is limited to the Parquet root and the process's scratch dir, extensions
cannot be installed or loaded, and the configuration is locked. The SDK's query connection is
private to this module and never returned to user code.
"""

from __future__ import annotations

import os
import threading
from datetime import date, datetime, timezone
from pathlib import Path
from typing import Any, Literal

import duckdb
import numpy as np
import pyarrow as pa

from squant._figi import validate_figi
from squant._runtime import ceiling as _ceiling
from squant._runtime import job as _job

NS_PER_DAY = 86_400 * 1_000_000_000
ADJUSTMENTS = ("raw", "split_adjusted", "total_return")
_EPOCH = datetime(1970, 1, 1, tzinfo=timezone.utc)
DUCKDB_CONFIG = {"autoinstall_known_extensions": False, "autoload_known_extensions": False}

MACRO_SCHEMA = pa.schema(
    [
        pa.field("series_id", pa.string(), nullable=False),
        pa.field("observation_date", pa.date32(), nullable=False),
        pa.field("known_at", pa.timestamp("ns", tz="UTC"), nullable=False),
        pa.field("realtime_end", pa.timestamp("ns", tz="UTC"), nullable=True),
        pa.field("vintage_id", pa.string(), nullable=False),
        pa.field("value", pa.float64(), nullable=False),
        pa.field("is_preliminary", pa.bool_(), nullable=False),
        pa.field("source_provider", pa.string(), nullable=False),
        pa.field("snapshot_sha256", pa.binary(32), nullable=True),
    ]
)
OHLCV_SCHEMA = pa.schema(
    [pa.field("timestamp_ns", pa.int64(), nullable=False)]
    + [pa.field(n, pa.float64(), nullable=False) for n in ("open", "high", "low", "close", "volume")]
)
_SHARE_RATIO = {"split", "reverse_split", "bonus"}
_CASH = {"dividend", "jcp"}


def datetime_ns(value: datetime) -> int:
    """Exact epoch nanoseconds of an aware datetime."""
    delta = value.astimezone(timezone.utc) - _EPOCH
    return (delta.days * 86_400 + delta.seconds) * 1_000_000_000 + delta.microseconds * 1_000


def _epoch_day(value: date) -> int:
    return (value - date(1970, 1, 1)).days


def as_of_ns(as_of_date: Any) -> int:
    """Validates a mandatory ``as_of_date`` and returns its UTC epoch nanoseconds (Rule D3).

    * timezone-aware ``datetime`` -> that instant (microsecond precision);
    * timezone-aware ``pyarrow`` timestamp scalar -> that instant (nanosecond precision);
    * ``date`` ``d`` -> ``d`` 23:59:59.999999999 UTC;
    * naive ``datetime`` / naive Arrow timestamp -> ``TypeError`` (never read as local or UTC);
    * ``None`` -> ``ValueError``.

    Inside a job, an instant later than the job's ``as_of_ceiling`` raises
    ``ValueError("as_of_date beyond job ceiling")``.
    """
    if as_of_date is None:
        raise ValueError("as_of_date is mandatory (Rule D3): pass a date or an aware datetime")
    if isinstance(as_of_date, datetime):
        if as_of_date.tzinfo is None or as_of_date.utcoffset() is None:
            raise TypeError("as_of_date datetime must be timezone-aware (naive datetimes are ambiguous)")
        ns = datetime_ns(as_of_date)
    elif isinstance(as_of_date, date):
        ns = (_epoch_day(as_of_date) + 1) * NS_PER_DAY - 1
    elif isinstance(as_of_date, pa.TimestampScalar):
        if as_of_date.type.tz is None:
            raise TypeError("as_of_date Arrow timestamp must carry a timezone")
        if not as_of_date.is_valid:
            raise ValueError("as_of_date is null")
        ns = as_of_date.cast(pa.timestamp("ns", tz="UTC")).value
    else:
        raise TypeError(f"as_of_date must be a date or datetime, not {type(as_of_date).__name__}")
    ctx = _job.current()
    if ctx is not None and ns > ctx.as_of_ceiling_ns:
        raise ValueError("as_of_date beyond job ceiling")
    kernel = _ceiling.kernel_ceiling_ns()
    if ctx is None and kernel is not None and ns > kernel:
        raise ValueError("as_of_date beyond kernel ceiling")
    return ns


def _parquet_root() -> Path | None:
    value = os.environ.get("SENTINEL_PARQUET_ROOT")
    return Path(value) if value else None


def _files(dataset: str, pattern: str = "*.parquet") -> list[str]:
    root = _parquet_root()
    if root is None:
        return []
    return sorted(str(p) for p in (root / dataset).glob(f"**/{pattern}"))


def _sql_list(paths: list[str]) -> str:
    return "[" + ", ".join("'" + p.replace("'", "''") + "'" for p in paths) + "]"


def lock_down(con: duckdb.DuckDBPyConnection, directories: list[str]) -> None:
    """Applies the SPEC-0009 §4.3 lockdown, in the required order, before any other statement.

    DuckDB refuses to change ``allowed_directories`` once external access is off, and refuses the
    same settings in ``duckdb.connect(config=...)``; ``lock_configuration`` then freezes them.
    """
    for statement in (
        f"SET allowed_directories = {_sql_list(directories)}",
        "SET allowed_paths = []",
        "SET autoinstall_known_extensions = false",
        "SET autoload_known_extensions = false",
        "SET enable_external_access = false",
        "SET lock_configuration = true",
    ):
        con.execute(statement)


def _scratch_env_dir() -> str | None:
    value = os.environ.get("SENTINEL_SCRATCH_DIR")
    return value or None


_query_lock = threading.Lock()
_query_con: duckdb.DuckDBPyConnection | None = None


def _query_connection() -> duckdb.DuckDBPyConnection:
    """The SDK's private, locked query connection (created once per process).

    With a production DuckDB configured it is that file opened ``read_only=True`` (so any later
    ``duckdb.connect`` of the same file in this process shares this locked instance); otherwise
    an in-memory database. Allowed directories: the Parquet root and the scratch dir.
    """
    global _query_con
    with _query_lock:
        if _query_con is None:
            prod = os.environ.get("SENTINEL_READONLY_DUCKDB")
            if prod and Path(prod).is_file():
                con = duckdb.connect(prod, read_only=True)
            else:
                con = duckdb.connect(":memory:")
            dirs = [str(p) for p in (_parquet_root(), _scratch_env_dir()) if p]
            lock_down(con, dirs)
            _query_con = con
        return _query_con


class _Cursor:
    """A cursor on the SDK query connection, closed after use (the connection stays private)."""

    def __enter__(self) -> duckdb.DuckDBPyConnection:
        self._cur = _query_connection().cursor()
        return self._cur

    def __exit__(self, *exc: object) -> None:
        self._cur.close()


def _reset_query_connection() -> None:
    """Test hook: drop the cached SDK connection (the next use re-reads the environment)."""
    global _query_con
    with _query_lock:
        if _query_con is not None:
            _query_con.close()
        _query_con = None


def _connect() -> _Cursor:
    return _Cursor()


def readonly_connection() -> duckdb.DuckDBPyConnection:
    """A connection to the production DuckDB file, ``read_only=True``.

    It is opened after the SDK's locked instance of the same file, so it shares that instance and
    its lockdown (§4.3); it is a separate connection object, never the SDK's own.
    """
    path = os.environ.get("SENTINEL_READONLY_DUCKDB")
    if not path:
        raise RuntimeError("no production DuckDB is configured (SENTINEL_READONLY_DUCKDB)")
    _query_connection()
    return duckdb.connect(path, read_only=True)


def macro(
    series_id: str,
    *,
    as_of_date: date | datetime,
    include_preliminary: bool = False,
) -> pa.Table:
    """Point-in-time macro series: per observation date, the latest vintage known at ``as_of_date``."""
    asof = as_of_ns(as_of_date)
    if not isinstance(series_id, str) or not series_id:
        raise ValueError("series_id must be a non-empty string")
    files = _files("macro_pit_vintages")
    if not files:
        return MACRO_SCHEMA.empty_table()
    query = """
        SELECT series_id, observation_date, known_at, realtime_end, vintage_id, value,
               is_preliminary, source_provider, snapshot_sha256
        FROM read_parquet(?, hive_partitioning = false)
        WHERE series_id = ?
          AND known_at <= ?
          AND (realtime_end IS NULL OR ? < realtime_end)
          AND (? OR NOT is_preliminary)
        QUALIFY row_number() OVER (
            PARTITION BY observation_date ORDER BY known_at DESC, vintage_id DESC) = 1
        ORDER BY observation_date
    """
    with _connect() as con:
        raw = con.sql(query, params=[files, series_id, asof, asof, bool(include_preliminary)]).to_arrow_table()
    columns = []
    for field in MACRO_SCHEMA:
        columns.append(raw.column(field.name).cast(field.type))
    return pa.Table.from_arrays(columns, schema=MACRO_SCHEMA)


def _bounds(start_date: date | None, end_date: date | None) -> tuple[int, int]:
    lo = -(2**63)
    hi = 2**63 - 1
    if start_date is not None:
        lo = _epoch_day(start_date) * NS_PER_DAY
    if end_date is not None:
        hi = (_epoch_day(end_date) + 1) * NS_PER_DAY - 1
    if lo > hi:
        raise ValueError("start_date is after end_date")
    return lo, hi


def prices(
    figi: str,
    *,
    as_of_date: date | datetime,
    adjustment: Literal["raw", "split_adjusted", "total_return"],
    start_date: date | None = None,
    end_date: date | None = None,
) -> pa.Table:
    """OHLCV bars knowable at ``as_of_date`` with an explicit adjustment mode.

    Adjustments are event-driven and never leak: only actions announced (``known_at``) and gone
    ex by ``as_of_date`` adjust bars strictly before their ex-date (``sentinel_core`` semantics).
    """
    asof = as_of_ns(as_of_date)
    if adjustment not in ADJUSTMENTS:
        raise ValueError(f"adjustment must be one of {ADJUSTMENTS}, got {adjustment!r}")
    validate_figi(figi)
    lo, hi = _bounds(start_date, end_date)
    files = _files("raw_ohlcv", f"{figi}-*.parquet")
    if not files:
        return OHLCV_SCHEMA.empty_table()
    with _connect() as con:
        bars = con.sql(
            """
            SELECT timestamp_ns, open, high, low, close, volume
            FROM read_parquet(?, hive_partitioning = false)
            WHERE figi = ? AND known_at_ns <= ? AND timestamp_ns <= ?
            ORDER BY timestamp_ns
            """,
            params=[files, figi, asof, hi],
        ).to_arrow_table()
        actions = None
        action_files = _files("corporate_actions")
        if adjustment != "raw" and action_files and bars.num_rows:
            actions = con.sql(
                """
                SELECT kind, ex_date, known_at, ratio_numerator, ratio_denominator, cash_amount
                FROM read_parquet(?, hive_partitioning = false)
                WHERE figi = ?
                """,
                params=[action_files, figi],
            ).to_arrow_table()
    ts = bars.column("timestamp_ns").to_numpy().astype(np.int64)
    cols = {n: bars.column(n).to_numpy().astype(np.float64) for n in ("open", "high", "low", "close", "volume")}
    if actions is not None and actions.num_rows:
        price_factor, split_factor = _factors(ts, cols["close"], actions.to_pylist(), adjustment, asof)
        for n in ("open", "high", "low", "close"):
            cols[n] = cols[n] * price_factor
        cols["volume"] = cols["volume"] / split_factor
    keep = ts >= lo
    arrays = [pa.array(ts[keep], pa.int64())] + [
        pa.array(cols[n][keep], pa.float64()) for n in ("open", "high", "low", "close", "volume")
    ]
    return pa.Table.from_arrays(arrays, schema=OHLCV_SCHEMA)


def _event_factors(ts: np.ndarray, close: np.ndarray, event: dict[str, Any]) -> tuple[float, float]:
    kind = event["kind"]
    if kind in _SHARE_RATIO:
        num, den = event["ratio_numerator"], event["ratio_denominator"]
        if not (np.isfinite(num) and np.isfinite(den) and num > 0 and den > 0):
            raise ValueError(f"{kind} on {event['ex_date']} needs a positive finite ratio")
        ratio = num / den
        if (ratio > 1.0) != (kind in ("split", "bonus")) or ratio == 1.0:
            raise ValueError(f"{kind} on {event['ex_date']} has inconsistent ratio {num}/{den}")
        factor = den / num
        return factor, factor
    if kind in _CASH:
        cash = event["cash_amount"]
        if cash is None or not np.isfinite(cash) or cash <= 0:
            raise ValueError(f"{kind} on {event['ex_date']} needs a positive cash_amount")
        idx = int(np.searchsorted(ts, _epoch_day(event["ex_date"]) * NS_PER_DAY, side="left"))
        if idx == 0:
            return 1.0, 1.0
        prev = float(close[idx - 1])
        if not (np.isfinite(prev) and prev > 0) or cash >= prev:
            raise ValueError(f"{kind} on {event['ex_date']} cash {cash} is not below previous close {prev}")
        return 1.0, 1.0 - cash / prev
    return 1.0, 1.0


def _factors(
    ts: np.ndarray, close: np.ndarray, actions: list[dict[str, Any]], mode: str, asof: int
) -> tuple[np.ndarray, np.ndarray]:
    as_of_day = asof // NS_PER_DAY
    include_cash = mode == "total_return"
    visible = [
        a
        for a in actions
        if a["known_at"] <= asof
        and _epoch_day(a["ex_date"]) <= as_of_day
        and (include_cash or a["kind"] not in _CASH)
    ]
    visible.sort(key=lambda a: a["ex_date"])
    days: list[int] = []
    split: list[float] = []
    total: list[float] = []
    for event in visible:
        s, t = _event_factors(ts, close, event)
        day = _epoch_day(event["ex_date"])
        if days and days[-1] == day:
            split[-1] *= s
            total[-1] *= t
        else:
            days.append(day)
            split.append(s)
            total.append(t)
    cum_split = np.append(np.cumprod(np.array(split[::-1]))[::-1], 1.0) if split else np.ones(1)
    cum_total = np.append(np.cumprod(np.array(total[::-1]))[::-1], 1.0) if total else np.ones(1)
    idx = np.searchsorted(np.array(days, dtype=np.int64), ts // NS_PER_DAY, side="right")
    price = cum_total[idx] if include_cash else cum_split[idx]
    return price, cum_split[idx]
