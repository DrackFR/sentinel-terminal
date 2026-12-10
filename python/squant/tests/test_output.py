import pandas as pd
import pytest

import squant as sq
from squant import _arrow


def test_table_chart_text_frames(fake):
    df = pd.DataFrame({"time": pd.date_range("2024-01-01", periods=3, tz="UTC"), "v": [1.0, 2.0, 3.0], "s": ["a", "b", "c"]})
    sq.output.table(df, id="t", title="T")
    sq.output.chart(df, x="time", id="c")
    sq.output.text("hello", id="x")
    outs = fake.outputs()
    assert [h["id"] for h, _ in outs] == ["t", "c", "x"]
    head, blob = outs[0]
    assert head["kind"] == "table" and head["rows"] == 3 and head["job_id"] == 7
    assert _arrow.from_ipc(blob).num_rows == 3
    head, blob = outs[1]
    assert head["meta"]["chart"] == {"type": "line", "x": "time", "y": ["v"]}
    assert _arrow.from_ipc(blob).column_names == ["time", "v"]
    head, blob = outs[2]
    assert head["meta"]["text"] == "hello" and blob == b""


def test_chart_validation(fake):
    with pytest.raises(ValueError):
        sq.output.chart({"a": ["x"]}, x="a")
    with pytest.raises(ValueError):
        sq.output.chart({"a": [1]}, kind="pie")


def test_progress_and_scratch(fake):
    sq.progress(50, "half")
    assert fake.sent[-1][0] == {"t": "progress", "pct": 50.0, "message": "half", "job_id": 7}
    con = sq.scratch()
    con.execute("create table t as select 42 as x")
    assert con.execute("select x from t").fetchone() == (42,)
    con.close()


def test_outputs_need_a_job():
    with pytest.raises(RuntimeError):
        sq.output.text("x")
