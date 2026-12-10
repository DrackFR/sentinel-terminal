import io

import pyarrow as pa
import pytest

from squant import _arrow
from squant._runtime.channel import Channel, HostError, encode, read_frame


def test_frames_round_trip():
    data = encode({"t": "log", "line": "x"}, b"blob") + encode({"t": "done"})
    stream = io.BytesIO(data)
    assert read_frame(stream) == ({"t": "log", "line": "x"}, b"blob")
    assert read_frame(stream) == ({"t": "done"}, b"")
    assert read_frame(stream) is None


def test_channel_call_matches_its_reply_and_reads_arrow():
    table = pa.table({"a": [1, 2, 3]})
    replies = encode({"t": "reply", "call_id": 1, "ok": True, "meta": {"arrow": True}}, _arrow.to_ipc(table))
    out = io.BytesIO()
    ch = Channel(io.BytesIO(replies), out)
    ch.job_id = 3
    meta, blob = ch.call("data.ohlcv", {"figi": "X"})
    assert meta["arrow"] is True
    assert _arrow.from_ipc(blob).equals(table)
    sent = read_frame(io.BytesIO(out.getvalue()))
    assert sent[0] == {"t": "call", "job_id": 3, "call_id": 1, "method": "data.ohlcv", "params": {"figi": "X"}}


def test_channel_call_raises_host_errors():
    replies = encode({"t": "reply", "call_id": 1, "ok": False, "error": "no such dataset"})
    ch = Channel(io.BytesIO(replies), io.BytesIO())
    with pytest.raises(HostError, match="no such dataset"):
        ch.call("data.dataset", {})


def test_arrow_conversions():
    import pandas as pd
    import polars as pl

    for obj in (pd.DataFrame({"x": [1.0]}), pl.DataFrame({"x": [1.0]}), {"x": [1.0]}, [{"x": 1.0}]):
        t = _arrow.to_arrow(obj)
        assert t.column_names[-1] == "x"
        assert _arrow.from_ipc(_arrow.to_ipc(t)).num_rows == 1
