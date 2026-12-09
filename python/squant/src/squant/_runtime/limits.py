"""OS-level ceilings and lifecycle guards applied by the worker bootstrap before user code.

* Windows: the Rust host owns the worker's Job Object (process-tree memory limit, CPU hard cap,
  active-process limit, kill-on-close, termination of the whole tree on timeout/cancel); the
  worker holds no handle to it.
* Unix: ``setrlimit`` (``RLIMIT_DATA`` on Linux, ``RLIMIT_AS`` elsewhere; soft == hard so it
  cannot be raised), a ``nice`` level proportional to the CPU ceiling and ``PR_SET_PDEATHSIG``.
  ``RLIMIT_NPROC`` is not used (Linux counts every task of the user against it). The host is a
  child subreaper and kills the process group plus every re-parented descendant (Linux).
* Everywhere: the worker exits when the host process dies.
"""

from __future__ import annotations

import os
import sys
import threading
import time
from typing import Any



_RESERVATION_HEADROOM = 1024 * 1024 * 1024


def apply_from_env() -> dict[str, Any]:
    ram = int(os.environ.get("SQUANT_LIMIT_RAM_BYTES", "0") or 0)
    cpu = int(os.environ.get("SQUANT_LIMIT_CPU_PERCENT", "100") or 100)
    if sys.platform == "win32":
        return {"memory": "job-object", "cpu": "job-object", "processes": "job-object"}
    return _apply_posix(ram, cpu)


def _apply_posix(ram: int, cpu: int) -> dict[str, Any]:
    import resource

    info: dict[str, Any] = {"memory": False, "cpu": False}
    if ram > 0:
        # A hard backstop on reserved memory. The resident ceiling itself is enforced by the
        # host, which samples the worker's RSS every 100 ms and ends the job with
        # MemoryExceeded. RLIMIT_DATA/AS count address-space reservations (allocator arenas,
        # native thread stacks), which after the warm imports are ~300 MB against ~80 MB RSS on
        # Linux; a limit equal to the RAM ceiling would make thread creation fail. The headroom
        # (1 GiB) keeps the backstop finite without failing ordinary jobs.
        limit = resource.RLIMIT_DATA if sys.platform.startswith("linux") else resource.RLIMIT_AS
        backstop = ram + _RESERVATION_HEADROOM
        try:
            resource.setrlimit(limit, (backstop, backstop))
            info["memory"] = True
        except (ValueError, OSError):
            pass
    if 0 < cpu < 100:
        try:
            os.nice(min(19, (100 - cpu) // 5))
            info["cpu"] = True
        except OSError:
            pass
    return info


_peak_reader: Any = None


def _windows_peak_reader() -> Any:
    import ctypes
    from ctypes import wintypes

    class Counters(ctypes.Structure):
        _fields_ = [
            ("cb", wintypes.DWORD),
            ("PageFaultCount", wintypes.DWORD),
            ("PeakWorkingSetSize", ctypes.c_size_t),
            ("WorkingSetSize", ctypes.c_size_t),
            ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPagedPoolUsage", ctypes.c_size_t),
            ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
            ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
            ("PagefileUsage", ctypes.c_size_t),
            ("PeakPagefileUsage", ctypes.c_size_t),
        ]

    psapi = ctypes.WinDLL("psapi")
    kernel32 = ctypes.WinDLL("kernel32")
    kernel32.GetCurrentProcess.restype = wintypes.HANDLE
    psapi.GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.c_void_p, wintypes.DWORD]
    counters = Counters()
    counters.cb = ctypes.sizeof(counters)
    process = kernel32.GetCurrentProcess()

    def read() -> int:
        if psapi.GetProcessMemoryInfo(process, ctypes.byref(counters), counters.cb):
            return int(counters.PeakWorkingSetSize // (1024 * 1024))
        return 0

    return read


def peak_rss_mb() -> int:
    """Peak resident memory of this worker in MB (best effort)."""
    global _peak_reader
    try:
        if sys.platform == "win32":
            if _peak_reader is None:
                _peak_reader = _windows_peak_reader()
            return int(_peak_reader())
        import resource

        peak = resource.getrusage(resource.RUSAGE_SELF).ru_maxrss
        return int(peak // 1024 if sys.platform.startswith("linux") else peak // (1024 * 1024))
    except Exception:  # noqa: BLE001 - diagnostics only
        return 0


def isolate_network(policy_text: str | None) -> bool:
    """Linux, ``Denied`` policy: move into fresh user+network namespaces (loopback up).

    Must run while the process is still single-threaded. Returns whether isolation applied.
    """
    if not sys.platform.startswith("linux") or not hasattr(os, "unshare"):
        return False
    import json

    try:
        if json.loads(policy_text or '{"mode":"denied"}').get("mode") != "denied":
            return False
        os.unshare(os.CLONE_NEWUSER | os.CLONE_NEWNET)
    except (OSError, ValueError):
        return False
    try:
        import fcntl
        import socket
        import struct

        siocgifflags, siocsifflags, iff_up = 0x8913, 0x8914, 0x1
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
            ifreq = struct.pack("16sH14s", b"lo", 0, b"\0" * 14)
            flags = struct.unpack("16sH14s", fcntl.ioctl(s, siocgifflags, ifreq))[1]
            fcntl.ioctl(s, siocsifflags, struct.pack("16sH14s", b"lo", flags | iff_up, b"\0" * 14))
    except OSError:
        pass
    return True


def start_parent_watchdog() -> None:
    """Exits the worker as soon as the supervising host process dies."""
    parent = os.getppid()
    if sys.platform == "win32":
        import ctypes
        from ctypes import wintypes

        kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel32.OpenProcess.restype = wintypes.HANDLE
        kernel32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        kernel32.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
        synchronize, infinite = 0x00100000, 0xFFFFFFFF
        handle = kernel32.OpenProcess(synchronize, False, parent)
        if not handle:
            return

        def wait_parent() -> None:
            kernel32.WaitForSingleObject(handle, infinite)
            os._exit(0)

        threading.Thread(target=wait_parent, name="squant-parent-watchdog", daemon=True).start()
        return
    if sys.platform.startswith("linux"):
        try:
            import ctypes

            libc = ctypes.CDLL(None, use_errno=True)
            libc.prctl(1, 9)  # PR_SET_PDEATHSIG, SIGKILL
        except (OSError, AttributeError):
            pass

    def poll_parent() -> None:
        while True:
            time.sleep(1.0)
            if os.getppid() != parent:
                os._exit(0)

    threading.Thread(target=poll_parent, name="squant-parent-watchdog", daemon=True).start()
