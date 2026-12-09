"""Advisory (known-vulnerability) gate, Rule S6 / SPEC-0009 §4.5.1. CI only, stdlib only.

Applies ``advisory-waivers.toml`` to an ``osv-scanner`` JSON report of ``uv.lock``::

    osv-scanner scan --lockfile python/squant/uv.lock --format json > osv.json
    python -m squant._runtime.advisory_gate --osv-json osv.json --waivers python/squant/advisory-waivers.toml

Every reported advisory fails the gate unless a waiver matches it exactly (``id`` equal to the
advisory id or one of its aliases, ``package`` and exact ``version``). A waiver fails the gate
when it is expired, valid for more than 90 days, malformed, or matches no finding (stale).
Every active waiver is printed. Exit code: 0 pass, 1 fail, 2 usage error.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tomllib
from dataclasses import dataclass
from datetime import date, timedelta
from pathlib import Path
from typing import Any

MAX_WAIVER_DAYS = 90
_REQUIRED = ("id", "package", "version", "reason", "approved_by", "expires")


def normalize(name: str) -> str:
    return re.sub(r"[-_.]+", "-", name).lower()


@dataclass(frozen=True)
class Finding:
    primary: str
    ids: frozenset[str]
    package: str
    version: str

    @property
    def label(self) -> str:
        return f"{self.primary} {self.package}=={self.version}"


@dataclass(frozen=True)
class Waiver:
    id: str
    package: str
    version: str
    reason: str
    approved_by: str
    expires: date
    approved: date | None


def findings_from_osv(report: dict[str, Any]) -> list[Finding]:
    """Flattens an osv-scanner JSON report into (advisory ids, package, version) findings."""
    out: list[Finding] = []
    for result in report.get("results") or []:
        for pkg in result.get("packages") or []:
            meta = pkg.get("package") or {}
            name, version = normalize(str(meta.get("name", "?"))), str(meta.get("version", "?"))
            for vuln in pkg.get("vulnerabilities") or []:
                primary = str(vuln.get("id", "?"))
                ids = {primary} | {str(a) for a in vuln.get("aliases") or []}
                out.append(Finding(primary, frozenset(i for i in ids if i), name, version))
    return out


def load_waivers(path: Path) -> tuple[list[Waiver], list[str]]:
    with path.open("rb") as fh:
        data = tomllib.load(fh)
    waivers: list[Waiver] = []
    errors: list[str] = []
    for i, raw in enumerate(data.get("waiver") or []):
        missing = [k for k in _REQUIRED if not raw.get(k)]
        if missing:
            errors.append(f"waiver #{i + 1}: missing {', '.join(missing)}")
            continue
        expires, approved = raw["expires"], raw.get("approved")
        if not isinstance(expires, date) or (approved is not None and not isinstance(approved, date)):
            errors.append(f"waiver #{i + 1}: expires/approved must be TOML dates")
            continue
        waivers.append(
            Waiver(
                id=str(raw["id"]),
                package=normalize(str(raw["package"])),
                version=str(raw["version"]),
                reason=str(raw["reason"]),
                approved_by=str(raw["approved_by"]),
                expires=expires,
                approved=approved,
            )
        )
    return waivers, errors


def evaluate(findings: list[Finding], waivers: list[Waiver], today: date) -> tuple[bool, list[str]]:
    lines: list[str] = []
    ok = True
    usable: list[Waiver] = []
    for w in waivers:
        horizon = (w.approved or today) + timedelta(days=MAX_WAIVER_DAYS)
        if w.expires < today:
            ok = False
            lines.append(f"EXPIRED waiver {w.id} {w.package}=={w.version} (expired {w.expires})")
        elif w.expires > horizon:
            ok = False
            lines.append(f"INVALID waiver {w.id} {w.package}=={w.version}: expires more than {MAX_WAIVER_DAYS} days after approval")
        else:
            usable.append(w)
    used: set[Waiver] = set()
    for f in findings:
        match = next((w for w in usable if w.id in f.ids and w.package == f.package and w.version == f.version), None)
        if match is None:
            ok = False
            lines.append(f"ADVISORY {f.label} has no valid waiver")
        else:
            used.add(match)
            lines.append(f"waived   {f.label} until {match.expires} ({match.reason}; approved by {match.approved_by})")
    for w in usable:
        if w not in used:
            ok = False
            lines.append(f"STALE waiver {w.id} {w.package}=={w.version} matches no finding")
    return ok, lines


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--osv-json", required=True, type=Path)
    parser.add_argument("--waivers", required=True, type=Path)
    parser.add_argument("--today", type=date.fromisoformat, default=date.today())
    args = parser.parse_args(argv)
    try:
        report = json.loads(args.osv_json.read_text(encoding="utf-8") or "{}")
        waivers, errors = load_waivers(args.waivers)
    except (OSError, ValueError, tomllib.TOMLDecodeError) as exc:
        print(f"advisory_gate: {exc}", file=sys.stderr)
        return 2
    ok, lines = evaluate(findings_from_osv(report), waivers, args.today)
    for line in errors + lines:
        print(f"advisory_gate: {line}")
    ok = ok and not errors
    print("advisory_gate: OK" if ok else "advisory_gate: FAILED")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
