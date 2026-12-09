"""Shared-memory Arrow regions and the anti-JSON rule."""

from __future__ import annotations

import pyarrow as pa
import pytest

from squant._runtime import ipc

# Pinned against `sentinel_squant::shm_bridge::schema_fingerprint` (Rust unit test
# `fingerprint_matches_python_pin`): both sides must agree byte for byte.
OHLCV_FINGERPRINT = "f7357f5b36208b7767df306bdbeb99fc80e2ff3bc87eda228564cb6d29a22569"
MACRO_FINGERPRINT = "7a84128f20e7c21dae84cfce73b097a6ff75a99b1d78e6e1ff1961f9c56e10b7"


def ohlcv_schema() -> pa.Schema:
    return pa.schema(
        [pa.field("timestamp_ns", pa.int64(), nullable=False)]
        + [pa.field(n, pa.float64(), nullable=False) for n in ("open", "high", "low", "close", "volume")]
    )


def test_fingerprints_match_rust() -> None:
    from squant.data import MACRO_SCHEMA

    assert ipc.schema_fingerprint(ohlcv_schema()) == OHLCV_FINGERPRINT
    assert ipc.schema_fingerprint(MACRO_SCHEMA) == MACRO_FINGERPRINT


def test_round_trip_100k_rows_zero_copy(shm_dir) -> None:
    n = 100_000
    table = pa.table(
        {
            "timestamp_ns": pa.array(range(n), pa.int64()),
            **{c: pa.array([float(i) * 0.5 for i in range(n)], pa.float64()) for c in ("open", "high", "low", "close", "volume")},
        },
        schema=ohlcv_schema(),
    )
    desc = ipc.write_table(table)
    assert desc["byte_len"] > n * 48
    back = ipc.read_table(desc)
    assert back.equals(table)
    # A second write uses the pre-faulted spare once the background thread prepared it.
    import time

    for _ in range(100):
        if ipc._spare is not None:
            break
        time.sleep(0.01)
    assert ipc._spare is not None and ipc._spare.capacity >= desc["byte_len"]
    second = ipc.write_table(table)
    assert ipc.read_table(second).equals(table)


def test_json_payloads_are_forbidden(shm_dir) -> None:
    rows = [{"close": float(i)} for i in range(5_000)]
    with pytest.raises(ipc.JsonAnalyticalPayloadForbidden):
        ipc.write_table(rows)


def test_descriptor_validation(shm_dir) -> None:
    desc = ipc.write_table(pa.table({"a": [1, 2, 3]}))
    with pytest.raises(ValueError):
        ipc.read_table({**desc, "region_id": "../../etc/passwd"})
    with pytest.raises(ValueError):
        ipc.read_table({**desc, "byte_len": 1 << 40})
    with pytest.raises(ValueError):
        ipc.read_table({**desc, "schema_fingerprint": "0" * 64})


def test_bench_shm_round_trip(benchmark, shm_dir) -> None:
    n = 100_000
    table = pa.table({c: pa.array([float(i) for i in range(n)]) for c in ("a", "b", "c", "d", "e", "f")})

    def round_trip() -> None:
        desc = ipc.write_table(table)
        ipc.read_table(desc)
        ipc.delete_region(desc)

    benchmark(round_trip)
