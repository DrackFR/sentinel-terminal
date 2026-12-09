"""Scratch store quota and read-only production access (§4.3, §4.10)."""

from __future__ import annotations

from pathlib import Path

import duckdb
import pytest

import squant as sq


@pytest.fixture
def stores(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    prod = tmp_path / "prod.duckdb"
    with duckdb.connect(str(prod)) as con:
        con.execute("CREATE TABLE quotes AS SELECT 1 AS id, 10.5 AS px")
    scratch = tmp_path / "scratch" / "alpha"
    monkeypatch.setenv("SENTINEL_READONLY_DUCKDB", str(prod))
    monkeypatch.setenv("SENTINEL_SCRATCH_DIR", str(scratch))
    monkeypatch.setenv("SQUANT_SCRATCH_QUOTA_BYTES", str(1024 * 1024))
    return prod


def test_production_is_read_only(stores: Path) -> None:
    with sq.readonly_connection() as con:
        assert con.execute("SELECT px FROM quotes").fetchall() == [(10.5,)]
        with pytest.raises(duckdb.Error, match="read-only"):
            con.execute("INSERT INTO quotes VALUES (2, 11.0)")
        with pytest.raises(duckdb.Error, match="read-only"):
            con.execute("UPDATE quotes SET px = 0")


def test_scratch_writes_succeed_but_prod_attach_is_read_only(stores: Path) -> None:
    with sq.scratch() as con:
        con.execute("CREATE TABLE feat AS SELECT id, px * 2 AS px2 FROM prod.quotes")
        assert con.execute("SELECT px2 FROM feat").fetchall() == [(21.0,)]
        with pytest.raises(duckdb.Error, match="read-only"):
            con.execute("INSERT INTO prod.quotes VALUES (3, 1.0)")


def test_scratch_quota_enforced(stores: Path) -> None:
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
