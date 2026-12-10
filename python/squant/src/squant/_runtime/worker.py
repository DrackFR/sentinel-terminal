"""Pool worker: ``python -I -m squant._runtime.worker`` (started by the Rust host).

Frames come in on stdin and go out on a private duplicate of the original stdout; fd 1 is then
pointed at stderr and ``sys.stdout``/``sys.stderr`` become per-job log streams, so nothing user
code prints can corrupt the channel. One job at a time; the host kills and replaces the
worker on timeout, cancel or crash.
"""

from __future__ import annotations

import importlib
import io
import os
import platform
import random
import runpy
import sys
import traceback
from typing import Any, Optional

from . import guard
from .channel import Channel, set_channel
from .job import JobContext, parse_instant, reset_current, set_current


class LogStream(io.TextIOBase):
    """``print`` → log frames of the current job (line-buffered, ≤ 4 KiB per line)."""

    def __init__(self, channel: Channel, stream: str) -> None:
        self._channel = channel
        self._stream = stream
        self._buf = ""

    def writable(self) -> bool:
        return True

    def write(self, s: str) -> int:
        self._buf += s
        while "\n" in self._buf:
            line, self._buf = self._buf.split("\n", 1)
            self._send(line)
        if len(self._buf) > 4096:
            self._send(self._buf)
            self._buf = ""
        return len(s)

    def flush(self) -> None:
        if self._buf:
            self._send(self._buf)
            self._buf = ""

    def _send(self, line: str) -> None:
        if self._channel.job_id is None:
            return
        self._channel.emit({"t": "log", "stream": self._stream, "line": line[:4096]})


class Params(dict):
    """Widget parameters: a dict that also reads as attributes (``params.window``)."""

    def __getattr__(self, name: str) -> Any:
        try:
            return self[name]
        except KeyError as exc:
            raise AttributeError(name) from exc


def _jsonable(value: Any) -> Any:
    if value is None or isinstance(value, (bool, int, float, str)):
        return value
    if isinstance(value, (list, tuple)) and len(value) <= 1000:
        return [_jsonable(v) for v in value]
    if isinstance(value, dict) and len(value) <= 1000:
        return {str(k): _jsonable(v) for k, v in value.items()}
    return None


def _is_table(value: Any) -> bool:
    mod = type(value).__module__
    return mod.startswith(("pandas", "polars", "pyarrow"))


def _emit_value(ctx: JobContext, output_id: str, kind: str, value: Any) -> None:
    from .. import output

    if value is None:
        return
    if isinstance(value, str):
        output.text(value, id=output_id)
    elif _is_table(value):
        if kind in ("time_series", "line", "bar", "histogram"):
            chart_kind = {"time_series": "line"}.get(kind, kind)
            output.chart(value, kind=chart_kind, id=output_id)
        else:
            ctx.emit(output_id, value)
    else:
        output.text(repr(value), id=output_id)


def _emit_returned(ctx: JobContext, value: Any, outputs: list[dict]) -> Any:
    """Widget/callable return value → outputs. A dict maps output ids to values; anything else
    goes to the first declared output (or ``result``)."""
    kinds = {o.get("id"): o.get("kind", "table") for o in outputs}
    if isinstance(value, dict) and value and all(k in kinds for k in value):
        for key, item in value.items():
            _emit_value(ctx, key, kinds[key], item)
        return None
    if _is_table(value) or isinstance(value, str):
        first = outputs[0] if outputs else {"id": "result", "kind": "table"}
        _emit_value(ctx, first.get("id", "result"), first.get("kind", "table"), value)
        return None
    return _jsonable(value)


def run_job(channel: Channel, msg: dict) -> None:
    job_id = msg["job_id"]
    kind = msg.get("kind") or {}
    args = msg.get("args") or {}
    ctx = JobContext(
        job_id=job_id,
        as_of_ceiling=parse_instant(msg["as_of"]),
        project_root=msg.get("project_root"),
        scratch_dir=msg.get("scratch_dir"),
        network=bool(msg.get("network")),
        args=args,
        channel=channel,
    )
    channel.job_id = job_id
    token = set_current(ctx)
    guard.set_network(ctx.network)
    saved_path = list(sys.path)
    saved_cwd = os.getcwd()
    saved_out, saved_err = sys.stdout, sys.stderr
    sys.stdout = LogStream(channel, "stdout")
    sys.stderr = LogStream(channel, "stderr")
    done: dict = {"t": "done", "status": "ok", "result": None}
    try:
        if msg.get("seed") is not None:
            random.seed(msg["seed"])
            try:
                import numpy as np

                np.random.seed(int(msg["seed"]) % (2**32))
            except ImportError:
                pass
        root = ctx.project_root or ctx.scratch_dir
        if root:
            os.makedirs(root, exist_ok=True)
            os.chdir(root)
            if ctx.project_root:
                sys.path.insert(0, ctx.project_root)
        ktype = kind.get("type")
        outputs = args.get("outputs") or []
        if ktype == "script":
            code = compile(kind.get("code", ""), kind.get("filename") or "<script>", "exec")
            exec(code, {"__name__": "__main__", "__builtins__": __builtins__})  # noqa: S102 - user code by design
        elif ktype == "file":
            runpy.run_path(str(kind["path"]), run_name="__main__")
        elif ktype == "callable":
            module = importlib.import_module(kind["module"])
            fn = getattr(module, kind["function"])
            call_args = {k: v for k, v in args.items() if k != "outputs"}
            done["result"] = _emit_returned(ctx, fn(**call_args), outputs)
        elif ktype == "widget":
            namespace = runpy.run_path(str(kind["path"]), run_name="__squant_widget__")
            run = namespace.get("run")
            if not callable(run):
                raise TypeError("a widget must define run(params)")
            done["result"] = _emit_returned(ctx, run(Params(kind.get("params") or {})), outputs)
        else:
            raise ValueError(f"unknown job kind {ktype!r}")
    except SystemExit as exc:
        if exc.code not in (None, 0):
            done = {"t": "done", "status": "error", "error_kind": "SystemExit", "message": str(exc.code)}
    except BaseException as exc:  # noqa: BLE001 - every user error is reported, never raised
        # Drop the worker's own frames (and runpy's) so the traceback starts in user code.
        runtime_dir = os.path.dirname(os.path.abspath(__file__))
        frames = [
            f
            for f in traceback.extract_tb(exc.__traceback__)
            if not f.filename.startswith(runtime_dir) and "runpy" not in f.filename
        ]
        trimmed = ["Traceback (most recent call last):\n", *traceback.format_list(frames), *traceback.format_exception_only(type(exc), exc)]
        done = {
            "t": "done",
            "status": "error",
            "error_kind": type(exc).__name__,
            "message": str(exc)[:4000],
            "traceback": "".join(trimmed)[-16000:],
        }
    finally:
        try:
            sys.stdout.flush()
            sys.stderr.flush()
        except Exception:  # noqa: BLE001
            pass
        sys.stdout, sys.stderr = saved_out, saved_err
        sys.path[:] = saved_path
        try:
            os.chdir(saved_cwd)
        except OSError:
            pass
        reset_current(token)
        guard.set_network(False)
    channel.emit(done)
    channel.job_id = None


def main() -> None:
    out_fd = os.dup(1)
    os.dup2(2, 1)
    out = os.fdopen(out_fd, "wb", buffering=0)
    inp = sys.stdin.buffer
    sys.stdin = open(os.devnull, encoding="utf-8")  # noqa: SIM115 - user code gets no stdin
    sys.stdout = sys.stderr
    channel = Channel(inp, out)
    set_channel(channel)
    guard.install()
    # Warm the heavy imports before reporting ready, so the first job does not pay for them.
    for name in ("pyarrow", "pandas"):
        try:
            importlib.import_module(name)
        except ImportError:
            pass
    channel.send({"t": "ready", "pid": os.getpid(), "python": platform.python_version()})
    while True:
        frame: Optional[tuple[dict, bytes]] = channel.recv()
        if frame is None:
            return
        header, _blob = frame
        if header.get("t") == "job":
            run_job(channel, header)
        elif header.get("t") == "shutdown":
            return


if __name__ == "__main__":
    main()
