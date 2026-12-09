"""Persistent SQuant worker daemon: ``python -I -B -u -X utf8 -m squant._runtime.worker``.

Bootstrap order (all before any user code):
0. ``site`` imports the environment's top-level ``sitecustomize``: non-dumpable (Linux) and the
   audit hook from the frozen ``SQUANT_*`` policy.
1. Fail closed if the guard is not active.
2. Linux + ``Denied`` policy: fresh user/network namespaces (still single-threaded).
3. Control channel moved off stdio; user stdout/stderr become log frames.
4. Warm imports (``numpy``, ``pyarrow``, ``duckdb``, ``squant``).
5. POSIX ceilings and the parent-death watchdog (Windows ceilings are the host's Job Object).
6. ``ready`` frame, then the job loop.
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

    import platform

    import duckdb  # noqa: F401 - warm import
    import numpy  # noqa: F401 - warm import
    import pyarrow  # noqa: F401 - warm import

    import squant  # noqa: F401 - warm import
    from squant._runtime import runner

    info = limits.apply_from_env()
    info["netns"] = netns
    limits.start_parent_watchdog()
    channel.send({"t": "ready", "pid": os.getpid(), "python": platform.python_version(), "limits": info})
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
