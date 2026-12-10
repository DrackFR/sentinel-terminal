"""Data access through the Sentinel host (``sq.data.*``).

Python never calls a vendor: every accessor asks the host over the worker channel, which
serves it from the same code paths the desktop uses (stored bars, point-in-time macro
vintages, ``fetch_dataset_arrow`` datasets, company data) and clamps ``as_of`` to the job's
knowledge ceiling (Rule D3). Tables arrive as Arrow IPC and are returned as pandas (default),
polars (``frame="polars"``) or ``pyarrow.Table`` (``frame="arrow"``).
"""

from __future__ import annotations

import contextlib
import contextvars
import datetime as dt
from typing import Any, Iterator, Optional, Union

from . import _arrow
from ._runtime import job as _job
from ._runtime.channel import get_channel

AsOf = Union[str, dt.date, dt.datetime, None]

_as_of_var: contextvars.ContextVar[Optional[dt.datetime]] = contextvars.ContextVar("squant_as_of", default=None)


def _to_instant(value: AsOf) -> Optional[dt.datetime]:
    if value is None:
        return None
    if isinstance(value, dt.datetime):
        if value.tzinfo is None:
            raise ValueError("as_of datetimes must be timezone-aware (UTC)")
        return value.astimezone(dt.timezone.utc)
    if isinstance(value, dt.date):
        return dt.datetime.combine(value, dt.time(23, 59, 59, 999999), dt.timezone.utc)
    return _job.parse_instant(str(value))


def _effective_as_of(as_of: AsOf) -> Optional[str]:
    """Explicit ``as_of`` > ``sq.as_of`` block > the job ceiling; never after the ceiling."""
    value = _to_instant(as_of) or _as_of_var.get()
    ctx = _job.current()
    ceiling = ctx.as_of_ceiling if ctx is not None else None
    if value is None:
        return _job.format_instant(ceiling) if ceiling is not None else None
    if ceiling is not None and value > ceiling:
        raise ValueError(
            f"as_of {_job.format_instant(value)} is after this job's knowledge ceiling "
            f"{_job.format_instant(ceiling)} (no look-ahead)"
        )
    return _job.format_instant(value)


@contextlib.contextmanager
def as_of(value: AsOf) -> Iterator[Optional[str]]:
    """Default knowledge cutoff for every ``sq.data`` call in the block."""
    instant = _to_instant(value)
    ctx = _job.current()
    if instant is not None and ctx is not None and instant > ctx.as_of_ceiling:
        raise ValueError("as_of is after this job's knowledge ceiling (no look-ahead)")
    token = _as_of_var.set(instant)
    try:
        yield _job.format_instant(instant) if instant is not None else None
    finally:
        _as_of_var.reset(token)


def _date(value: Union[str, dt.date, None], field: str) -> Optional[str]:
    if value is None:
        return None
    if isinstance(value, dt.datetime):
        return value.date().isoformat()
    if isinstance(value, dt.date):
        return value.isoformat()
    text = str(value).strip()
    dt.date.fromisoformat(text)  # validates
    return text


def _call(method: str, params: dict) -> tuple[dict, Optional[bytes]]:
    params = {k: v for k, v in params.items() if v is not None}
    return get_channel().call(method, params)


def _table(method: str, params: dict, frame: str) -> Any:
    if frame not in _arrow.FRAMES:
        raise ValueError(f"frame must be one of {', '.join(_arrow.FRAMES)}")
    meta, blob = _call(method, params)
    if blob is None:
        raise RuntimeError(f"`{method}` returned no table: {meta.get('message', 'empty answer')}")
    return _arrow.to_frame(_arrow.from_ipc(blob), frame)


def _is_figi(text: str) -> bool:
    return len(text) == 12 and text[:3] == "BBG" and text.isalnum() and text.isupper()


def resolve(symbol: str, exchange: Optional[str] = None, asset_class: Optional[str] = None) -> Optional[dict]:
    """Canonical identity of a typed symbol (``{"figi", "symbol_display", ...}``) or ``None``.

    Uses the host's deterministic resolver; never invents a FIGI.
    """
    meta, _ = _call("data.resolve", {"symbol": symbol, "exchange": exchange, "asset_class": asset_class})
    return meta.get("identity")


def figi_of(symbol_or_figi: str) -> str:
    text = symbol_or_figi.strip()
    if _is_figi(text):
        return text
    parts = text.split()
    identity = resolve(parts[0], parts[1] if len(parts) > 1 else None)
    if not identity or not identity.get("figi"):
        raise LookupError(f"cannot resolve `{text}` to a FIGI")
    return str(identity["figi"])


def ohlcv(
    security: str,
    start: Union[str, dt.date, None] = None,
    end: Union[str, dt.date, None] = None,
    as_of: AsOf = None,
    interval: str = "1d",
    frame: str = "pandas",
) -> Any:
    """Raw OHLCV bars (as traded; adjusted modes are not served yet).

    ``security`` is a FIGI or a symbol the host resolves (``"AAPL US"``, ``"PETR4 B3"``).
    Columns: ``timestamp_ns, open, high, low, close, volume`` (+ ``time`` for pandas/polars).
    """
    params = {
        "figi": figi_of(security),
        "start": _date(start, "start"),
        "end": _date(end, "end"),
        "as_of": _effective_as_of(as_of),
        "interval": interval,
        "mode": "raw",
    }
    out = _table("data.ohlcv", params, frame)
    return _with_time(out, frame)


def _with_time(out: Any, frame: str) -> Any:
    if frame == "pandas" and "timestamp_ns" in out.columns:
        import pandas as pd

        out.insert(0, "time", pd.to_datetime(out["timestamp_ns"], unit="ns", utc=True))
    elif frame == "polars" and "timestamp_ns" in out.columns:
        import polars as pl

        out = out.with_columns(pl.from_epoch("timestamp_ns", time_unit="ns").dt.replace_time_zone("UTC").alias("time"))
    return out


def dataset(
    name: str,
    key: str,
    params: Optional[dict] = None,
    as_of: AsOf = None,
    frame: str = "pandas",
) -> Any:
    """Any dataset the desktop's ``fetch_dataset_arrow`` serves (e.g. ``fa.statements``,
    ``stat.returns``, ``mkt.movers``, ``mkt.heatmap``), with the same ``key``/``params``."""
    payload = {
        "dataset": name,
        "key": key,
        "params": {k: str(v) for k, v in (params or {}).items()},
        "as_of": _effective_as_of(as_of),
    }
    return _table("data.dataset", payload, frame)


def macro(
    series_id: str,
    start: Union[str, dt.date, None] = None,
    as_of: AsOf = None,
    include_preliminary: bool = False,
    frame: str = "pandas",
) -> Any:
    """Point-in-time macro observations (``fred.UNRATE``…): every vintage known at ``as_of``.

    Columns: ``series_id, observation_date, known_at, realtime_end, vintage_id, value,
    is_preliminary, source_provider``. Use :func:`macro_latest` for one value per date.
    """
    payload = {
        "series_id": series_id,
        "start": _date(start, "start"),
        "as_of": _effective_as_of(as_of),
        "include_preliminary": bool(include_preliminary),
    }
    return _table("data.macro", payload, frame)


def macro_latest(series_id: str, start: Union[str, dt.date, None] = None, as_of: AsOf = None) -> Any:
    """The point-in-time series: for each observation date, the vintage current at ``as_of``."""
    df = macro(series_id, start=start, as_of=as_of)
    if df.empty:
        return df[["observation_date", "value"]]
    df = df.sort_values(["observation_date", "known_at", "vintage_id"])
    return df.groupby("observation_date", as_index=False).last()[["observation_date", "value", "known_at"]]


def company(security: str, kind: str = "profile", as_of: AsOf = None) -> dict:
    """Company data the host serves (``company.data``: profile, facts, statements…) as JSON."""
    meta, _ = _call("data.company", {"figi": figi_of(security), "kind": kind, "as_of": _effective_as_of(as_of)})
    return meta.get("data", meta)


def fundamentals(security: str, statement: str = "income", freq: str = "annual", as_of: AsOf = None, frame: str = "pandas") -> Any:
    """A financial statement table (``fa.statements``)."""
    return dataset("fa.statements", figi_of(security), {"statement": statement, "freq": freq}, as_of=as_of, frame=frame)


def members(index: str = "IDX.SP500", as_of: AsOf = None, frame: str = "pandas") -> Any:
    """Members of an index the host knows (``IDX.SP500``, ``IDX.NDX``, ``IDX.DJI``, ``IDX.IBOV``)."""
    return dataset("mkt.heatmap", index, as_of=as_of, frame=frame)


def movers(market: str = "US", window: str = "1D", n: int = 10, as_of: AsOf = None, frame: str = "pandas") -> Any:
    """Ranked movers of a market (the ``MOST`` board)."""
    return dataset("mkt.movers", f"MOST.{market}", {"market": market, "window": window, "n": n}, as_of=as_of, frame=frame)
