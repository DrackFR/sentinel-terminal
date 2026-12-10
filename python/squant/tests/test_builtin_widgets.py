"""The built-in sample widgets run end to end against a fake host."""

import datetime as dt
import os

import numpy as np
import pyarrow as pa

from squant._runtime import channel as chan_mod
from squant._runtime import worker
from squant._runtime.channel import FakeChannel
from conftest import WIDGETS_DIR

AS_OF = "2026-12-10T12:00:00Z"


def run_widget(name, params, handlers, tmp_path):
    ch = FakeChannel(handlers)
    chan_mod.set_channel(ch)
    try:
        worker.run_job(ch, {"t": "job", "job_id": 2, "kind": {"type": "widget", "path": os.path.join(WIDGETS_DIR, name), "params": params}, "args": {}, "as_of": AS_OF, "scratch_dir": str(tmp_path)})
    finally:
        chan_mod.set_channel(None)
    done = [h for h, _ in ch.sent if h["t"] == "done"][0]
    assert done["status"] == "ok", done
    return {h["id"]: (h, b) for h, b in ch.outputs()}, ch


def test_rvol(tmp_path):
    n = 120
    rng = np.random.default_rng(1)
    close = 100 * np.exp(np.cumsum(rng.normal(0, 0.01, n)))
    day = 86_400 * 10**9
    bars = pa.table({"timestamp_ns": [1_700_000_000 * 10**9 + i * day for i in range(n)], "open": close, "high": close, "low": close, "close": close, "volume": np.ones(n)})
    handlers = {"data.resolve": lambda p: ({"identity": {"figi": "BBG000B9XRY4"}}, None), "data.ohlcv": lambda p: ({}, bars)}
    outs, ch = run_widget("rvol.py", {"security": "AAPL US", "window": 21, "start": "2023-01-01", "as_of": None}, handlers, tmp_path)
    head, _ = outs["chart"]
    assert head["kind"] == "chart" and head["rows"] == n - 21
    assert outs["summary"][0]["kind"] == "table"


def test_rvol_without_history_says_so(tmp_path):
    handlers = {"data.ohlcv": lambda p: ({}, pa.table({"timestamp_ns": pa.array([], pa.int64()), "close": pa.array([], pa.float64())}))}
    outs, _ = run_widget("rvol.py", {"security": "BBG000B9XRY4", "window": 21, "start": "2023-01-01", "as_of": None}, handlers, tmp_path)
    assert "sync history" in outs["summary"][0]["meta"]["text"]


def test_movers(tmp_path):
    t = pa.table({"instrument": ["a", "b"], "symbol": ["A", "B"], "name": ["A Co", "B Co"], "asset_class": ["equity"] * 2, "last": [1.0, 2.0], "chg_pct": [-3.0, 4.0], "rank": pa.array([1, 1], pa.int32())})
    outs, ch = run_widget("movers.py", {"market": "US", "window": "1D", "n": 10}, {"data.dataset": lambda p: ({}, t)}, tmp_path)
    assert outs["chart"][0]["meta"]["chart"]["type"] == "bar"
    assert outs["table"][0]["rows"] == 2


def test_macroz(tmp_path):
    n = 60
    dates = [dt.date(2020, 1, 1) + dt.timedelta(days=31 * i) for i in range(n)]
    t = pa.table(
        {
            "series_id": ["fred.UNRATE"] * n,
            "observation_date": dates,
            "known_at": pa.array([dt.datetime(2020, 1, 1, tzinfo=dt.timezone.utc) + dt.timedelta(days=31 * i + 5) for i in range(n)], pa.timestamp("ns", "UTC")),
            "vintage_id": ["v"] * n,
            "value": [4.0 + (i % 7) * 0.1 for i in range(n)],
        }
    )
    outs, ch = run_widget("macroz.py", {"series": "fred.UNRATE", "window": 12, "start": "2000-01-01", "as_of": None}, {"data.macro": lambda p: ({}, t)}, tmp_path)
    assert outs["chart"][0]["rows"] == n - 11
    assert outs["table"][0]["rows"] == 12
