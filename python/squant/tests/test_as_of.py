"""Mandatory point-in-time contract of ``sq.macro`` / ``sq.prices`` (Rule D3)."""

from __future__ import annotations

from datetime import date, datetime, timedelta

import pyarrow as pa
import pytest

import squant as sq
from conftest import FIGI, ns, utc


def test_macro_requires_as_of_date(parquet_root) -> None:
    with pytest.raises(TypeError):
        sq.macro("FRED:CPIAUCSL")  # type: ignore[call-arg]
    with pytest.raises(ValueError):
        sq.macro("FRED:CPIAUCSL", as_of_date=None)  # type: ignore[arg-type]
    with pytest.raises(TypeError):
        sq.macro("FRED:CPIAUCSL", as_of_date=datetime(2024, 3, 1))  # naive
    with pytest.raises(TypeError):
        sq.macro("FRED:CPIAUCSL", as_of_date="2024-03-01")  # type: ignore[arg-type]


def test_prices_requires_as_of_and_adjustment(parquet_root) -> None:
    with pytest.raises(TypeError):
        sq.prices(FIGI, adjustment="raw")  # type: ignore[call-arg]
    with pytest.raises(TypeError):
        sq.prices(FIGI, as_of_date=date(2024, 1, 10))  # type: ignore[call-arg]
    with pytest.raises(ValueError):
        sq.prices(FIGI, as_of_date=None, adjustment="raw")  # type: ignore[arg-type]
    for bad in (None, "adjusted", "RAW"):
        with pytest.raises(ValueError):
            sq.prices(FIGI, as_of_date=date(2024, 1, 10), adjustment=bad)  # type: ignore[arg-type]
    with pytest.raises(ValueError):
        sq.prices("NOTAFIGI0000", as_of_date=date(2024, 1, 10), adjustment="raw")


def test_macro_never_leaks_future_vintages(parquet_root) -> None:
    before_release = sq.macro("FRED:CPIAUCSL", as_of_date=utc(2024, 2, 13, 13, 29))
    assert before_release.column("observation_date").to_pylist() == [date(2023, 12, 1)]

    first_print = sq.macro("FRED:CPIAUCSL", as_of_date=date(2024, 3, 1))
    values = dict(zip(first_print["observation_date"].to_pylist(), first_print["value"].to_pylist()))
    assert values == {date(2023, 12, 1): 306.746, date(2024, 1, 1): 308.417}

    revised = sq.macro("FRED:CPIAUCSL", as_of_date=utc(2024, 3, 12, 12, 30))
    values = dict(zip(revised["observation_date"].to_pylist(), revised["value"].to_pylist()))
    assert values[date(2024, 1, 1)] == 308.900
    assert date(2024, 2, 1) not in values  # preliminary excluded by default
    with_prelim = sq.macro("FRED:CPIAUCSL", as_of_date=utc(2024, 3, 12, 12, 30), include_preliminary=True)
    assert date(2024, 2, 1) in with_prelim["observation_date"].to_pylist()
    known = revised["known_at"].cast(pa.int64()).to_pylist()
    assert known and max(known) <= ns(utc(2024, 3, 12, 12, 30))
    assert str(revised.schema.field("known_at").type) == "timestamp[ns, tz=UTC]"


def test_job_ceiling_is_enforced(parquet_root, job_ceiling) -> None:
    ceiling = utc(2024, 1, 10)
    job_ceiling(ceiling)
    sq.prices(FIGI, as_of_date=ceiling, adjustment="raw")
    with pytest.raises(ValueError, match="as_of_date beyond job ceiling"):
        sq.prices(FIGI, as_of_date=ceiling + timedelta(days=1), adjustment="raw")
    with pytest.raises(ValueError, match="as_of_date beyond job ceiling"):
        sq.macro("FRED:CPIAUCSL", as_of_date=ceiling + timedelta(days=1))


def test_prices_point_in_time_and_adjustments(parquet_root) -> None:
    # At 2024-01-05T00:00Z the 01-04 bar (21:00) has just become knowable; the split (ex 01-04)
    # applies to the two earlier bars only.
    at = utc(2024, 1, 5)
    raw = sq.prices(FIGI, as_of_date=at, adjustment="raw")
    assert raw["close"].to_pylist() == [100.0, 101.0, 51.0]
    split = sq.prices(FIGI, as_of_date=at, adjustment="split_adjusted")
    assert split["close"].to_pylist() == [50.0, 50.5, 51.0]
    assert split["volume"].to_pylist() == [2_000.0, 2_000.0, 1_000.0]
    # End of 01-04: the 01-04 bar is not yet knowable and the dividend (ex 01-05) has not gone
    # ex, so total return equals split-adjusted (announced-but-not-ex never adjusts).
    early_split = sq.prices(FIGI, as_of_date=date(2024, 1, 4), adjustment="split_adjusted")
    tr_early = sq.prices(FIGI, as_of_date=date(2024, 1, 4), adjustment="total_return")
    assert early_split["close"].to_pylist() == [50.0, 50.5]
    assert tr_early["close"].to_pylist() == early_split["close"].to_pylist()
    tr = sq.prices(FIGI, as_of_date=date(2024, 1, 10), adjustment="total_return")
    factor = 1.0 - 1.0 / 51.0
    expected = [100.0 * 0.5 * factor, 101.0 * 0.5 * factor, 51.0 * factor, 52.0, 53.0]
    assert tr["close"].to_pylist() == pytest.approx(expected, rel=0, abs=1e-12)
    window = sq.prices(
        FIGI, as_of_date=date(2024, 1, 10), adjustment="raw", start_date=date(2024, 1, 3), end_date=date(2024, 1, 4)
    )
    assert window["close"].to_pylist() == [101.0, 51.0]
    assert window.schema.names == ["timestamp_ns", "open", "high", "low", "close", "volume"]


def test_unknown_series_and_missing_root(monkeypatch) -> None:
    monkeypatch.delenv("SENTINEL_PARQUET_ROOT", raising=False)
    assert sq.macro("FRED:NOPE", as_of_date=date(2024, 1, 1)).num_rows == 0
    assert sq.prices(FIGI, as_of_date=date(2024, 1, 1), adjustment="raw").num_rows == 0


def ns_scalar(value: int) -> pa.TimestampScalar:
    return pa.scalar(value, pa.timestamp("ns", tz="UTC"))


def test_instant_mapping_prices(parquet_root) -> None:
    """A2-r1 (D3): filtering is on known_at_ns; 1 ns before excludes, the instant includes."""
    from conftest import NS_PER_DAY, day_ns

    known_at = day_ns(date(2024, 1, 3)) + NS_PER_DAY  # the 01-03 bar is knowable at 01-04 00:00Z
    before = sq.prices(FIGI, as_of_date=ns_scalar(known_at - 1), adjustment="raw")
    at = sq.prices(FIGI, as_of_date=ns_scalar(known_at), adjustment="raw")
    assert before.num_rows == 1 and at.num_rows == 2
    # date(d) is exactly d 23:59:59.999999999Z.
    d = date(2024, 1, 4)
    end_of_day = ns_scalar(day_ns(d) + NS_PER_DAY - 1)
    assert sq.prices(FIGI, as_of_date=d, adjustment="raw").equals(
        sq.prices(FIGI, as_of_date=end_of_day, adjustment="raw")
    )
    with pytest.raises(TypeError):
        sq.prices(FIGI, as_of_date=datetime(2024, 1, 4), adjustment="raw")
    with pytest.raises(TypeError):
        sq.prices(FIGI, as_of_date=pa.scalar(known_at, pa.timestamp("ns")), adjustment="raw")


def test_instant_mapping_macro(parquet_root) -> None:
    known_at = ns(utc(2024, 2, 13, 13, 30))
    before = sq.macro("FRED:CPIAUCSL", as_of_date=ns_scalar(known_at - 1))
    at = sq.macro("FRED:CPIAUCSL", as_of_date=ns_scalar(known_at))
    assert date(2024, 1, 1) not in before["observation_date"].to_pylist()
    assert date(2024, 1, 1) in at["observation_date"].to_pylist()
    d = date(2024, 3, 12)
    from conftest import NS_PER_DAY, day_ns

    assert sq.macro("FRED:CPIAUCSL", as_of_date=d).equals(
        sq.macro("FRED:CPIAUCSL", as_of_date=ns_scalar(day_ns(d) + NS_PER_DAY - 1))
    )
    with pytest.raises(TypeError):
        sq.macro("FRED:CPIAUCSL", as_of_date=datetime(2024, 3, 12, 23, 59))
