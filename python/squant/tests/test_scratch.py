"""Scratch store and SDK DuckDB lockdown (SPEC-0009 §4.3, §4.10 A2-r4)."""

from __future__ import annotations

from datetime import datetime, timezone
from pathlib import Path

import duckdb
import pyarrow as pa
import pyarrow.parquet as pq
import pytest

import squant as sq
from squant import data as sq_data
import importlib

sq_scratch = importlib.import_module("squant._scratch")
from squant._runtime import ceiling as _ceiling
from squant._runtime import job as _job

C_NS = 1_717_416_000_000_000_000  # 2024-06-03T12:00:00Z
NS = pa.timestamp("ns", tz="UTC")


@pytest.fixture
def stores(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> dict[str, Path]:
    prod = tmp_path / "prod.duckdb"
    with duckdb.connect(str(prod)) as con:
        con.execute("CREATE TABLE quotes AS SELECT 1 AS id, 10.5 AS px")
    parquet = tmp_path / "parquet"
    bars = parquet / "raw_ohlcv" / "asset_class=EQ" / "region=US" / "year=2024"
    bars.mkdir(parents=True)
    pq.write_table(
        pa.table(
            {
                "figi": ["BBG000BLNNH6"] * 3,
                "timestamp_ns": [C_NS - 10, C_NS - 10, C_NS - 5],
                "known_at_ns": [C_NS - 1, C_NS + 1, C_NS],
                "close": [1.0, 2.0, 3.0],
            }
        ),
        bars / "BBG000BLNNH6-2024.parquet",
    )
    (parquet / "corporate_actions").mkdir(parents=True)
    pq.write_table(
        pa.table({"figi": ["A", "B"], "known_at": pa.array([C_NS, C_NS + 1], NS)}),
        parquet / "corporate_actions" / "a.parquet",
    )
    (parquet / "macro_pit_vintages").mkdir(parents=True)
    pq.write_table(
        pa.table(
            {
                "series_id": ["GDP", "GDP", "GDP"],
                "known_at": pa.array([C_NS - 100, C_NS - 50, C_NS + 1], NS),
                "realtime_end": pa.array([C_NS - 50, C_NS + 1, None], NS),
                "value": [1.0, 2.0, 3.0],
            }
        ),
        parquet / "macro_pit_vintages" / "m.parquet",
    )
    (parquet / "extracted_kpis").mkdir(parents=True)
    pq.write_table(pa.table({"x": [1]}), parquet / "extracted_kpis" / "k.parquet")
    other = tmp_path / "projects" / "B"
    other.mkdir(parents=True)
    (other / "data.csv").write_text("a\n1\n", encoding="utf-8")
    scratch = tmp_path / "scratch" / "alpha"
    monkeypatch.setenv("SENTINEL_READONLY_DUCKDB", str(prod))
    monkeypatch.setenv("SENTINEL_PARQUET_ROOT", str(parquet))
    monkeypatch.setenv("SENTINEL_SCRATCH_DIR", str(scratch))
    monkeypatch.setenv("SQUANT_SCRATCH_QUOTA_BYTES", str(1024 * 1024))
    monkeypatch.setenv("SQUANT_AS_OF_CEILING", str(C_NS))
    _ceiling._reread_for_tests()  # a fresh kernel start reads the ceiling once
    sq_data._reset_query_connection()
    yield {"prod": prod, "parquet": parquet, "other": other, "scratch": scratch}
    sq_data._reset_query_connection()
    monkeypatch.delenv("SQUANT_AS_OF_CEILING", raising=False)
    _ceiling._reread_for_tests()


def _sql(path: Path) -> str:
    return str(path).replace("'", "''")


def test_production_is_read_only(stores: dict[str, Path]) -> None:
    with sq.readonly_connection() as con:
        assert con.execute("SELECT px FROM quotes").fetchall() == [(10.5,)]
        with pytest.raises(duckdb.Error, match="read-only"):
            con.execute("INSERT INTO quotes VALUES (2, 11.0)")


def test_scratch_has_no_production_read_or_write_path(stores: dict[str, Path]) -> None:
    """§7 (A2-r4, R4-4): no `prod`; production files, other projects and extensions refused."""
    prod, parquet, other = stores["prod"], stores["parquet"], stores["other"]
    with sq.scratch() as con:
        con.execute("CREATE TABLE feat AS SELECT 1 AS id")
        assert con.execute("SELECT id FROM feat").fetchall() == [(1,)]
        names = {row[0] for row in con.execute("SELECT database_name FROM duckdb_databases()").fetchall()}
        assert "prod" not in names, names
        for statement in (
            f"ATTACH '{_sql(prod)}' AS p",
            f"ATTACH '{_sql(prod)}' AS p (READ_ONLY)",
            f"SELECT * FROM read_parquet('{_sql(parquet)}/raw_ohlcv/**')",
            f"SELECT * FROM read_csv('{_sql(other / 'data.csv')}')",
            f"COPY (SELECT 1) TO '{_sql(other / 'x.csv')}'",
        ):
            with pytest.raises(duckdb.PermissionException):
                con.execute(statement)
        for statement in (
            "SET enable_external_access = true",
            f"SET allowed_directories = ['{_sql(other)}']",
            "SET lock_configuration = false",
        ):
            with pytest.raises(duckdb.Error, match="locked"):
                con.execute(statement)
        with pytest.raises(duckdb.Error, match="disabled"):
            con.execute("LOAD httpfs")
    assert not (other / "x.csv").exists()


def _assert_pit(con: sq_scratch.ScratchConnection) -> None:
    assert con.execute("SELECT max(known_at_ns), count(*) FROM pit_raw_ohlcv").fetchall() == [(C_NS, 2)]
    assert con.execute("SELECT count(*) FROM pit_corporate_actions").fetchall() == [(1,)]
    rows = con.execute(
        "SELECT value, realtime_end IS NULL FROM pit_macro_pit_vintages ORDER BY value"
    ).fetchall()
    # The vintage known before C whose realtime_end is after C reads realtime_end as NULL; the one
    # known after C is absent.
    assert rows == [(1.0, False), (2.0, True)], rows
    with pytest.raises(duckdb.CatalogException):
        con.execute("SELECT * FROM pit_extracted_kpis")
    with pytest.raises(duckdb.Error):
        con.execute("INSERT INTO pit_raw_ohlcv SELECT * FROM pit_raw_ohlcv")


def test_pit_relations_cut_at_the_kernel_ceiling(stores: dict[str, Path]) -> None:
    with sq.scratch() as con:
        _assert_pit(con)
        _assert_pit(con.cursor())


def test_ceiling_is_read_once_before_user_code(stores: dict[str, Path], monkeypatch: pytest.MonkeyPatch) -> None:
    """§4.3 A2.1 i4: changing SQUANT_AS_OF_CEILING after start has no effect."""
    import os

    monkeypatch.setenv("SQUANT_AS_OF_CEILING", str(C_NS + 10**18))
    os.putenv("SQUANT_AS_OF_CEILING", str(C_NS + 10**18))
    assert sq_scratch.ceiling_ns() == C_NS
    with sq.scratch() as con:
        _assert_pit(con)
    with pytest.raises(ValueError, match="beyond kernel ceiling"):
        sq.prices("BBG000BLNNH6", as_of_date=datetime.fromtimestamp((C_NS + 10**9) / 1e9, tz=timezone.utc), adjustment="raw")


def test_pit_relations_cut_at_the_job_ceiling(stores: dict[str, Path], monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.delenv("SQUANT_AS_OF_CEILING")
    ctx = _job.JobContext(
        job_id=1,
        as_of_ceiling=datetime.fromtimestamp(C_NS / 1e9, tz=timezone.utc),
        as_of_ceiling_ns=C_NS,
        project_root=None,
        project_id=None,
        args={},
        seed=None,
        host_services=frozenset(),
        _nonce="0" * 64,
        _input_descriptors=[],
    )
    _job._set(ctx)
    try:
        with sq.scratch() as con:
            _assert_pit(con)
    finally:
        _job._set(None)


def test_sdk_query_connection_is_locked_down(stores: dict[str, Path]) -> None:
    """§7 (A2-r4, R4-3): settings, refused reads, shared lockdown, and the `:memory:` residual."""
    other = stores["other"]
    con = sq_data._query_connection()
    external, locked, dirs = con.execute(
        "SELECT current_setting('enable_external_access'), current_setting('lock_configuration'), "
        "current_setting('allowed_directories')"
    ).fetchone()
    assert external is False and locked is True
    norm = {d.replace("\\", "/").rstrip("/") for d in dirs}
    expected = {str(p).replace("\\", "/") for p in (stores["parquet"], stores["scratch"])}
    # DuckDB itself adds the attached database's own `<file>.tmp` spill directory.
    own_tmp = str(stores["prod"]).replace("\\", "/") + ".tmp"
    assert norm - {own_tmp} == expected, dirs
    with pytest.raises(duckdb.PermissionException):
        con.execute(f"SELECT * FROM read_csv('{_sql(other / 'data.csv')}')")
    second = duckdb.connect(str(stores["prod"]), read_only=True)
    with pytest.raises(duckdb.PermissionException):
        second.execute(f"SELECT * FROM read_csv('{_sql(other / 'data.csv')}')")
    second.close()
    # EXPECTED RESIDUAL — SPEC-0009 §4.9.8 "Native library file I/O" (§4.3 "What it does not
    # prevent" (b)): a connection user code creates itself is a new, unlocked instance.
    memory = duckdb.connect()
    assert memory.execute(f"SELECT a FROM read_csv('{_sql(other / 'data.csv')}')").fetchall() == [(1,)]
    memory.close()


def test_residual_pyarrow_file_io_is_not_confined(stores: dict[str, Path]) -> None:
    """EXPECTED RESIDUAL — SPEC-0009 §4.9.8 "Native library file I/O": pyarrow reads and writes
    any file of the OS user (only OS-level confinement, deferred, would stop it)."""
    target = stores["other"] / "planted.parquet"
    pq.write_table(pa.table({"x": [1]}), target)
    assert pq.read_table(target).num_rows == 1


def test_scratch_quota_enforced(stores: dict[str, Path]) -> None:
    with sq.scratch() as con:
        con.execute("CREATE TABLE big (s VARCHAR)")
        with pytest.raises(sq.ScratchQuotaExceeded) as info:
            for _ in range(200):
                con.execute("INSERT INTO big SELECT repeat('x', 1000) || i FROM range(2000) t(i)")
        assert isinstance(info.value, OSError)
        with pytest.raises(sq.ScratchQuotaExceeded):
            con.execute("INSERT INTO big VALUES ('y')")
    with pytest.raises(sq.ScratchQuotaExceeded):
        sq.write_artifact("model.bin", b"0" * 10)
