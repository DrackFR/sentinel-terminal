"""Hermetic fixtures: a Parquet root laid out like ``sentinel-storage`` writes it."""

from __future__ import annotations

from collections.abc import Iterator
from datetime import date, datetime, timezone
from pathlib import Path

import pyarrow as pa
import pyarrow.compute as pc
import pyarrow.parquet as pq
import pytest

from squant._runtime import job as _job

FIGI = "BBG000BLNNH6"
NS_PER_DAY = 86_400 * 1_000_000_000


def ns(dt: datetime) -> int:
    delta = dt - datetime(1970, 1, 1, tzinfo=timezone.utc)
    return (delta.days * 86_400 + delta.seconds) * 1_000_000_000 + delta.microseconds * 1_000


def utc(*args: int) -> datetime:
    return datetime(*args, tzinfo=timezone.utc)


def day_ns(d: date) -> int:
    return (d - date(1970, 1, 1)).days * NS_PER_DAY


def write_macro(root: Path) -> None:
    """ALFRED-style CPI vintages: Jan-2024 published 2024-02-13, revised 2024-03-12."""
    rows = [
        # observation, known_at, vintage, value, preliminary
        (date(2023, 12, 1), utc(2024, 1, 11, 13, 30), "2024-01-11", 306.746, False),
        (date(2024, 1, 1), utc(2024, 2, 13, 13, 30), "2024-02-13", 308.417, False),
        (date(2024, 1, 1), utc(2024, 3, 12, 12, 30), "2024-03-12", 308.900, False),
        (date(2024, 2, 1), utc(2024, 3, 12, 12, 30), "2024-03-12", 310.326, True),
    ]
    table = pa.table(
        {
            "series_id": pa.array(["FRED:CPIAUCSL"] * len(rows), pa.string()),
            "observation_date": pa.array([r[0] for r in rows], pa.date32()),
            "known_at": pa.array([ns(r[1]) for r in rows], pa.int64()),
            "realtime_end": pa.array([None] * len(rows), pa.int64()),
            "vintage_id": pa.array([r[2] for r in rows], pa.string()),
            "value": pa.array([r[3] for r in rows], pa.float64()),
            "is_preliminary": pa.array([r[4] for r in rows], pa.bool_()),
            "source_provider": pa.array(["alfred"] * len(rows), pa.string()),
            "snapshot_sha256": pa.array([b"\x01" * 32] * len(rows), pa.binary(32)),
        }
    )
    for year in (2023, 2024):
        part = table.filter(pc.equal(pc.year(table["observation_date"]), year))
        out = root / "macro_pit_vintages" / "asset_class=MAC" / "region=UNKNOWN" / f"year={year}"
        out.mkdir(parents=True, exist_ok=True)
        pq.write_table(part, out / f"{year}.parquet")


def write_prices(root: Path) -> None:
    """Five daily bars (2024-01-02..06), close 100..104; 2:1 split ex 2024-01-04 and a
    1.0 dividend ex 2024-01-05. Bars become knowable at the next midnight."""
    days = [date(2024, 1, d) for d in range(2, 7)]
    ts = [day_ns(d) + 21 * 3_600 * 1_000_000_000 for d in days]
    close = [100.0, 101.0, 51.0, 52.0, 53.0]
    table = pa.table(
        {
            "timestamp_ns": pa.array(ts, pa.int64()),
            "open": pa.array(close, pa.float64()),
            "high": pa.array([c + 1 for c in close], pa.float64()),
            "low": pa.array([c - 1 for c in close], pa.float64()),
            "close": pa.array(close, pa.float64()),
            "volume": pa.array([1_000.0] * 5, pa.float64()),
            "figi": pa.array([FIGI] * 5, pa.string()),
            "known_at_ns": pa.array([day_ns(d) + NS_PER_DAY for d in days], pa.int64()),
        }
    )
    out = root / "raw_ohlcv" / "asset_class=EQ" / "region=US" / "year=2024"
    out.mkdir(parents=True, exist_ok=True)
    pq.write_table(table, out / f"{FIGI}-fixture.parquet")
    actions = pa.table(
        {
            "figi": pa.array([FIGI, FIGI], pa.string()),
            "kind": pa.array(["split", "dividend"], pa.string()),
            "ex_date": pa.array([date(2024, 1, 4), date(2024, 1, 5)], pa.date32()),
            "record_date": pa.array([None, None], pa.date32()),
            "pay_date": pa.array([None, None], pa.date32()),
            "known_at": pa.array([ns(utc(2023, 12, 20)), ns(utc(2024, 1, 3))], pa.int64()),
            "ratio_numerator": pa.array([2.0, 1.0], pa.float64()),
            "ratio_denominator": pa.array([1.0, 1.0], pa.float64()),
            "cash_amount": pa.array([None, 1.0], pa.float64()),
            "currency": pa.array(["USD", "USD"], pa.string()),
            "source_provider": pa.array(["fixture", "fixture"], pa.string()),
        }
    )
    out = root / "corporate_actions" / "asset_class=EQ" / "region=UNKNOWN" / "year=2024"
    out.mkdir(parents=True, exist_ok=True)
    pq.write_table(actions, out / "actions.parquet")


@pytest.fixture
def parquet_root(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    root = tmp_path / "parquet"
    write_macro(root)
    write_prices(root)
    monkeypatch.setenv("SENTINEL_PARQUET_ROOT", str(root))
    return root


@pytest.fixture
def shm_dir(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    root = tmp_path / "shm"
    scope = "w0123456789abcdef"
    path = root / scope
    path.mkdir(parents=True)
    (root / "host").mkdir()
    monkeypatch.setenv("SQUANT_SHM_ROOT", str(root))
    monkeypatch.setenv("SQUANT_SHM_DIR", str(path))
    monkeypatch.setenv("SQUANT_SHM_SCOPE", scope)
    return path


@pytest.fixture
def job_ceiling() -> Iterator[callable]:
    """Installs a fake running job with a given ``as_of_ceiling``."""

    def install(ceiling: datetime) -> _job.JobContext:
        ctx = _job.JobContext(
            job_id=1,
            as_of_ceiling=ceiling,
            as_of_ceiling_ns=ns(ceiling),
            project_root=None,
            project_id=None,
            args=None,
            seed=None,
            host_services=frozenset(),
            _nonce="0" * 64,
        )
        _job._set(ctx)
        return ctx

    yield install
    _job._set(None)


@pytest.fixture(autouse=True)
def _fresh_sdk_connection():
    """The SDK query connection is cached per process (a worker's environment is fixed); tests
    change SENTINEL_* between cases, so each starts with a fresh one."""
    from squant import data

    data._reset_query_connection()
    yield
    data._reset_query_connection()
