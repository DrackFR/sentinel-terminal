"""Executes one job message inside the worker and reports ``done``."""

from __future__ import annotations

import gc
import importlib
import json
import os
import random
import runpy
import sys
import threading
import traceback
from pathlib import Path
from typing import Any

import pyarrow as pa

from squant._runtime import job as _job
from squant._runtime import limits
from squant._runtime.protocol import Channel

_MAX_MESSAGE = 4096


def _parse_args(blob: bytes) -> Any:
    text = blob.decode("utf-8").strip() if blob else ""
    return json.loads(text) if text else None


def _call(fn: Any, args: Any) -> Any:
    if args is None:
        return fn()
    if isinstance(args, dict):
        return fn(**args)
    if isinstance(args, list):
        return fn(*args)
    return fn(args)


def _seed(seed: int | None) -> None:
    if seed is None:
        return
    random.seed(seed)
    import numpy as np

    np.random.seed(seed % (2**32))


def _purge_project_modules(root: str, before: set[str]) -> None:
    """Forgets modules first imported by this job from inside the project (fresh next run)."""
    prefix = os.path.normcase(os.path.abspath(root))
    for name in set(sys.modules) - before:
        path = getattr(sys.modules.get(name), "__file__", None)
        if path and os.path.normcase(os.path.abspath(path)).startswith(prefix):
            sys.modules.pop(name, None)


def _flush_stdio() -> None:
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.flush()
        except Exception:  # noqa: BLE001 - never fail the job on flush
            pass


def run_job(channel: Channel, header: dict[str, Any], blob: bytes) -> None:
    job_id = int(header["job_id"])
    project_root = header.get("project_root")
    status, error_kind, message = "ok", None, None
    saved_path = list(sys.path)
    modules_before = set(sys.modules)
    threads_before = {t.ident for t in threading.enumerate()}
    ctx: _job.JobContext | None = None
    try:
        ctx = _job.JobContext(
            job_id=job_id,
            as_of_ceiling=_job.ns_to_datetime(int(header["as_of_ceiling_ns"])),
            as_of_ceiling_ns=int(header["as_of_ceiling_ns"]),
            project_root=Path(project_root) if project_root else None,
            project_id=os.environ.get("SQUANT_PROJECT_ID"),
            args=_parse_args(blob),
            seed=header.get("seed"),
            host_services=frozenset(header.get("host_services") or ()),
            _nonce=str(header["nonce"]),
            _input_descriptors=list(header.get("inputs") or []),
        )
        _job._set(ctx)
        if project_root:
            # The host starts each worker in its project root (workers are keyed by project) and
            # the sandbox denies chdir (§4.8 A2-r3), so no job ever changes the directory.
            sys.path.insert(0, project_root)
        _seed(ctx.seed)
        kind = header["kind"]
        if kind["type"] == "script":
            runpy.run_path(kind["entry"], run_name="__main__")
        elif kind["type"] == "callable":
            module = importlib.import_module(kind["module"])
            result = _call(getattr(module, kind["function"]), ctx.args)
            if isinstance(result, (pa.Table, pa.RecordBatch)):
                ctx.emit("result", result)
        elif kind["type"] == "dot_widget":
            from squant import widgets

            widgets.run_widget(kind["name"], ctx)
        else:
            raise ValueError(f"unknown job kind {kind['type']!r}")
    except MemoryError:
        status, error_kind, message = "memory", "MemoryError", "memory ceiling reached"
    except SystemExit as exc:
        if exc.code not in (0, None):
            status, error_kind, message = "error", "SystemExit", str(exc.code)[:_MAX_MESSAGE]
    except BaseException as exc:  # noqa: BLE001 - every failure is reported to the host
        status, error_kind = "error", type(exc).__name__
        message = str(exc)[:_MAX_MESSAGE]
        try:
            for line in traceback.format_exception(exc):
                for part in line.rstrip("\n").split("\n"):
                    channel.send({"t": "log", "job_id": job_id, "level": "error", "line": part[:_MAX_MESSAGE]})
        except Exception:  # noqa: BLE001
            pass
    finally:
        _flush_stdio()
        _job._set(None)
        sys.path[:] = saved_path
        if project_root:
            _purge_project_modules(project_root, modules_before)
        if ctx is not None and ctx._inputs is not None:
            # Drop input mappings now (refcounting frees them); a young-generation pass catches
            # short-lived cycles. Mappings kept alive elsewhere are deleted later by the host.
            ctx._inputs = None
            gc.collect(0)
    # Threads the job started and left running make the worker unsafe to reuse.
    from squant._runtime import ipc

    # The shm prefault thread is started lazily by the first emit and lives as long as the
    # worker: it is the runtime's own, not a thread the job left running.
    runtime = ipc.runtime_threads()
    leaked = any(
        t.ident not in threads_before and t.ident not in runtime and t.is_alive() for t in threading.enumerate()
    )
    channel.send(
        {
            "t": "done",
            "job_id": job_id,
            "status": status,
            "error_kind": error_kind,
            "message": message,
            "peak_rss_mb": limits.peak_rss_mb(),
            "threads_leaked": leaked,
        }
    )
