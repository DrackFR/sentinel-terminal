"""Outputs the desktop renders (``sq.output.*``): Arrow tables (grid), chart specs over an
Arrow table (line/bar/area charts) and text."""

from __future__ import annotations

from typing import Any, Optional, Sequence

from . import _arrow
from ._runtime.job import context

CHART_TYPES = ("line", "area", "bar", "histogram")


def table(data: Any, id: str = "table", title: Optional[str] = None) -> None:
    """A grid (any pandas / polars / Arrow table)."""
    context().emit(id, data, kind="table", title=title)


def chart(
    data: Any,
    x: Optional[str] = None,
    y: Optional[Sequence[str]] = None,
    kind: str = "line",
    id: str = "chart",
    title: Optional[str] = None,
) -> None:
    """A chart over a table: ``x`` (time or category column, default the first column) against
    the ``y`` columns (default every other numeric column)."""
    if kind not in CHART_TYPES:
        raise ValueError(f"kind must be one of {', '.join(CHART_TYPES)}")
    import pyarrow as pa

    tbl = _arrow.to_arrow(data)
    names = tbl.column_names
    if not names:
        raise ValueError("chart data has no columns")
    x = x or names[0]
    if x not in names:
        raise ValueError(f"x column `{x}` not found")
    if y is None:
        y = [n for n in names if n != x and (pa.types.is_integer(tbl.schema.field(n).type) or pa.types.is_floating(tbl.schema.field(n).type))]
    y = list(y)
    missing = [c for c in y if c not in names]
    if missing or not y:
        raise ValueError(f"y columns not found: {missing or 'none numeric'}")
    tbl = tbl.select([x, *y])
    context().emit(id, tbl, kind="chart", title=title, meta={"chart": {"type": kind, "x": x, "y": y}})


def text(body: str, id: str = "text", title: Optional[str] = None) -> None:
    """A text block (plain text, ≤ 64 KiB)."""
    ctx = context()
    ctx._chan().emit({"t": "output", "id": id, "kind": "text", "title": title, "meta": {"text": str(body)[:65536]}})
