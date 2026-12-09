"""Advisory (known-vulnerability) gate, Rule S6 / SPEC-0009 §4.5.1. CI and developers only;
stdlib only; never run inside a sandboxed worker.

Two entry points, the same rules::

    # run the pinned scanner (its version must be exactly 2.7.1)
    python -m squant._runtime.advisory_gate --waivers python/squant/advisory-waivers.toml \\
        --scan python/squant/uv.lock [--osv-scanner <path>]
    # judge saved scanner output (the CI step and the tests)
    osv-scanner scan source --format json -L python/squant/uv.lock > osv.json
    python -m squant._runtime.advisory_gate --waivers python/squant/advisory-waivers.toml --osv-json osv.json

Algorithm (§4.5.1):

1. ``--scan``: ``osv-scanner --version`` must report 2.7.1; then ``osv-scanner scan source
   --format json -L <input>...``. Exit 0/1 → parse stdout; any other exit code (128 included)
   fails the gate.
2. Every reported vulnerability is a finding ``(ids, ecosystem, package, version)``; ``ids`` is
   the OSV id plus its aliases. PyPI names are normalised per PEP 503, npm names compared exactly.
3. A waiver needs ``id``, ``ecosystem``, ``package``, ``version``, ``reason``, ``approved_by``,
   ``approved_on`` and ``expires``. It is malformed (gate fails) when a field is missing,
   ``expires < approved_on``, ``expires - approved_on > 90 days`` or ``approved_on`` is after
   today (UTC; ``--today`` overrides).
4. A finding is waived iff some waiver has ``id`` in its ids, the same ecosystem, package and
   version, and ``approved_on <= today <= expires``. Otherwise (an expired match included) it is
   unwaived.
5. Unwaived findings, active waivers (with days left) and unused waivers (warning only) are
   printed. Exit 0 iff no unwaived finding and no malformed waiver; else 1 (2: usage error).
"""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
import tomllib
from dataclasses import dataclass
from datetime import UTC, date, datetime, timedelta
from pathlib import Path
from typing import Any

SCANNER_VERSION = "2.7.1"
MAX_WAIVER_DAYS = 90
ECOSYSTEMS = ("PyPI", "npm")
_REQUIRED = ("id", "ecosystem", "package", "version", "reason", "approved_by", "approved_on", "expires")


class GateError(Exception):
    """The gate cannot judge (scanner missing, wrong version, failed run, unreadable input)."""


def normalize(ecosystem: str, name: str) -> str:
    return re.sub(r"[-_.]+", "-", name).lower() if ecosystem == "PyPI" else name


@dataclass(frozen=True)
class Finding:
    primary: str
    ids: frozenset[str]
    ecosystem: str
    package: str
    version: str

    @property
    def label(self) -> str:
        return f"{self.primary} {self.ecosystem}:{self.package}=={self.version}"


@dataclass(frozen=True)
class Waiver:
    id: str
    ecosystem: str
    package: str
    version: str
    reason: str
    approved_by: str
    approved_on: date
    expires: date

    @property
    def label(self) -> str:
        return f"{self.id} {self.ecosystem}:{self.package}=={self.version}"


def findings_from_osv(report: dict[str, Any]) -> list[Finding]:
    """Flattens an osv-scanner JSON report into findings."""
    out: list[Finding] = []
    for result in report.get("results") or []:
        for pkg in result.get("packages") or []:
            meta = pkg.get("package") or {}
            ecosystem = str(meta.get("ecosystem", "?"))
            name = normalize(ecosystem, str(meta.get("name", "?")))
            version = str(meta.get("version", "?"))
            for vuln in pkg.get("vulnerabilities") or []:
                primary = str(vuln.get("id", "?"))
                ids = {primary} | {str(a) for a in vuln.get("aliases") or []}
                out.append(Finding(primary, frozenset(i for i in ids if i), ecosystem, name, version))
    return out


def load_waivers(path: Path, today: date) -> tuple[list[Waiver], list[str]]:
    """Parses the waiver file; returns the well-formed waivers and one error per malformed one."""
    with path.open("rb") as fh:
        data = tomllib.load(fh)
    waivers: list[Waiver] = []
    errors: list[str] = []
    for i, raw in enumerate(data.get("waiver") or []):
        where = f"waiver #{i + 1} ({raw.get('id', '?')})"
        missing = [k for k in _REQUIRED if raw.get(k) in (None, "")]
        if missing:
            errors.append(f"MALFORMED {where}: missing {', '.join(missing)}")
            continue
        approved_on, expires = raw["approved_on"], raw["expires"]
        if not isinstance(approved_on, date) or not isinstance(expires, date):
            errors.append(f"MALFORMED {where}: approved_on and expires must be TOML dates")
            continue
        if raw["ecosystem"] not in ECOSYSTEMS:
            errors.append(f"MALFORMED {where}: ecosystem must be one of {', '.join(ECOSYSTEMS)}")
            continue
        if expires < approved_on:
            errors.append(f"MALFORMED {where}: expires {expires} is before approved_on {approved_on}")
            continue
        if expires - approved_on > timedelta(days=MAX_WAIVER_DAYS):
            errors.append(f"MALFORMED {where}: valid for more than {MAX_WAIVER_DAYS} days")
            continue
        if approved_on > today:
            errors.append(f"MALFORMED {where}: approved_on {approved_on} is after today {today}")
            continue
        ecosystem = str(raw["ecosystem"])
        waivers.append(
            Waiver(
                id=str(raw["id"]),
                ecosystem=ecosystem,
                package=normalize(ecosystem, str(raw["package"])),
                version=str(raw["version"]),
                reason=str(raw["reason"]),
                approved_by=str(raw["approved_by"]),
                approved_on=approved_on,
                expires=expires,
            )
        )
    return waivers, errors


def evaluate(findings: list[Finding], waivers: list[Waiver], today: date) -> tuple[bool, list[str]]:
    """Applies steps 4-5; returns (no unwaived finding, report lines)."""
    lines: list[str] = []
    ok = True
    used: set[Waiver] = set()
    for f in findings:
        match = next(
            (
                w
                for w in waivers
                if w.id in f.ids
                and w.ecosystem == f.ecosystem
                and w.package == f.package
                and w.version == f.version
                and w.approved_on <= today <= w.expires
            ),
            None,
        )
        if match is None:
            ok = False
            expired = [w for w in waivers if w.id in f.ids and w.expires < today]
            note = f" (waiver expired {expired[0].expires})" if expired else ""
            lines.append(f"UNWAIVED {f.label}{note}")
        else:
            used.add(match)
            lines.append(f"waived   {f.label} by {match.id}")
    for w in waivers:
        if w in used:
            days = (w.expires - today).days
            lines.append(
                f"ACTIVE   waiver {w.label}: {days} days left (expires {w.expires}; "
                f"{w.reason}; approved by {w.approved_by} on {w.approved_on})"
            )
        else:
            lines.append(f"WARNING  unused waiver {w.label} (expires {w.expires})")
    return ok, lines


def scanner_version(scanner: str) -> str:
    try:
        out = subprocess.run([scanner, "--version"], capture_output=True, text=True, timeout=60, check=False)
    except OSError as exc:
        raise GateError(f"cannot run {scanner}: {exc}") from exc
    match = re.search(r"(\d+\.\d+\.\d+)", out.stdout + out.stderr)
    if not match:
        raise GateError(f"{scanner} --version reported no version: {(out.stdout + out.stderr).strip()!r}")
    return match.group(1)


def run_scan(scanner: str, inputs: list[str]) -> dict[str, Any]:
    """Step 1: pinned version check, then one scan over every input."""
    version = scanner_version(scanner)
    if version != SCANNER_VERSION:
        raise GateError(f"osv-scanner {version} found; the gate requires exactly {SCANNER_VERSION}")
    cmd = [scanner, "scan", "source", "--format", "json"]
    for item in inputs:
        cmd += ["-L", item]
    try:
        out = subprocess.run(cmd, capture_output=True, text=True, timeout=1800, check=False)
    except OSError as exc:
        raise GateError(f"cannot run {scanner}: {exc}") from exc
    print(f"advisory_gate: {' '.join(cmd)} -> exit {out.returncode}")
    if out.returncode not in (0, 1):
        raise GateError(f"osv-scanner failed (exit {out.returncode}): {out.stderr.strip()[-2000:]}")
    return parse_report(out.stdout)


def parse_report(text: str) -> dict[str, Any]:
    try:
        report = json.loads(text or "{}")
    except ValueError as exc:
        raise GateError(f"unreadable osv-scanner JSON: {exc}") from exc
    if not isinstance(report, dict):
        raise GateError("osv-scanner JSON is not an object")
    return report


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("--waivers", required=True, type=Path)
    parser.add_argument("--today", type=date.fromisoformat, default=datetime.now(UTC).date())
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--scan", nargs="+", metavar="INPUT", help="lockfiles / *.cdx.json SBOMs to scan")
    source.add_argument("--osv-json", type=Path, help="saved `osv-scanner --format json` output")
    parser.add_argument("--osv-scanner", default="osv-scanner", help="scanner executable (default: PATH)")
    args = parser.parse_args(argv)
    try:
        if args.scan:
            report = run_scan(args.osv_scanner, args.scan)
        else:
            report = parse_report(args.osv_json.read_text(encoding="utf-8"))
        waivers, errors = load_waivers(args.waivers, args.today)
    except GateError as exc:
        print(f"advisory_gate: ERROR {exc}")
        print("advisory_gate: FAILED")
        return 1
    except (OSError, tomllib.TOMLDecodeError) as exc:
        print(f"advisory_gate: ERROR {exc}")
        print("advisory_gate: FAILED")
        return 1
    ok, lines = evaluate(findings_from_osv(report), waivers, args.today)
    for line in errors + lines:
        print(f"advisory_gate: {line}")
    ok = ok and not errors
    print("advisory_gate: OK" if ok else "advisory_gate: FAILED")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
