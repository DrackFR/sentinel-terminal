"""Advisory gate: waivers must match exactly and be unexpired (§4.5.1)."""

from __future__ import annotations

import json
from pathlib import Path

from squant._runtime import advisory_gate

REPORT = {
    "results": [
        {
            "source": {"path": "python/squant/uv.lock", "type": "lockfile"},
            "packages": [
                {
                    "package": {"name": "Example_Pkg", "version": "1.2.3", "ecosystem": "PyPI"},
                    "vulnerabilities": [{"id": "GHSA-aaaa-bbbb-cccc", "aliases": ["CVE-2026-0001"]}],
                }
            ],
        }
    ]
}

WAIVER = """
[[waiver]]
id = "CVE-2026-0001"
package = "example-pkg"
version = "1.2.3"
reason = "code path unreachable: terminals disabled"
approved_by = "Tech Lead"
approved = 2026-12-01
expires = {expires}
"""


def gate(tmp_path: Path, report: dict, waivers: str, today: str = "2026-12-09") -> int:
    osv = tmp_path / "osv.json"
    osv.write_text(json.dumps(report), encoding="utf-8")
    toml = tmp_path / "waivers.toml"
    toml.write_text(waivers, encoding="utf-8")
    return advisory_gate.main(["--osv-json", str(osv), "--waivers", str(toml), "--today", today])


def test_clean_report_with_no_waivers_passes(tmp_path: Path) -> None:
    assert gate(tmp_path, {"results": []}, "") == 0


def test_unwaived_advisory_fails(tmp_path: Path) -> None:
    assert gate(tmp_path, REPORT, "") == 1


def test_matching_waiver_passes_and_is_printed(tmp_path: Path, capsys) -> None:
    assert gate(tmp_path, REPORT, WAIVER.format(expires="2027-02-01")) == 0
    assert "waived   GHSA-aaaa-bbbb-cccc example-pkg==1.2.3" in capsys.readouterr().out


def test_expired_waiver_fails(tmp_path: Path) -> None:
    assert gate(tmp_path, REPORT, WAIVER.format(expires="2026-12-08")) == 1


def test_over_long_waiver_fails(tmp_path: Path) -> None:
    assert gate(tmp_path, REPORT, WAIVER.format(expires="2027-06-01")) == 1


def test_stale_or_mismatched_waiver_fails(tmp_path: Path) -> None:
    assert gate(tmp_path, {"results": []}, WAIVER.format(expires="2027-02-01")) == 1
    other_version = WAIVER.format(expires="2027-02-01").replace('"1.2.3"', '"1.2.4"')
    assert gate(tmp_path, REPORT, other_version) == 1


def test_repository_waiver_file_is_valid(tmp_path: Path) -> None:
    repo_waivers = Path(__file__).resolve().parents[1] / "advisory-waivers.toml"
    waivers, errors = advisory_gate.load_waivers(repo_waivers)
    assert errors == []
    assert all(w.expires >= w.approved for w in waivers if w.approved)
