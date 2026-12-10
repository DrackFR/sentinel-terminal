"""Advisory gate (SPEC-0009 §4.5.1 A2-r2/A2-r3): waivers match exactly, are dated and bounded."""

from __future__ import annotations

import subprocess
from pathlib import Path

import pytest

from squant._runtime import advisory_gate

FIXTURES = Path(__file__).resolve().parent / "fixtures" / "advisory"
FINDINGS = FIXTURES / "osv-findings.json"
CLEAN = FIXTURES / "osv-clean.json"
BOTH = (FIXTURES / "waivers-both.toml").read_text(encoding="utf-8")
TODAY = "2026-12-09"


def gate(tmp_path: Path, report: Path, waivers: str, today: str = TODAY) -> int:
    toml = tmp_path / "waivers.toml"
    toml.write_text(waivers, encoding="utf-8")
    return advisory_gate.main(["--osv-json", str(report), "--waivers", str(toml), "--today", today])


def edit(text: str, old: str, new: str, count: int = 1) -> str:
    assert old in text
    return text.replace(old, new, count)


def test_clean_report_with_no_waivers_passes(tmp_path: Path) -> None:
    assert gate(tmp_path, CLEAN, "") == 0


def test_unwaived_findings_fail_for_both_ecosystems(tmp_path: Path, capsys) -> None:
    assert gate(tmp_path, FINDINGS, "") == 1
    out = capsys.readouterr().out
    assert "UNWAIVED GHSA-aaaa-bbbb-cccc PyPI:example-pkg==1.2.3" in out
    assert "UNWAIVED GHSA-dddd-eeee-ffff npm:Left_Pad==1.0.0" in out


def test_matching_waivers_pass_by_alias_and_print_days_left(tmp_path: Path, capsys) -> None:
    assert gate(tmp_path, FINDINGS, BOTH) == 0
    out = capsys.readouterr().out
    assert "waived   GHSA-aaaa-bbbb-cccc PyPI:example-pkg==1.2.3 by CVE-2026-0001" in out
    assert "ACTIVE   waiver CVE-2026-0001 PyPI:example-pkg==1.2.3: 54 days left" in out
    assert "advisory_gate: OK" in out


def test_pypi_names_are_normalised_npm_names_are_exact(tmp_path: Path) -> None:
    pypi = edit(BOTH, 'package = "example-pkg"', 'package = "EXAMPLE.pkg"')
    assert gate(tmp_path, FINDINGS, pypi) == 0
    npm = edit(BOTH, 'package = "Left_Pad"', 'package = "left-pad"')
    assert gate(tmp_path, FINDINGS, npm) == 1


def test_ecosystem_and_version_must_match(tmp_path: Path) -> None:
    assert gate(tmp_path, FINDINGS, edit(BOTH, 'ecosystem = "PyPI"', 'ecosystem = "npm"')) == 1
    assert gate(tmp_path, FINDINGS, edit(BOTH, 'version = "1.2.3"', 'version = "1.2.4"')) == 1


def test_expired_waiver_leaves_the_finding_unwaived(tmp_path: Path, capsys) -> None:
    assert gate(tmp_path, FINDINGS, BOTH, today="2027-02-02") == 1
    assert "UNWAIVED GHSA-aaaa-bbbb-cccc PyPI:example-pkg==1.2.3 (waiver expired 2027-02-01)" in capsys.readouterr().out


@pytest.mark.parametrize(
    ("old", "new", "why"),
    [
        ('approved_on = 2026-12-01\nexpires = 2027-02-01', 'approved_on = 2026-12-01\nexpires = 2026-11-30', "before approved_on"),
        ('approved_on = 2026-12-01\nexpires = 2027-02-01', 'approved_on = 2026-12-01\nexpires = 2027-03-02', "more than 90 days"),
        ('approved_on = 2026-12-01\nexpires = 2027-02-01', 'approved_on = 2026-12-10\nexpires = 2027-02-01', "after today"),
        ('approved_on = 2026-12-01\n', '', "missing approved_on"),
        ('ecosystem = "PyPI"\n', '', "missing ecosystem"),
        ('ecosystem = "PyPI"', 'ecosystem = "pypi"', "ecosystem must be one of"),
    ],
)
def test_malformed_waivers_fail_the_gate(tmp_path: Path, capsys, old: str, new: str, why: str) -> None:
    assert gate(tmp_path, FINDINGS, edit(BOTH, old, new)) == 1
    out = capsys.readouterr().out
    assert "MALFORMED waiver #1" in out and why in out


def test_unused_waiver_is_a_warning_not_a_failure(tmp_path: Path, capsys) -> None:
    assert gate(tmp_path, CLEAN, BOTH) == 0
    out = capsys.readouterr().out
    assert "WARNING  unused waiver CVE-2026-0001" in out and "advisory_gate: OK" in out


def _fake_scanner(monkeypatch, version: str, scan_rc: int, scan_stdout: str) -> list[list[str]]:
    calls: list[list[str]] = []

    def fake_run(cmd, **_kwargs):
        calls.append(list(cmd))
        if cmd[1:] == ["--version"]:
            return subprocess.CompletedProcess(cmd, 0, f"osv-scanner version: {version}\ncommit: x\n", "")
        return subprocess.CompletedProcess(cmd, scan_rc, scan_stdout, "scanner stderr")

    monkeypatch.setattr(advisory_gate.subprocess, "run", fake_run)
    return calls


def scan(tmp_path: Path, waivers: str, *inputs: str) -> int:
    toml = tmp_path / "waivers.toml"
    toml.write_text(waivers, encoding="utf-8")
    return advisory_gate.main(["--waivers", str(toml), "--today", TODAY, "--scan", *inputs])


def test_scan_runs_the_pinned_scanner_with_one_lockfile_flag_per_input(tmp_path: Path, monkeypatch) -> None:
    calls = _fake_scanner(monkeypatch, "2.7.1", 1, FINDINGS.read_text(encoding="utf-8"))
    assert scan(tmp_path, BOTH, "a/uv.lock", "b/package-lock.json") == 0
    assert calls[0] == ["osv-scanner", "--version"]
    assert calls[1] == ["osv-scanner", "scan", "source", "--format", "json", "-L", "a/uv.lock", "-L", "b/package-lock.json"]


def test_scan_refuses_another_scanner_version(tmp_path: Path, monkeypatch, capsys) -> None:
    calls = _fake_scanner(monkeypatch, "2.7.0", 0, CLEAN.read_text(encoding="utf-8"))
    assert scan(tmp_path, "", "uv.lock") == 1
    assert len(calls) == 1
    assert "requires exactly 2.7.1" in capsys.readouterr().out


@pytest.mark.parametrize("rc", [127, 128, 2])
def test_scanner_errors_fail_the_gate(tmp_path: Path, monkeypatch, rc: int) -> None:
    _fake_scanner(monkeypatch, "2.7.1", rc, "")
    assert scan(tmp_path, "", "uv.lock") == 1


def test_scan_with_no_findings_passes(tmp_path: Path, monkeypatch) -> None:
    _fake_scanner(monkeypatch, "2.7.1", 0, CLEAN.read_text(encoding="utf-8"))
    assert scan(tmp_path, "", "uv.lock") == 0


def test_repository_waiver_file_is_valid() -> None:
    repo_waivers = Path(__file__).resolve().parents[1] / "advisory-waivers.toml"
    from datetime import date

    waivers, errors = advisory_gate.load_waivers(repo_waivers, date.fromisoformat(TODAY))
    assert errors == []
    assert all(w.approved_on <= w.expires for w in waivers)
