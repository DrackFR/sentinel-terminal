"""Framed binary control channel shared with the Rust host.

Frame: ``u32 LE header_len | u32 LE blob_len | header (UTF-8 JSON) | blob``. Headers are small
control-plane JSON; Arrow data never travels in frames (only shared-memory descriptors).
"""

from __future__ import annotations

import io
import json
import os
import struct
import sys
import threading
from typing import Any

_PREFIX = struct.Struct("<II")
MAX_HEADER_BYTES = 64 * 1024
MAX_BLOB_BYTES = 1024 * 1024

_channel: Channel | None = None


class Channel:
    """Blocking duplex channel over two file descriptors (thread-safe writes)."""

    def __init__(self, read_fd: int, write_fd: int) -> None:
        self._read_fd = read_fd
        self._write_fd = write_fd
        self._write_lock = threading.Lock()

    def send(self, header: dict[str, Any], blob: bytes = b"") -> None:
        data = json.dumps(header, separators=(",", ":"), allow_nan=False).encode("utf-8")
        if len(data) > MAX_HEADER_BYTES:
            raise ValueError(f"control header of {len(data)} bytes exceeds {MAX_HEADER_BYTES}")
        if len(blob) > MAX_BLOB_BYTES:
            raise ValueError(f"control payload of {len(blob)} bytes exceeds {MAX_BLOB_BYTES}")
        frame = _PREFIX.pack(len(data), len(blob)) + data + bytes(blob)
        with self._write_lock:
            view = memoryview(frame)
            while view:
                written = os.write(self._write_fd, view)
                view = view[written:]

    def recv(self) -> tuple[dict[str, Any], bytes] | None:
        prefix = self._read_exact(_PREFIX.size, allow_eof=True)
        if prefix is None:
            return None
        header_len, blob_len = _PREFIX.unpack(prefix)
        if header_len > MAX_HEADER_BYTES or blob_len > MAX_BLOB_BYTES:
            raise ConnectionError("oversized control frame")
        header = self._read_exact(header_len)
        blob = self._read_exact(blob_len) if blob_len else b""
        assert header is not None and blob is not None
        return json.loads(header), blob

    def _read_exact(self, n: int, allow_eof: bool = False) -> bytes | None:
        chunks: list[bytes] = []
        remaining = n
        while remaining:
            chunk = os.read(self._read_fd, remaining)
            if not chunk:
                if allow_eof and remaining == n:
                    return None
                raise ConnectionError("control channel closed mid-frame")
            chunks.append(chunk)
            remaining -= len(chunk)
        return b"".join(chunks)


class LogStream(io.TextIOBase):
    """Text stream forwarding complete lines to the host as ``log`` frames of the running job.

    Outside a job (or when the channel is unavailable) lines go to the raw stderr pipe.
    """

    def __init__(self, level: str, fallback_fd: int) -> None:
        super().__init__()
        self._level = level
        self._fallback_fd = fallback_fd
        self._buffer = ""
        self._lock = threading.Lock()

    @property
    def encoding(self) -> str:  # type: ignore[override]
        return "utf-8"

    def writable(self) -> bool:
        return True

    def isatty(self) -> bool:
        return False

    def write(self, s: str) -> int:
        if not isinstance(s, str):
            raise TypeError(f"write() argument must be str, not {type(s).__name__}")
        with self._lock:
            self._buffer += s
            while "\n" in self._buffer:
                line, self._buffer = self._buffer.split("\n", 1)
                self._emit(line)
        return len(s)

    def flush(self) -> None:
        with self._lock:
            if self._buffer:
                line, self._buffer = self._buffer, ""
                self._emit(line)

    def _emit(self, line: str) -> None:
        from squant._runtime import job as _job

        current = _job.current()
        channel = _channel
        if current is not None and channel is not None:
            try:
                channel.send(
                    {"t": "log", "job_id": current.job_id, "level": self._level, "line": line[:4096]}
                )
                return
            except (OSError, ValueError):
                pass
        os.write(self._fallback_fd, (line + "\n").encode("utf-8", "replace"))


def install_stdio() -> Channel:
    """Moves the control channel off fds 0/1 and redirects user stdio.

    After this call fd 0 reads ``os.devnull``, fd 1 (and the Win32 stdout handle) point at the
    stderr pipe so native writes cannot corrupt frames, and ``sys.stdout``/``sys.stderr``
    become :class:`LogStream` instances.
    """
    global _channel
    read_fd = os.dup(0)
    write_fd = os.dup(1)
    devnull = os.open(os.devnull, os.O_RDWR)
    os.dup2(devnull, 0)
    os.dup2(2, 1)
    os.close(devnull)
    if sys.platform == "win32":
        _retarget_win32_std_handles()
    raw_stderr = os.dup(2)
    sys.stdin = open(os.devnull, encoding="utf-8")  # noqa: SIM115 - process lifetime
    sys.stdout = LogStream("info", raw_stderr)
    sys.stderr = LogStream("warn", raw_stderr)
    _channel = Channel(read_fd, write_fd)
    return _channel


def _retarget_win32_std_handles() -> None:
    import ctypes
    import msvcrt

    kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
    kernel32.SetStdHandle.argtypes = [ctypes.c_uint32, ctypes.c_void_p]
    std_input, std_output = 0xFFFFFFF6, 0xFFFFFFF5  # (DWORD)-10, (DWORD)-11
    kernel32.SetStdHandle(std_input, msvcrt.get_osfhandle(0))
    kernel32.SetStdHandle(std_output, msvcrt.get_osfhandle(2))


def channel() -> Channel:
    """The worker's control channel (only inside a worker process)."""
    if _channel is None:
        raise RuntimeError("not running inside a SQuant worker")
    return _channel
