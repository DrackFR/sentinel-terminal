"""Persistent SQuant worker daemon: ``python -I -B -u -X utf8 -m squant._runtime.worker``.

Bootstrap order (all before any user code):
0. ``site`` imports the environment's top-level ``sitecustomize``: non-dumpable (Linux) and the
   audit hook from the frozen ``SQUANT_*`` policy.
1. Fail closed if the guard is not active.
2. Linux + ``Denied`` policy: fresh user/network namespaces (still single-threaded).
3. Control channel moved off stdio; user stdout/stderr become log frames.
4. Parent-death watchdog, POSIX ceilings (Windows ceilings are the host's Job Object).
5. ``ready`` frame (the host kills a worker that has not sent it within 5 s).
6. Warm imports (``numpy``, ``pyarrow``, ``duckdb``, ``squant``), then the job loop.
"""

from __future__ import annotations

import os
import sys


def main() -> int:
    from squant._runtime import limits, sitecustomize

    if not sitecustomize.installed():
        # Started outside a host-provisioned environment or with -S: never run jobs unguarded.
        os.write(2, b"squant worker: sandbox guard is not active; refusing to start\n")
        return 3
    policy = os.environ.get("SQUANT_EGRESS_POLICY") or '{"mode":"denied"}'
    netns = limits.isolate_network(policy)

    from squant._runtime import protocol

    channel = protocol.install_stdio()
    # The watchdog thread starts before any memory limit applies (thread stacks are reserved
    # memory).
    limits.start_parent_watchdog()
    info = limits.apply_from_env()
    info["netns"] = netns
    import platform

    # `ready` right after the hook is armed and the channel is up (§4.8 A2.1: the host kills a
    # child that has not sent it within 5 s); the warm imports follow while the worker idles.
    channel.send({"t": "ready", "pid": os.getpid(), "python": platform.python_version(), "limits": info})
    import duckdb  # noqa: F401 - warm import
    import numpy  # noqa: F401 - warm import
    import pyarrow  # noqa: F401 - warm import

    import squant  # noqa: F401 - warm import
    from squant._runtime import runner

    while True:
        frame = channel.recv()
        if frame is None:
            return 0
        header, blob = frame
        kind = header.get("t")
        if kind == "ping":
            channel.send({"t": "pong", "seq": header.get("seq", 0)})
        elif kind == "job":
            runner.run_job(channel, header, blob)


if __name__ == "__main__":
    sys.exit(main())
