#!/usr/bin/env python3
"""Licence gate for the npm and Python dependency trees (SPEC-0028 §4.10).

`cargo deny` covers the Rust tree; this gate covers what it cannot see:

* npm: every `packages` entry of `apps/desktop/package-lock.json` (lockfileVersion 3)
  must declare an SPDX licence expression that passes `tools/license_policy.toml`.
* Python: for each `python/*/uv.lock`, the environment created with `uv sync --frozen`
  is scanned (`*.dist-info/METADATA`); with no lock it prints `PYTHON_SKIPPED_NO_LOCK`.

The policy `allow` list must be a superset of `deny.toml` `[licenses].allow`. A package
outside the allow list passes only through an `[[exception]]` matching `name@version`.

Prints `LICENSE_GATE_OK npm=<n> python=<m|skipped>` on success; otherwise one line per
offending package and exit code 1. Standard library only (Python 3.12).
"""

from __future__ import annotations

import json
import pathlib
import re
import sys
import tomllib
from email.parser import Parser
from typing import Iterable

ROOT = pathlib.Path(__file__).resolve().parents[1]

# Trove classifier -> SPDX id (fixed table, §4.10).
CLASSIFIER_SPDX = {
    "MIT License": "MIT",
    "Apache Software License": "Apache-2.0",
    "BSD License": "BSD-3-Clause",
    "ISC License (ISCL)": "ISC",
    "Python Software Foundation License": "PSF-2.0",
    "zlib/libpng License": "Zlib",
    "Boost Software License 1.0 (BSL-1.0)": "BSL-1.0",
    "MIT No Attribution License (MIT-0)": "MIT-0",
    "The Unlicense (Unlicense)": "Unlicense",
    "Mozilla Public License 2.0 (MPL 2.0)": "MPL-2.0",
    "GNU General Public License v3 (GPLv3)": "GPL-3.0-only",
    "GNU General Public License v2 (GPLv2)": "GPL-2.0-only",
    "GNU Lesser General Public License v3 (LGPLv3)": "LGPL-3.0-only",
    "GNU Affero General Public License v3": "AGPL-3.0-only",
}

SPDX_ID = re.compile(r"^[A-Za-z0-9][A-Za-z0-9.+-]*$")
TOKEN = re.compile(r"\s*(\(|\)|[A-Za-z0-9][A-Za-z0-9.+:-]*)")


class SpdxError(ValueError):
    """The expression does not parse."""


def tokenize(expr: str) -> list[str]:
    tokens: list[str] = []
    pos = 0
    expr = expr.strip()
    while pos < len(expr):
        m = TOKEN.match(expr, pos)
        if not m:
            raise SpdxError(f"bad character at {pos}")
        tokens.append(m.group(1))
        pos = m.end()
        while pos < len(expr) and expr[pos].isspace():
            pos += 1
    if not tokens:
        raise SpdxError("empty expression")
    return tokens


def spdx_passes(expr: str, allow: set[str]) -> bool:
    """Evaluates an SPDX expression: OR passes if any branch passes, AND needs all,
    parentheses are honoured, `X WITH Y` passes only if the exact pair is allowed.
    Raises `SpdxError` when the expression does not parse."""
    tokens = tokenize(expr)
    pos = 0

    def peek() -> str | None:
        return tokens[pos] if pos < len(tokens) else None

    def take() -> str:
        nonlocal pos
        if pos >= len(tokens):
            raise SpdxError("unexpected end")
        tok = tokens[pos]
        pos += 1
        return tok

    def atom() -> bool:
        tok = take()
        if tok == "(":
            value = or_expr()
            if take() != ")":
                raise SpdxError("missing )")
            return value
        if tok.upper() in ("AND", "OR", "WITH", ")") or not SPDX_ID.match(tok):
            raise SpdxError(f"unexpected {tok!r}")
        nxt = peek()
        if nxt is not None and nxt.upper() == "WITH":
            take()
            exc = take()
            if not SPDX_ID.match(exc) or exc.upper() in ("AND", "OR", "WITH"):
                raise SpdxError(f"bad exception {exc!r}")
            return f"{tok} WITH {exc}" in allow
        return tok in allow

    def and_expr() -> bool:
        value = atom()
        while (nxt := peek()) is not None and nxt.upper() == "AND":
            take()
            value = atom() and value
        return value

    def or_expr() -> bool:
        value = and_expr()
        while (nxt := peek()) is not None and nxt.upper() == "OR":
            take()
            value = and_expr() or value
        return value

    result = or_expr()
    if pos != len(tokens):
        raise SpdxError(f"trailing {tokens[pos]!r}")
    return result


class Policy:
    def __init__(self, text: str):
        data = tomllib.loads(text)
        self.allow: set[str] = set(data.get("allow", []))
        self.exceptions: list[dict] = data.get("exception", [])

    def excepted(self, ecosystem: str, name: str, version: str) -> bool:
        return any(
            e.get("ecosystem") == ecosystem and e.get("package") == name and e.get("version") == version
            for e in self.exceptions
        )


def deny_superset_problems(policy: Policy, deny_text: str) -> list[str]:
    deny_allow = tomllib.loads(deny_text).get("licenses", {}).get("allow", [])
    return [f"policy: allow is missing deny.toml licence {lic}" for lic in deny_allow if lic not in policy.allow]


def check_licence(policy: Policy, ecosystem: str, name: str, version: str, licence: str | None) -> str | None:
    """None when the package passes, else the offending line."""
    if policy.excepted(ecosystem, name, version):
        return None
    if not licence or not isinstance(licence, str):
        return f"{ecosystem}: {name}@{version}: missing licence"
    if licence.startswith("SEE LICENSE IN") or licence.upper() == "UNLICENSED":
        return f"{ecosystem}: {name}@{version}: licence {licence!r} is not an SPDX expression"
    try:
        ok = spdx_passes(licence, policy.allow)
    except SpdxError as e:
        return f"{ecosystem}: {name}@{version}: unparsable licence {licence!r} ({e})"
    return None if ok else f"{ecosystem}: {name}@{version}: licence {licence!r} is not allowed"


def npm_problems(policy: Policy, lock: dict) -> tuple[int, list[str]]:
    if lock.get("lockfileVersion") != 3:
        return 0, [f"npm: lockfileVersion {lock.get('lockfileVersion')!r} is not 3"]
    problems: list[str] = []
    count = 0
    for key, entry in sorted(lock.get("packages", {}).items()):
        if key == "":
            continue
        count += 1
        name = entry.get("name") or key.rsplit("node_modules/", 1)[-1]
        problem = check_licence(policy, "npm", name, str(entry.get("version", "")), entry.get("license"))
        if problem:
            problems.append(problem)
    return count, problems


def metadata_licence(metadata: str) -> str | None:
    """`License-Expression`, else a valid SPDX `License`, else a mapped classifier."""
    msg = Parser().parsestr(metadata, headersonly=True)
    expr = msg.get("License-Expression")
    if expr:
        return expr.strip()
    lic = (msg.get("License") or "").strip()
    if lic and SPDX_ID.match(lic):
        return lic
    mapped = []
    for classifier in msg.get_all("Classifier") or []:
        prefix = "License :: OSI Approved :: "
        if classifier.startswith(prefix):
            spdx = CLASSIFIER_SPDX.get(classifier[len(prefix):].strip())
            if spdx:
                mapped.append(spdx)
    if mapped:
        return " OR ".join(dict.fromkeys(mapped)) if len(mapped) > 1 else mapped[0]
    return None


def has_licence_file(names: Iterable[str]) -> bool:
    return any(n.startswith("licenses/") or n.split("/")[-1].upper().startswith(("LICENSE", "LICENCE", "COPYING")) for n in names)


def dist_info_problem(policy: Policy, metadata: str, files: Iterable[str]) -> str | None:
    msg = Parser().parsestr(metadata, headersonly=True)
    name = msg.get("Name", "?")
    version = msg.get("Version", "?")
    problem = check_licence(policy, "python", name, version, metadata_licence(metadata))
    if problem:
        return problem
    if not policy.excepted("python", name, version) and not has_licence_file(files):
        return f"python: {name}@{version}: no licence file in the dist-info"
    return None


def python_problems(policy: Policy, root: pathlib.Path) -> tuple[int | None, list[str]]:
    locks = sorted(root.glob("python/*/uv.lock"))
    if not locks:
        return None, []
    problems: list[str] = []
    count = 0
    for lock in locks:
        dist_infos = sorted(lock.parent.glob(".venv/**/site-packages/*.dist-info"))
        if not dist_infos:
            problems.append(f"python: {lock.parent.name}: no environment (run `uv sync --frozen` first)")
        for d in dist_infos:
            meta = d / "METADATA"
            if not meta.is_file():
                continue
            count += 1
            files = [p.relative_to(d).as_posix() for p in d.rglob("*") if p.is_file()]
            problem = dist_info_problem(policy, meta.read_text(encoding="utf-8", errors="replace"), files)
            if problem:
                problems.append(problem)
    return count, problems


def main(root: pathlib.Path = ROOT) -> int:
    policy = Policy((root / "tools/license_policy.toml").read_text(encoding="utf-8"))
    problems = deny_superset_problems(policy, (root / "deny.toml").read_text(encoding="utf-8"))
    lock = json.loads((root / "apps/desktop/package-lock.json").read_text(encoding="utf-8"))
    npm_count, npm_bad = npm_problems(policy, lock)
    problems += npm_bad
    py_count, py_bad = python_problems(policy, root)
    problems += py_bad
    if py_count is None:
        print("PYTHON_SKIPPED_NO_LOCK")
    if problems:
        for line in problems:
            print(line)
        return 1
    print(f"LICENSE_GATE_OK npm={npm_count} python={'skipped' if py_count is None else py_count}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
