"""Sentinel SQuant SDK: ``import squant as sq``."""

from __future__ import annotations

import os
from typing import Any

from . import data, output
from ._runtime.channel import HostError
from ._runtime.job import JobContext, context
from .data import as_of

__all__ = [
    "HostError",
    "JobContext",
    "as_of",
    "context",
    "data",
    "output",
    "progress",
    "query",
    "scratch",
]

__version__ = "0.1.0"


def progress(pct: float, message: str = "") -> None:
    """Reports job progress (0–100)."""
    context().progress(pct, message)


def scratch() -> Any:
    """A read-write DuckDB connection on this project's scratch database. Production data is
    never attached: read it with ``sq.data`` and write what you need here."""
    import duckdb

    ctx = context()
    if not ctx.scratch_dir:
        raise RuntimeError("this job has no scratch dir")
    os.makedirs(ctx.scratch_dir, exist_ok=True)
    return duckdb.connect(os.path.join(ctx.scratch_dir, "scratch.duckdb"))


def query(*_args: Any, **_kwargs: Any) -> Any:
    """SQQ queries — wired by SQuant SQ-2 (``squant.query.run`` on the host)."""
    raise NotImplementedError("sq.query (SQQ) arrives with SQuant SQ-2; use sq.data.* meanwhile")
