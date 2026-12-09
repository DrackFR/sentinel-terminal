"""OS-level ceilings and lifecycle guards applied by the worker bootstrap before user code.

The Rust supervisor passes ``SQUANT_LIMIT_RAM_BYTES`` / ``SQUANT_LIMIT_CPU_PERCENT``:

* Windows: the worker places itself in a new Job Object with a process-tree commit limit
  (``JOB_OBJECT_LIMIT_JOB_MEMORY``), a hard CPU-rate cap, ``KILL_ON_JOB_CLOSE`` (descendants die
  with the worker) and ``DIE_ON_UNHANDLED_EXCEPTION``; the full-access handle is then replaced
  by a query-only duplicate so user code cannot relax the limits.
* Unix: ``setrlimit`` (``RLIMIT_DATA`` on Linux, ``RLIMIT_AS`` elsewhere; soft == hard so it
  cannot be raised) and a ``nice`` level proportional to the CPU ceiling. The host kills the
  whole process group on timeout and watches RSS on Linux.
* Everywhere: the worker exits when the host process dies.
"""

from __future__ import annotations

import os
import sys
import threading
import time
from typing import Any

_job_query_handle: int | None = None


def apply_from_env() -> dict[str, Any]:
    ram = int(os.environ.get("SQUANT_LIMIT_RAM_BYTES", "0") or 0)
    cpu = int(os.environ.get("SQUANT_LIMIT_CPU_PERCENT", "100") or 100)
    if sys.platform == "win32":
        return _apply_windows(ram, cpu)
    return _apply_posix(ram, cpu)


def _apply_posix(ram: int, cpu: int) -> dict[str, Any]:
    import resource

    info: dict[str, Any] = {"memory": False, "cpu": False}
    if ram > 0:
        limit = resource.RLIMIT_DATA if sys.platform.startswith("linux") else resource.RLIMIT_AS
        try:
            resource.setrlimit(limit, (ram, ram))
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


def _apply_windows(ram: int, cpu: int) -> dict[str, Any]:
    import ctypes
    from ctypes import wintypes

    global _job_query_handle
    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)

    class IoCounters(ctypes.Structure):
        _fields_ = [
            (name, ctypes.c_ulonglong)
            for name in (
                "ReadOperationCount",
                "WriteOperationCount",
                "OtherOperationCount",
                "ReadTransferCount",
                "WriteTransferCount",
                "OtherTransferCount",
            )
        ]

    class BasicLimits(ctypes.Structure):
        _fields_ = [
            ("PerProcessUserTimeLimit", ctypes.c_int64),
            ("PerJobUserTimeLimit", ctypes.c_int64),
            ("LimitFlags", wintypes.DWORD),
            ("MinimumWorkingSetSize", ctypes.c_size_t),
            ("MaximumWorkingSetSize", ctypes.c_size_t),
            ("ActiveProcessLimit", wintypes.DWORD),
            ("Affinity", ctypes.c_size_t),
            ("PriorityClass", wintypes.DWORD),
            ("SchedulingClass", wintypes.DWORD),
        ]

    class ExtendedLimits(ctypes.Structure):
        _fields_ = [
            ("BasicLimitInformation", BasicLimits),
            ("IoInfo", IoCounters),
            ("ProcessMemoryLimit", ctypes.c_size_t),
            ("JobMemoryLimit", ctypes.c_size_t),
            ("PeakProcessMemoryUsed", ctypes.c_size_t),
            ("PeakJobMemoryUsed", ctypes.c_size_t),
        ]

    class CpuRate(ctypes.Structure):
        _fields_ = [("ControlFlags", wintypes.DWORD), ("CpuRate", wintypes.DWORD)]

    kernel32.CreateJobObjectW.restype = wintypes.HANDLE
    kernel32.CreateJobObjectW.argtypes = [ctypes.c_void_p, wintypes.LPCWSTR]
    kernel32.SetInformationJobObject.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
    kernel32.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
    kernel32.GetCurrentProcess.restype = wintypes.HANDLE
    kernel32.DuplicateHandle.argtypes = [
        wintypes.HANDLE,
        wintypes.HANDLE,
        wintypes.HANDLE,
        ctypes.POINTER(wintypes.HANDLE),
        wintypes.DWORD,
        wintypes.BOOL,
        wintypes.DWORD,
    ]
    kernel32.CloseHandle.argtypes = [wintypes.HANDLE]

    job_object_extended_limit_information = 9
    job_object_cpu_rate_control_information = 15
    limit_job_memory = 0x0200
    limit_die_on_unhandled_exception = 0x0400
    limit_kill_on_job_close = 0x2000
    cpu_rate_enable, cpu_rate_hard_cap = 0x1, 0x4
    job_object_query = 0x0004

    info: dict[str, Any] = {"memory": False, "cpu": False, "job_object": False}
    job = kernel32.CreateJobObjectW(None, None)
    if not job:
        return info
    limits = ExtendedLimits()
    flags = limit_kill_on_job_close | limit_die_on_unhandled_exception
    if ram > 0:
        flags |= limit_job_memory
        limits.JobMemoryLimit = ram
    limits.BasicLimitInformation.LimitFlags = flags
    if kernel32.SetInformationJobObject(
        job, job_object_extended_limit_information, ctypes.byref(limits), ctypes.sizeof(limits)
    ):
        info["memory"] = ram > 0
    if 0 < cpu < 100:
        rate = CpuRate(cpu_rate_enable | cpu_rate_hard_cap, cpu * 100)
        if kernel32.SetInformationJobObject(
            job, job_object_cpu_rate_control_information, ctypes.byref(rate), ctypes.sizeof(rate)
        ):
            info["cpu"] = True
    current = kernel32.GetCurrentProcess()
    if not kernel32.AssignProcessToJobObject(job, current):
        kernel32.CloseHandle(job)
        return {"memory": False, "cpu": False, "job_object": False}
    info["job_object"] = True
    query = wintypes.HANDLE()
    if kernel32.DuplicateHandle(current, job, current, ctypes.byref(query), job_object_query, False, 0):
        _job_query_handle = query.value
    kernel32.CloseHandle(job)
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
