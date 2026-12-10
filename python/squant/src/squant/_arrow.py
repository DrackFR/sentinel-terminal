"""Arrow conversions: frames in and out of Arrow IPC stream bytes."""

from __future__ import annotations

from typing import Any

import pyarrow as pa


def to_arrow(obj: Any) -> pa.Table:
    """pandas / polars / pyarrow / dict-of-columns / list-of-dicts → ``pa.Table``."""
    if isinstance(obj, pa.Table):
        return obj
    if isinstance(obj, pa.RecordBatch):
        return pa.Table.from_batches([obj])
    mod = type(obj).__module__
    if mod.startswith("pandas"):
        import pandas as pd

        if isinstance(obj, pd.Series):
            obj = obj.to_frame()
        has_named_index = obj.index.name is not None or isinstance(obj.index, pd.DatetimeIndex)
        return pa.Table.from_pandas(obj, preserve_index=bool(has_named_index))
    if mod.startswith("polars"):
        return obj.to_arrow()
    if isinstance(obj, dict):
        return pa.table(obj)
    if isinstance(obj, list):
        return pa.Table.from_pylist(obj)
    raise TypeError(f"cannot convert {type(obj).__name__} to an Arrow table")


def to_ipc(table: pa.Table) -> bytes:
    sink = pa.BufferOutputStream()
    with pa.ipc.new_stream(sink, table.schema) as writer:
        writer.write_table(table)
    return sink.getvalue().to_pybytes()


def from_ipc(data: bytes) -> pa.Table:
    return pa.ipc.open_stream(pa.py_buffer(data)).read_all()


FRAMES = ("pandas", "polars", "arrow")


def to_frame(table: pa.Table, frame: str = "pandas") -> Any:
    if frame == "arrow":
        return table
    if frame == "polars":
        import polars as pl

        return pl.from_arrow(table)
    if frame == "pandas":
        return table.to_pandas()
    raise ValueError(f"frame must be one of {', '.join(FRAMES)}")
