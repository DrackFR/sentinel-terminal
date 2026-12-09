"""The process's knowledge ceiling outside a job (SPEC-0009 §4.3 A2.1 i4).

In a job the ceiling comes from the job's dispatch frame (``job.context().as_of_ceiling_ns``).
In a kernel it is ``SQUANT_AS_OF_CEILING``, read **once**, when ``squant`` is first imported —
before any user code — and kept as an immutable value: a later change to ``os.environ`` (or
``os.putenv``) has no effect. Code that patches ``squant`` itself in its own process is outside
this guarantee (§4.3).
"""

from __future__ import annotations

import os
from datetime import datetime, timezone

_EPOCH = datetime(1970, 1, 1, tzinfo=timezone.utc)


def _parse(value: str | None) -> int | None:
    if not value:
        return None
    try:
        if value.isdigit():
            return int(value)
        instant = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return None
    if instant.tzinfo is None:
        return None
    delta = instant.astimezone(timezone.utc) - _EPOCH
    return (delta.days * 86_400 + delta.seconds) * 1_000_000_000 + delta.microseconds * 1_000


_KERNEL_CEILING_NS: int | None = _parse(os.environ.get("SQUANT_AS_OF_CEILING"))


def kernel_ceiling_ns() -> int | None:
    """The cached ceiling of a kernel process (``None`` outside kernels)."""
    return _KERNEL_CEILING_NS


def _reread_for_tests() -> None:
    """Test hook standing in for a fresh kernel start (the read happens once per process)."""
    global _KERNEL_CEILING_NS
    _KERNEL_CEILING_NS = _parse(os.environ.get("SQUANT_AS_OF_CEILING"))
