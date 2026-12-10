"""Worker channel: length-prefixed frames on the worker's stdio.

Frame: ``u32 LE header_len | u32 LE blob_len | header (UTF-8 JSON) | blob``. The header is
control JSON only; tabular data travels in the blob as Arrow IPC stream bytes.
"""

from __future__ import annotations

import json
import struct
import threading
from typing import Any, BinaryIO, Callable, Optional

MAX_HEADER = 1024 * 1024
MAX_BLOB = 1024 * 1024 * 1024

_PREFIX = struct.Struct("<II")


class ChannelClosed(EOFError):
    """The host closed the channel."""


def _read_exact(stream: BinaryIO, n: int) -> bytes:
    chunks = []
    remaining = n
    while remaining:
        chunk = stream.read(remaining)
        if not chunk:
            raise ChannelClosed("channel closed mid-frame")
        chunks.append(chunk)
        remaining -= len(chunk)
    return b"".join(chunks)


def encode(header: dict, blob: bytes = b"") -> bytes:
    head = json.dumps(header, separators=(",", ":"), default=str).encode("utf-8")
    if len(head) > MAX_HEADER or len(blob) > MAX_BLOB:
        raise ValueError("frame too large")
    return _PREFIX.pack(len(head), len(blob)) + head + blob


def read_frame(stream: BinaryIO) -> Optional[tuple[dict, bytes]]:
    """One frame, or ``None`` on EOF at a frame boundary."""
    first = stream.read(1)
    if not first:
        return None
    prefix = first + _read_exact(stream, 7)
    head_len, blob_len = _PREFIX.unpack(prefix)
    if head_len > MAX_HEADER or blob_len > MAX_BLOB:
        raise ValueError("frame too large")
    header = json.loads(_read_exact(stream, head_len).decode("utf-8"))
    blob = _read_exact(stream, blob_len) if blob_len else b""
    return header, blob


class HostError(RuntimeError):
    """The host refused or failed a request (message is user-facing)."""


class Channel:
    """The real channel: frames in on ``inp``, frames out on ``out``."""

    def __init__(self, inp: BinaryIO, out: BinaryIO) -> None:
        self._inp = inp
        self._out = out
        self._lock = threading.Lock()
        self._next_call = 0
        self.job_id: Optional[int] = None

    def send(self, header: dict, blob: bytes = b"") -> None:
        frame = encode(header, blob)
        with self._lock:
            self._out.write(frame)
            self._out.flush()

    def recv(self) -> Optional[tuple[dict, bytes]]:
        return read_frame(self._inp)

    def call(self, method: str, params: dict) -> tuple[dict, Optional[bytes]]:
        """A blocking request to the host; returns ``(meta, arrow_bytes_or_None)``."""
        self._next_call += 1
        call_id = self._next_call
        self.send({"t": "call", "job_id": self.job_id, "call_id": call_id, "method": method, "params": params})
        while True:
            frame = self.recv()
            if frame is None:
                raise ChannelClosed("host closed the channel")
            header, blob = frame
            if header.get("t") == "reply" and header.get("call_id") == call_id:
                if not header.get("ok"):
                    raise HostError(header.get("error") or "host error")
                meta = header.get("meta") or {}
                return meta, (blob if meta.get("arrow") else None)

    # Outputs, logs and progress are plain sends.
    def emit(self, header: dict, blob: bytes = b"") -> None:
        header = dict(header)
        header["job_id"] = self.job_id
        self.send(header, blob)


class FakeChannel:
    """In-process channel for tests and local use.

    ``handlers`` maps a method (``data.ohlcv``…) to ``fn(params) -> (meta, table_or_None)``
    where the table is anything :func:`squant._arrow.to_arrow` accepts. Every emitted frame is
    kept in ``sent`` and every call in ``calls``.
    """

    def __init__(self, handlers: Optional[dict[str, Callable[[dict], Any]]] = None) -> None:
        self.handlers = dict(handlers or {})
        self.sent: list[tuple[dict, bytes]] = []
        self.calls: list[tuple[str, dict]] = []
        self.job_id: Optional[int] = 1

    def send(self, header: dict, blob: bytes = b"") -> None:
        # Round-trip through the real codec so tests exercise the framing.
        encoded = encode(header, blob)
        import io

        decoded = read_frame(io.BytesIO(encoded))
        assert decoded is not None
        self.sent.append(decoded)

    def emit(self, header: dict, blob: bytes = b"") -> None:
        header = dict(header)
        header["job_id"] = self.job_id
        self.send(header, blob)

    def call(self, method: str, params: dict) -> tuple[dict, Optional[bytes]]:
        from .. import _arrow

        self.calls.append((method, json.loads(json.dumps(params, default=str))))
        handler = self.handlers.get(method)
        if handler is None:
            raise HostError(f"`{method}` is not available")
        meta, table = handler(params)
        if table is None:
            return dict(meta or {}), None
        return dict(meta or {}), _arrow.to_ipc(_arrow.to_arrow(table))

    def outputs(self) -> list[tuple[dict, bytes]]:
        return [(h, b) for h, b in self.sent if h.get("t") == "output"]


_channel: Any = None


def set_channel(channel: Any) -> None:
    global _channel
    _channel = channel


def get_channel() -> Any:
    if _channel is None:
        raise HostError("not connected to the Sentinel host (run this code as a SQuant job or widget)")
    return _channel
