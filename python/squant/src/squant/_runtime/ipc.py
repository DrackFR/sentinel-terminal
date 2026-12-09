"""Zero-copy shared-memory Arrow IPC regions (Rules S3, D4).

A region is one Arrow IPC stream in a file under the host's shared-memory root
(``SQUANT_SHM_ROOT``). Region ids are ``<scope>.<32 hex>``: scope ``h`` is the host-written
directory ``<root>/host`` (job and host-call inputs; read-only for workers, not listable), scope
``w<16 hex>`` is one worker's private directory ``<root>/w<16 hex>`` (``SQUANT_SHM_DIR``; the
only place this worker writes). Only the descriptor ``{"region_id", "byte_len",
"schema_fingerprint"}`` crosses the control channel; the host copies worker-written regions
before decoding them. Mirrors ``sentinel_squant::shm_bridge`` (fingerprint grammar included).
"""

from __future__ import annotations

import hashlib
import mmap
import os
import re
import secrets
import sys
import threading
from pathlib import Path
from typing import Any

import pyarrow as pa

ARROW_ONLY_ROW_THRESHOLD = 1_000
_REGION_ID = re.compile(r"^(h|w[0-9a-f]{16})\.([0-9a-f]{32})$")

Descriptor = dict[str, Any]


class JsonAnalyticalPayloadForbidden(TypeError):
    """Analytical rows offered as JSON/Python objects instead of Arrow (Rules S3, D4)."""


def _env_path(name: str) -> Path:
    value = os.environ.get(name)
    if not value:
        raise RuntimeError(f"{name} is not set (not inside a SQuant worker)")
    return Path(value)


def shm_root() -> Path:
    """The host's shared-memory root."""
    return _env_path("SQUANT_SHM_ROOT")


def shm_dir() -> Path:
    """This worker's private region directory (the only one it may write)."""
    return _env_path("SQUANT_SHM_DIR")


def shm_scope() -> str:
    scope = os.environ.get("SQUANT_SHM_SCOPE", "")
    if not re.fullmatch(r"w[0-9a-f]{16}", scope):
        raise RuntimeError("SQUANT_SHM_SCOPE is not set (not inside a SQuant worker)")
    return scope


def region_path(region_id: str) -> Path:
    match = _REGION_ID.match(region_id) if isinstance(region_id, str) else None
    if match is None:
        raise ValueError("malformed region id")
    scope, name = match.group(1), match.group(2)
    return shm_root() / ("host" if scope == "h" else scope) / f"{name}.arrow"


_UNITS = {"s": "s", "ms": "ms", "us": "us", "ns": "ns"}


def _canonical_type(t: pa.DataType) -> str:
    types = pa.types
    simple = [
        (types.is_null, "null"),
        (types.is_boolean, "bool"),
        (types.is_int8, "i8"),
        (types.is_int16, "i16"),
        (types.is_int32, "i32"),
        (types.is_int64, "i64"),
        (types.is_uint8, "u8"),
        (types.is_uint16, "u16"),
        (types.is_uint32, "u32"),
        (types.is_uint64, "u64"),
        (types.is_float16, "f16"),
        (types.is_float32, "f32"),
        (types.is_float64, "f64"),
        (types.is_large_string, "large_utf8"),
        (types.is_string_view, "utf8_view"),
        (types.is_string, "utf8"),
        (types.is_large_binary, "large_binary"),
        (types.is_binary_view, "binary_view"),
        (types.is_fixed_size_binary, None),
        (types.is_binary, "binary"),
        (types.is_date32, "date32"),
        (types.is_date64, "date64"),
    ]
    for predicate, code in simple:
        if predicate(t):
            if code is None:
                break
            return code
    if types.is_fixed_size_binary(t) and not types.is_decimal(t):
        return f"fsb[{t.byte_width}]"
    if types.is_timestamp(t):
        return f"ts[{_UNITS[t.unit]},{t.tz or ''}]"
    if types.is_time32(t):
        return f"time32[{_UNITS[t.unit]}]"
    if types.is_time64(t):
        return f"time64[{_UNITS[t.unit]}]"
    if types.is_duration(t):
        return f"dur[{_UNITS[t.unit]}]"
    if types.is_decimal128(t):
        return f"dec128[{t.precision},{t.scale}]"
    if types.is_decimal256(t):
        return f"dec256[{t.precision},{t.scale}]"
    if types.is_large_list(t):
        return "large_list<" + _canonical_field(t.value_field) + ">"
    if types.is_fixed_size_list(t):
        return f"fsl[{t.list_size}]<" + _canonical_field(t.value_field) + ">"
    if types.is_map(t):
        entries = pa.field(
            "entries",
            pa.struct([t.key_field, t.item_field]),
            nullable=False,
        )
        return f"map[{'s' if t.keys_sorted else 'u'}]<" + _canonical_field(entries) + ">"
    if types.is_list(t):
        return "list<" + _canonical_field(t.value_field) + ">"
    if types.is_struct(t):
        return "struct<" + "".join(_canonical_field(t.field(i)) + "," for i in range(t.num_fields)) + ">"
    if types.is_dictionary(t):
        return f"dict<{_canonical_type(t.index_type)},{_canonical_type(t.value_type)}>"
    return f"other:{t}"


def _canonical_field(f: pa.Field) -> str:
    name = f.name
    return f"{len(name.encode('utf-8'))}:{name}:{_canonical_type(f.type)}:{'n' if f.nullable else 'r'}"


def schema_fingerprint(schema: pa.Schema) -> str:
    """SHA-256 of the canonical schema text shared with the Rust host."""
    text = "squant-schema-v1\n" + "".join(_canonical_field(f) + ";" for f in schema)
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def _as_batches(data: Any) -> tuple[pa.Schema, list[pa.RecordBatch]]:
    if isinstance(data, pa.RecordBatch):
        return data.schema, [data]
    if isinstance(data, pa.Table):
        table = data.combine_chunks()
        return table.schema, table.to_batches()
    raise JsonAnalyticalPayloadForbidden(
        "analytical payloads must be pyarrow Tables/RecordBatches sent through shared memory; "
        f"got {type(data).__name__} (JSON analytical payloads are forbidden)"
    )


def _encode_into(sink: Any, schema: pa.Schema, batches: list[pa.RecordBatch]) -> None:
    with pa.ipc.new_stream(sink, schema) as writer:
        for batch in batches:
            writer.write_batch(batch)


class _Spare:
    """A pre-faulted, never-published region (single use)."""

    __slots__ = ("capacity", "mapped", "path", "region_id")

    def __init__(self, region_id: str, path: Any, mapped: mmap.mmap, capacity: int) -> None:
        self.region_id = region_id
        self.path = path
        self.mapped = mapped
        self.capacity = capacity


_SPARE_GRANULE = 1 << 20
_SPARE_MAX = 256 << 20
_spare: _Spare | None = None
_spare_lock = threading.Lock()
_refill_wanted: list[int] = []
_refill_event = threading.Event()
_refill_thread: threading.Thread | None = None


def _map_new(size: int) -> tuple[str, Any, mmap.mmap]:
    region_id = f"{shm_scope()}.{secrets.token_hex(16)}"
    path = region_path(region_id)
    fd = os.open(path, os.O_RDWR | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0), 0o600)
    try:
        if sys.platform != "win32":
            os.ftruncate(fd, size)  # sparse extension on POSIX; mmap needs the final size
        mapped = mmap.mmap(fd, size)
    except BaseException:
        os.close(fd)
        path.unlink(missing_ok=True)
        raise
    os.close(fd)
    return region_id, path, mapped


def _prefault(mapped: mmap.mmap, size: int) -> None:
    """Touches every page without holding the GIL (``ctypes.memset`` releases it)."""
    import ctypes

    view = (ctypes.c_char * size).from_buffer(mapped)
    try:
        ctypes.memset(ctypes.addressof(view), 0, size)
    finally:
        del view


def _refill_loop() -> None:
    global _spare
    while True:
        _refill_event.wait()
        with _spare_lock:
            wanted = max(_refill_wanted, default=0)
            _refill_wanted.clear()
            _refill_event.clear()
            current = _spare is not None and _spare.path.parent == shm_dir()
            have = _spare.capacity if current and _spare is not None else 0
        if wanted <= have or wanted <= 0:
            continue
        capacity = -(-wanted // _SPARE_GRANULE) * _SPARE_GRANULE
        try:
            region_id, path, mapped = _map_new(capacity)
            _prefault(mapped, capacity)
        except Exception:  # noqa: BLE001 - the hot path falls back to a fresh region
            continue
        spare = _Spare(region_id, path, mapped, capacity)
        with _spare_lock:
            old, _spare = _spare, spare
        if old is not None:
            old.mapped.close()
            old.path.unlink(missing_ok=True)


def runtime_threads() -> frozenset[int]:
    """Idents of the worker-lifetime threads this module started (never a job's leak)."""
    thread = _refill_thread
    return frozenset({thread.ident}) if thread is not None and thread.ident is not None else frozenset()


def _take_spare(size: int) -> _Spare | None:
    global _spare, _refill_thread
    if size > _SPARE_MAX:
        return None
    with _spare_lock:
        usable = (
            _spare is not None
            and _spare.capacity >= size
            and _spare.path.parent == shm_dir()
            and _spare.path.exists()  # the host sweeper may have removed an old idle spare
        )
        spare = _spare if usable else None
        if spare is not None:
            _spare = None
        _refill_wanted.append(size + size // 4)
        _refill_event.set()
        if _refill_thread is None:
            _refill_thread = threading.Thread(target=_refill_loop, name="squant-shm-prefault", daemon=True)
            _refill_thread.start()
    return spare


def _encode_into(sink: Any, schema: pa.Schema, batches: list[pa.RecordBatch]) -> None:
    with pa.ipc.new_stream(sink, schema) as writer:
        for batch in batches:
            writer.write_batch(batch)


def write_table(data: Any) -> Descriptor:
    """Writes a Table/RecordBatch into a memory-mapped region (one copy).

    The stream size is computed with a mock pass, then the IPC stream is written straight into a
    mapping: a pre-faulted spare region prepared by a background thread when one is large
    enough (single use, the file may be longer than ``byte_len``), else a fresh mapping of the
    exact size. Mapped writes matter on Windows: files grown through ``WriteFile`` are re-scanned
    by on-access antivirus at their next open (~6 ms for 5 MB), and ``ftruncate`` zero-fills.
    """
    schema, batches = _as_batches(data)
    mock = pa.MockOutputStream()
    _encode_into(mock, schema, batches)
    size = mock.size()
    spare = _take_spare(size)
    if spare is not None:
        region_id, path, mapped = spare.region_id, spare.path, spare.mapped
    else:
        region_id, path, mapped = _map_new(size)
    try:
        buffer = pa.py_buffer(mapped)
        sink = pa.FixedSizeBufferWriter(buffer)
        _encode_into(sink, schema, batches)
        sink.close()
        del sink, buffer  # release buffer exports before unmapping
    except BaseException:
        mapped.close()
        path.unlink(missing_ok=True)
        raise
    mapped.close()
    return {"region_id": region_id, "byte_len": size, "schema_fingerprint": schema_fingerprint(schema)}


def read_table(desc: Descriptor) -> pa.Table:
    """Maps a region zero-copy and returns its table (buffers reference the mapping)."""
    path = region_path(desc["region_id"])
    mapped = pa.memory_map(str(path), "r")
    if mapped.size() < int(desc["byte_len"]):
        raise ValueError("region is shorter than its descriptor")
    reader = pa.ipc.open_stream(mapped)
    if schema_fingerprint(reader.schema) != desc["schema_fingerprint"]:
        raise ValueError("schema fingerprint mismatch")
    return reader.read_all()


def delete_region(desc: Descriptor) -> None:
    """Deletes a region this process created and never published (best effort)."""
    try:
        region_path(desc["region_id"]).unlink()
    except OSError:
        pass
