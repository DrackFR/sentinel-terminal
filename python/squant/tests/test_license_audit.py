"""Licence gate over synthetic environments (stdlib-only audit script)."""

from __future__ import annotations

from pathlib import Path

from squant._runtime import license_audit

GPL_TEXT = "GNU GENERAL PUBLIC LICENSE\n   Version 3, 29 June 2007\n"


def make_dist(site: Path, name: str, *, expression=None, classifiers=(), license_file=None) -> None:
    info = site / f"{name}-1.0.dist-info"
    info.mkdir(parents=True)
    lines = ["Metadata-Version: 2.4", f"Name: {name}", "Version: 1.0"]
    if expression:
        lines.append(f"License-Expression: {expression}")
    lines += [f"Classifier: {c}" for c in classifiers]
    (info / "METADATA").write_text("\n".join(lines) + "\n", encoding="utf-8")
    records = [f"{name}-1.0.dist-info/METADATA,,"]
    if license_file is not None:
        (info / "licenses").mkdir()
        (info / "licenses" / "LICENSE").write_text(license_file, encoding="utf-8")
        records.append(f"{name}-1.0.dist-info/licenses/LICENSE,,")
    (info / "RECORD").write_text("\n".join(records) + "\n", encoding="utf-8")


def env(tmp_path: Path) -> tuple[Path, Path]:
    root = tmp_path / "env"
    site = root / "Lib" / "site-packages"
    site.mkdir(parents=True)
    return root, site


def allowlist(tmp_path: Path, body: str = "[bundled_notices]\n") -> dict:
    path = tmp_path / "allow.toml"
    path.write_text(body, encoding="utf-8")
    return license_audit.load_allowlist(path)


def test_permissive_env_passes(tmp_path: Path) -> None:
    root, site = env(tmp_path)
    make_dist(site, "okpkg", expression="MIT")
    make_dist(site, "dual", expression="MIT OR GPL-3.0-only")
    make_dist(site, "classic", classifiers=["License :: OSI Approved :: BSD License"])
    report = license_audit.audit(root, allowlist(tmp_path))
    assert report["violations"] == []
    assert report["packages"] == 3


def test_gpl_declared_is_a_violation(tmp_path: Path) -> None:
    root, site = env(tmp_path)
    make_dist(site, "gplpkg", expression="GPL-3.0-only")
    make_dist(site, "lgplpkg", classifiers=["License :: OSI Approved :: GNU Lesser General Public License v3 (LGPLv3)"])
    make_dist(site, "agpl", expression="AGPL-3.0-or-later")
    # A bundled-notice acceptance can never waive a declared copyleft licence.
    report = license_audit.audit(root, allowlist(tmp_path, "[bundled_notices]\ngplpkg = 'nope'\n"))
    assert sorted(v["package"] for v in report["violations"]) == ["agpl", "gplpkg", "lgplpkg"]


def test_bundled_notice_needs_explicit_acceptance(tmp_path: Path) -> None:
    root, site = env(tmp_path)
    make_dist(site, "bundler", expression="BSD-3-Clause", license_file=GPL_TEXT)
    report = license_audit.audit(root, allowlist(tmp_path))
    assert [v["package"] for v in report["violations"]] == ["bundler"]
    report = license_audit.audit(root, allowlist(tmp_path, "[bundled_notices]\nbundler = 'runtime exception'\n"))
    assert report["violations"] == []
    assert report["accepted"][0]["package"] == "bundler"


def test_cli_exit_codes(tmp_path: Path, capsys) -> None:
    root, site = env(tmp_path)
    make_dist(site, "gplpkg", expression="GPL-2.0-only")
    allow = tmp_path / "allow.toml"
    allow.write_text("[bundled_notices]\n", encoding="utf-8")
    assert license_audit.main(["--env", str(root), "--allowlist", str(allow), "--json"]) == 1
    assert '"gplpkg"' in capsys.readouterr().out
    assert license_audit.main(["--env", str(tmp_path / "missing"), "--allowlist", str(allow)]) == 2
