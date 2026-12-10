"""Per-job context: ``squant._runtime.job.context()``."""

from __future__ import annotations

import contextvars
import datetime as dt
from dataclasses import dataclass, field
from typing import Any, Optional

from .channel import get_channel


def parse_instant(text: str) -> dt.datetime:
    """RFC 3339 (or ``YYYY-MM-DD`` = end of that day UTC) → aware UTC datetime."""
    text = text.strip()
    if len(text) == 10:
        day = dt.date.fromisoformat(text)
        return dt.datetime.combine(day, dt.time(23, 59, 59, 999999), dt.timezone.utc)
    if text.endswith("Z"):
        text = text[:-1] + "+00:00"
    value = dt.datetime.fromisoformat(text)
    if value.tzinfo is None:
        raise ValueError("an instant needs a UTC offset (e.g. 2024-06-30T00:00:00Z)")
    return value.astimezone(dt.timezone.utc)


def format_instant(value: dt.datetime) -> str:
    return value.astimezone(dt.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")


@dataclass
class JobContext:
    """What a running job knows about itself."""

    job_id: int
    as_of_ceiling: dt.datetime
    project_root: Optional[str] = None
    scratch_dir: Optional[str] = None
    network: bool = False
    args: dict = field(default_factory=dict)
    channel: Any = None

    def _chan(self) -> Any:
        return self.channel if self.channel is not None else get_channel()

    def progress(self, pct: float, message: str = "") -> None:
        self._chan().emit({"t": "progress", "pct": float(pct), "message": str(message)[:256]})

    def emit(self, output_id: str, table: Any, kind: str = "table", title: Optional[str] = None, meta: Optional[dict] = None) -> None:
        """Emits a table (anything Arrow-convertible) as output ``output_id``."""
        from .. import _arrow

        arrow = _arrow.to_arrow(table)
        header = {
            "t": "output",
            "id": output_id,
            "kind": kind,
            "title": title,
            "meta": meta or {},
            "rows": arrow.num_rows,
        }
        self._chan().emit(header, _arrow.to_ipc(arrow))


_current: contextvars.ContextVar[Optional[JobContext]] = contextvars.ContextVar("squant_job", default=None)


def context() -> JobContext:
    ctx = _current.get()
    if ctx is None:
        raise RuntimeError("no SQuant job is running")
    return ctx


def current() -> Optional[JobContext]:
    return _current.get()


def set_current(ctx: Optional[JobContext]) -> contextvars.Token:
    return _current.set(ctx)


def reset_current(token: contextvars.Token) -> None:
    _current.reset(token)
