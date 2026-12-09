"""Built-in callables used by the host for warm-up, health checks and benchmarks."""

from __future__ import annotations

from squant._runtime import job


def noop() -> None:
    """Does nothing (dispatch-latency probe)."""


def echo_inputs() -> None:
    """Re-emits every shared-memory input unchanged as outputs ``input_<i>``."""
    ctx = job.context()
    for index, table in enumerate(ctx.inputs):
        ctx.emit(f"input_{index}", table)
