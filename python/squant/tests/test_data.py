import datetime as dt

import pyarrow as pa
import pytest

import squant as sq

FIGI = "BBG000B9XRY4"


def bars(n=5):
    day = 86_400 * 10**9
    base = 1_700_000_000 * 10**9
    return pa.table(
        {
            "timestamp_ns": [base + i * day for i in range(n)],
            "open": [1.0] * n,
            "high": [1.0] * n,
            "low": [1.0] * n,
            "close": [float(i + 1) for i in range(n)],
            "volume": [10.0] * n,
        }
    )


def test_ohlcv_defaults_to_the_job_ceiling_and_resolves_symbols(fake):
    fake.handlers["data.resolve"] = lambda p: ({"identity": {"figi": FIGI}}, None)
    fake.handlers["data.ohlcv"] = lambda p: ({}, bars())
    df = sq.data.ohlcv("AAPL US", start="2023-01-01")
    assert list(df.columns)[:2] == ["time", "timestamp_ns"]
    assert len(df) == 5
    method, params = fake.calls[-1]
    assert method == "data.ohlcv"
    assert params["figi"] == FIGI and params["start"] == "2023-01-01"
    assert params["as_of"] == "2026-12-10T12:00:00.000000Z"
    assert fake.calls[0] == ("data.resolve", {"symbol": "AAPL", "exchange": "US"})


def test_as_of_after_the_ceiling_is_refused(fake):
    fake.handlers["data.ohlcv"] = lambda p: ({}, bars())
    with pytest.raises(ValueError, match="look-ahead"):
        sq.data.ohlcv(FIGI, as_of="2030-01-01")
    with pytest.raises(ValueError):
        with sq.as_of("2031-01-01"):
            pass


def test_as_of_block_sets_the_default(fake):
    fake.handlers["data.ohlcv"] = lambda p: ({}, bars())
    with sq.as_of(dt.date(2024, 6, 30)):
        sq.data.ohlcv(FIGI)
    assert fake.calls[-1][1]["as_of"] == "2024-06-30T23:59:59.999999Z"
    sq.data.ohlcv(FIGI, as_of="2024-01-02T00:00:00Z")
    assert fake.calls[-1][1]["as_of"] == "2024-01-02T00:00:00.000000Z"


def test_frames(fake):
    fake.handlers["data.ohlcv"] = lambda p: ({}, bars())
    assert sq.data.ohlcv(FIGI, frame="arrow").num_rows == 5
    pl_df = sq.data.ohlcv(FIGI, frame="polars")
    assert "time" in pl_df.columns
    with pytest.raises(ValueError):
        sq.data.ohlcv(FIGI, frame="excel")


def test_dataset_params_are_strings_and_unresolvable_symbols_fail(fake):
    fake.handlers["data.dataset"] = lambda p: ({}, {"symbol": ["A"], "chg_pct": [1.5]})
    df = sq.data.movers(market="BR", n=3)
    assert df["chg_pct"].iloc[0] == 1.5
    method, params = fake.calls[-1]
    assert params == {
        "dataset": "mkt.movers",
        "key": "MOST.BR",
        "params": {"market": "BR", "window": "1D", "n": "3"},
        "as_of": "2026-12-10T12:00:00.000000Z",
    }
    fake.handlers["data.resolve"] = lambda p: ({"identity": None}, None)
    with pytest.raises(LookupError):
        sq.data.ohlcv("NOPE XX")


def test_macro_latest_keeps_the_point_in_time_vintage(fake):
    t = pa.table(
        {
            "series_id": ["fred.UNRATE"] * 3,
            "observation_date": [dt.date(2024, 1, 1), dt.date(2024, 1, 1), dt.date(2024, 2, 1)],
            "known_at": pa.array(
                [dt.datetime(2024, 2, 2, tzinfo=dt.timezone.utc), dt.datetime(2024, 3, 8, tzinfo=dt.timezone.utc), dt.datetime(2024, 3, 8, tzinfo=dt.timezone.utc)],
                pa.timestamp("ns", "UTC"),
            ),
            "vintage_id": ["v1", "v2", "v2"],
            "value": [3.7, 3.8, 3.9],
        }
    )
    fake.handlers["data.macro"] = lambda p: ({}, t)
    s = sq.data.macro_latest("fred.UNRATE")
    assert list(s["value"]) == [3.8, 3.9]
    assert fake.calls[-1][1]["series_id"] == "fred.UNRATE"


def test_host_errors_surface(fake):
    with pytest.raises(sq.HostError):
        sq.data.dataset("nope", "x")


def test_query_is_a_clear_stub():
    with pytest.raises(NotImplementedError, match="SQ-2"):
        sq.query("get(px_last) for(['AAPL US'])")
