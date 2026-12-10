"""Licence gate (Rule S6): no GPL/AGPL/LGPL package may ship in a SQuant environment.

Standard library only, so the host can run it with any environment's interpreter as a plain
script (``python -I license_audit.py``) or as ``python -m squant._runtime.license_audit``::

    python -m squant._runtime.license_audit --env <venv> --allowlist license-allowlist.toml [--json]

For every installed distribution it inspects, in order: the ``License-Expression`` (SPDX,
``OR`` alternatives honoured), licence trove classifiers, the free-text ``License`` field, and
the licence files / bundled-library notices shipped in the ``.dist-info`` directory. A
package is a violation when its declared licence is copyleft without a permissive
alternative, or when a shipped notice contains GNU GPL/LGPL/AGPL text that the allowlist does
not explicitly accept for that package. Exit code: 0 clean, 1 violations, 2 usage error.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
import tomllib
from importlib import metadata
from pathlib import Path
from typing import Any

_COPYLEFT_SPDX = re.compile(r"^(A?GPL|LGPL)-", re.IGNORECASE)
_COPYLEFT_TEXT = re.compile(
    r"\b(A?GPL|LGPL)(v?\d|-\d|\b)|GNU (AFFERO |LESSER |LIBRARY )?GENERAL PUBLIC LICEN[CS]E",
    re.IGNORECASE,
)
_NOTICE_HEADERS = re.compile(
    r"GNU (AFFERO |LESSER |LIBRARY )?GENERAL PUBLIC LICEN[CS]E\s+Version", re.IGNORECASE
)
_PERMISSIVE_CLASSIFIER = re.compile(
    r"MIT|BSD|Apache|ISC|zlib|Python Software Foundation|PSF|Mozilla|Public Domain|Unlicense|"
    r"Boost|CC0|Historical Permission",
    re.IGNORECASE,
)


def normalize(name: str) -> str:
    return re.sub(r"[-_.]+", "-", name).lower()


def site_packages(env: Path) -> list[Path]:
    candidates = [env / "Lib" / "site-packages", *sorted((env / "lib").glob("python*/site-packages"))]
    return [p for p in candidates if p.is_dir()]


def _spdx_copyleft(expression: str) -> bool:
    """True when every top-level ``OR`` alternative contains a copyleft licence."""
    alternatives = re.split(r"\s+OR\s+", expression.strip().strip("()"), flags=re.IGNORECASE)
    def copyleft(alt: str) -> bool:
        tokens = re.findall(r"[A-Za-z0-9.+\-]+", alt)
        return any(_COPYLEFT_SPDX.match(t) for t in tokens if t.upper() not in ("AND", "WITH"))
    return all(copyleft(a) for a in alternatives)


def declared_license(dist: metadata.Distribution) -> tuple[str, bool]:
    """Returns ``(description, is_copyleft)`` from the distribution metadata."""
    meta = dist.metadata
    expression = meta.get("License-Expression")
    if expression:
        return expression, _spdx_copyleft(expression)
    classifiers = [c for c in meta.get_all("Classifier") or [] if c.startswith("License ::")]
    if classifiers:
        copyleft = [c for c in classifiers if _COPYLEFT_TEXT.search(c)]
        permissive = [c for c in classifiers if not _COPYLEFT_TEXT.search(c) and _PERMISSIVE_CLASSIFIER.search(c)]
        text = "; ".join(c.split("::")[-1].strip() for c in classifiers)
        return text, bool(copyleft) and not permissive
    field = (meta.get("License") or "").strip()
    if field:
        first = field.splitlines()[0][:120]
        # A short identifier ("GPL-3.0", "LGPLv3") is a declaration; long texts are scanned
        # only for GNU licence headers (permissive texts often *mention* the GPL).
        if len(field) <= 120:
            return first, bool(_COPYLEFT_TEXT.search(field)) and " or " not in field.lower()
        return first, bool(_NOTICE_HEADERS.search(field))
    return "UNKNOWN", False


def bundled_notices(dist: metadata.Distribution) -> list[str]:
    """Relative paths of shipped licence/notice files containing GNU licence text."""
    hits = []
    for file in dist.files or []:
        rel = str(file).replace("\\", "/")
        name = rel.rsplit("/", 1)[-1].upper()
        looks_like_notice = any(k in name for k in ("LICEN", "COPYING", "NOTICE"))
        if not looks_like_notice and "/licenses/" not in rel.lower():
            continue
        try:
            text = Path(dist.locate_file(file)).read_text("utf-8", errors="replace")
        except OSError:
            continue
        if _NOTICE_HEADERS.search(text):
            hits.append(rel)
    return hits


def load_allowlist(path: Path) -> dict[str, Any]:
    with path.open("rb") as fh:
        data = tomllib.load(fh)
    notices = {normalize(k): str(v) for k, v in (data.get("bundled_notices") or {}).items()}
    return {"bundled_notices": notices}


def audit(env: Path, allowlist: dict[str, Any]) -> dict[str, Any]:
    paths = site_packages(env)
    if not paths:
        raise FileNotFoundError(f"no site-packages under {env}")
    violations: list[dict[str, str]] = []
    accepted: list[dict[str, str]] = []
    seen: set[str] = set()
    for dist in metadata.distributions(path=[str(p) for p in paths]):
        name = dist.metadata.get("Name") or "?"
        key = normalize(name)
        if key in seen:
            continue
        seen.add(key)
        description, copyleft = declared_license(dist)
        if copyleft:
            violations.append({"package": name, "license": description, "source": "declared"})
            continue
        notices = bundled_notices(dist)
        if notices:
            reason = allowlist["bundled_notices"].get(key)
            entry = {"package": name, "license": f"GNU licence text in {', '.join(notices)}", "source": "bundled-notice"}
            if reason:
                accepted.append({**entry, "reason": reason})
            else:
                violations.append(entry)
    return {
        "env": str(env),
        "packages": len(seen),
        "violations": sorted(violations, key=lambda v: v["package"].lower()),
        "accepted": sorted(accepted, key=lambda v: v["package"].lower()),
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--env", required=True, type=Path)
    parser.add_argument("--allowlist", required=True, type=Path)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)
    try:
        report = audit(args.env, load_allowlist(args.allowlist))
    except (OSError, tomllib.TOMLDecodeError) as exc:
        print(f"license_audit: {exc}", file=sys.stderr)
        return 2
    if args.json:
        print(json.dumps(report, indent=2))
    else:
        print(f"license_audit: {report['packages']} packages in {report['env']}")
        for item in report["accepted"]:
            print(f"  accepted  {item['package']}: {item['license']} ({item['reason']})")
        for item in report["violations"]:
            print(f"  VIOLATION {item['package']}: {item['license']} [{item['source']}]")
        print("license_audit: OK" if not report["violations"] else "license_audit: FAILED")
    return 1 if report["violations"] else 0


if __name__ == "__main__":
    sys.exit(main())
