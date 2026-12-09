"""Host-service reverse calls multiplexed on the worker control channel (no sockets).

``call(service, method, payload, inputs)`` returns ``(reply_payload, reply_tables)``. Services not
allowlisted for the job raise :class:`PermissionError`; calls carry the job's capability nonce.
"""

from __future__ import annotations

import itertools
import threading
from collections.abc import Sequence
from typing import Any

import pyarrow as pa

from squant._runtime import ipc, job, protocol

MAX_PAYLOAD_BYTES = 1024 * 1024
_call_lock = threading.Lock()
_call_ids = itertools.count(1)

_ERRORS: dict[str, type[Exception]] = {
    "capability": PermissionError,
    "denied": PermissionError,
    "payload": ValueError,
    "not_found": LookupError,
}


def call(
    service: str,
    method: str,
    payload: bytes = b"",
    inputs: Sequence[pa.RecordBatch | pa.Table] = (),
) -> tuple[bytes, list[pa.Table]]:
    """Calls a host service on behalf of the running job."""
    ctx = job.context()
    return _call(ctx.job_id, ctx._nonce, service, method, payload, inputs)


def _call(
    job_id: int,
    nonce: str,
    service: str,
    method: str,
    payload: bytes,
    inputs: Sequence[Any],
) -> tuple[bytes, list[pa.Table]]:
    payload = bytes(payload)
    if len(payload) > MAX_PAYLOAD_BYTES:
        raise ValueError(f"host-call payload exceeds {MAX_PAYLOAD_BYTES} bytes")
    descriptors = [ipc.write_table(t) for t in inputs]
    channel = protocol.channel()
    with _call_lock:
        call_id = next(_call_ids)
        channel.send(
            {
                "t": "host_call",
                "job_id": job_id,
                "call_id": call_id,
                "nonce": nonce,
                "service": str(service),
                "method": str(method),
                "inputs": descriptors,
            },
            payload,
        )
        while True:
            frame = channel.recv()
            if frame is None:
                raise ConnectionError("host closed the control channel")
            header, blob = frame
            if header.get("t") == "host_reply" and header.get("call_id") == call_id:
                break
    if not header.get("ok"):
        error = _ERRORS.get(header.get("error_kind") or "", RuntimeError)
        raise error(header.get("message") or "host call failed")
    return blob, [ipc.read_table(d) for d in header.get("outputs", [])]
