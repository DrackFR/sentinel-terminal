"""Job context exposed to user code running inside a SQuant worker (``context()``)."""

from __future__ import annotations

import re
import threading
from dataclasses import dataclass, field
from datetime import datetime, timezone
from pathlib import Path
from typing import Any

import pyarrow as pa

from squant._runtime import ipc

_OUTPUT_ID = re.compile(r"^[A-Za-z0-9_.\-]{1,64}$")
_current: JobContext | None = None
_lock = threading.Lock()


@dataclass
class JobContext:
    """The running job: identity, knowledge ceiling, project, inputs and output channel."""

    job_id: int
    as_of_ceiling: datetime
    as_of_ceiling_ns: int
    project_root: Path | None
    project_id: str | None
    args: Any
    seed: int | None
    host_services: frozenset[str]
    _nonce: str = field(repr=False)
    _input_descriptors: list[dict[str, Any]] = field(default_factory=list, repr=False)
    _inputs: list[pa.Table] | None = field(default=None, repr=False)

    @property
    def inputs(self) -> list[pa.Table]:
        """Shared-memory Arrow inputs, mapped zero-copy on first access."""
        if self._inputs is None:
            self._inputs = [ipc.read_table(d) for d in self._input_descriptors]
        return self._inputs

    def progress(self, pct: float, message: str = "") -> None:
        """Reports progress (0..100) to the host."""
        from squant._runtime import protocol

        pct_int = max(0, min(100, int(pct)))
        protocol.channel().send(
            {"t": "progress", "job_id": self.job_id, "pct": pct_int, "message": str(message)[:4096]}
        )

    def emit(self, output_id: str, table: pa.Table | pa.RecordBatch) -> None:
        """Publishes an Arrow output through shared memory (never JSON, Rules S3/D4)."""
        from squant._runtime import protocol

        if not isinstance(output_id, str) or not _OUTPUT_ID.match(output_id):
            raise ValueError(f"invalid output id {output_id!r}")
        desc = ipc.write_table(table)
        try:
            protocol.channel().send({"t": "output", "job_id": self.job_id, "id": output_id, "batch": desc})
        except BaseException:
            ipc.delete_region(desc)
            raise

    def rng(self) -> Any:
        """A ``numpy.random.Generator`` seeded with the job seed (fresh entropy if unseeded)."""
        import numpy as np

        return np.random.default_rng(self.seed)


def ns_to_datetime(ns: int) -> datetime:
    seconds, rem = divmod(ns, 1_000_000_000)
    return datetime.fromtimestamp(seconds, tz=timezone.utc).replace(microsecond=rem // 1000)


def _set(ctx: JobContext | None) -> None:
    global _current
    with _lock:
        _current = ctx


def current() -> JobContext | None:
    """The running job, or ``None`` outside a job."""
    return _current


def context() -> JobContext:
    """The running job; raises :class:`RuntimeError` outside a SQuant job."""
    ctx = _current
    if ctx is None:
        raise RuntimeError("no SQuant job is running in this process")
    return ctx
