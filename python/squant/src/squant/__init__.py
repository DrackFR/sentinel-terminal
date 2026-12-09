"""Sentinel SQuant Python SDK (``import squant as sq``).

Point-in-time data (``sq.macro``, ``sq.prices``), read-only production storage
(``sq.readonly_connection``), the per-project scratch store (``sq.scratch``), the running job
(``sq.context``) and declarative ``.CMD`` widgets (``@sq.widget``).
"""

from __future__ import annotations

from squant._runtime.job import context
from squant.data import ADJUSTMENTS, macro, prices, readonly_connection
from squant.errors import ScratchQuotaExceeded
from squant.scratch import artifacts_dir, scratch, write_artifact
from squant.widgets import (
    Output,
    Param,
    as_of,
    boolean,
    date_param,
    enum,
    figi,
    integer,
    number,
    refresh_interval,
    refresh_manual,
    refresh_on_param_change,
    text,
    timestamp,
    universe,
    widget,
)

__version__ = "0.1.0"

__all__ = [
    "ADJUSTMENTS",
    "Output",
    "Param",
    "ScratchQuotaExceeded",
    "artifacts_dir",
    "as_of",
    "boolean",
    "context",
    "date_param",
    "enum",
    "figi",
    "integer",
    "macro",
    "number",
    "prices",
    "readonly_connection",
    "refresh_interval",
    "refresh_manual",
    "refresh_on_param_change",
    "scratch",
    "text",
    "timestamp",
    "universe",
    "widget",
    "write_artifact",
]
