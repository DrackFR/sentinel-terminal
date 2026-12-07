"""Collectors 3-5: lines of code, static test inventory and dependencies per unit."""

from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any

from .context import TOML_ERRORS, Context, parse_toml

LANGUAGES: dict[str, tuple[str, ...]] = {
    "Rust": (".rs",),
    "TypeScript": (".ts", ".tsx", ".mts", ".cts"),
    "Python": (".py",),
    "TOML": (".toml",),
    "Markdown": (".md",),
    "CSS": (".css",),
}
SUFFIX_LANG = {suffix: lang for lang, suffixes in LANGUAGES.items() for suffix in suffixes}
EXTRA_UNITS = (("apps/desktop/src", "desktop-ui", "app"), ("tools", "tools", "tooling"), ("python", "python", "tooling"))

RUST_TEST_RE = re.compile(r"#\s*\[\s*(?:[A-Za-z_]\w*\s*::\s*)*(?:test|test_case|rstest)\b")
TS_TEST_RE = re.compile(r"(?<![\w$.])(?:it|test)(?:\s*\.\s*\w+)*\s*\(")
PY_TEST_RE = re.compile(r"^\s*(?:async\s+)?def\s+test_\w*\s*\(", re.MULTILINE)
DOC_LINE_RE = re.compile(r"^\s*//[/!]\s?(.*)$")
FENCE_RE = re.compile(r"^(```+|~~~+)\s*([\w,\- ]*)\s*$")
DOCTEST_SKIP = {"ignore", "text", "toml", "json", "sh", "bash", "console", "python", "ts", "js", "sql", "yaml", "md"}


# --------------------------------------------------------------------------- #
# Unit discovery
# --------------------------------------------------------------------------- #


def workspace_members(ctx: Context) -> list[str]:
    manifest = ctx.root / "Cargo.toml"
    if not manifest.is_file():
        return []
    try:
        data = parse_toml(ctx.read_text(manifest))
    except TOML_ERRORS as exc:
        ctx.error("code", f"root Cargo.toml does not parse: {exc}")
        return []
    members = (data.get("workspace") or {}).get("members") or []
    resolved: list[str] = []
    for member in members if isinstance(members, list) else []:
        member = str(member).strip("/")
        if "*" in member:  # simple glob support: crates/*
            base = member.split("*", 1)[0].rstrip("/")
            base_dir = ctx.root / base
            if base_dir.is_dir():
                resolved.extend(
                    f"{base}/{p.name}" for p in sorted(base_dir.iterdir()) if (p / "Cargo.toml").is_file()
                )
        elif (ctx.root / member).is_dir():
            resolved.append(member)
    return resolved


def _package_name(ctx: Context, member: str) -> str:
    manifest = ctx.root / member / "Cargo.toml"
    if manifest.is_file():
        try:
            name = (parse_toml(ctx.read_text(manifest)).get("package") or {}).get("name")
            if isinstance(name, str) and name:
                return name
        except TOML_ERRORS:
            pass
    return member.rstrip("/").split("/")[-1]


def discover_units(ctx: Context) -> list[dict[str, str]]:
    """Workspace members (named after their package) plus the desktop UI, tools and python."""
    units: list[dict[str, str]] = []
    for member in workspace_members(ctx):
        kind = "app" if member.startswith("apps/") else "crate"
        units.append({"unit": _package_name(ctx, member), "path": member, "kind": kind})
    for path, label, kind in EXTRA_UNITS:
        if (ctx.root / path).is_dir() and all(u["path"] != path for u in units):
            units.append({"unit": label, "path": path, "kind": kind})
    return units


# --------------------------------------------------------------------------- #
# Lines of code
# --------------------------------------------------------------------------- #


def count_c_like(text: str, line_comments: bool = True) -> int:
    """Counts lines holding code, excluding blanks, ``//`` and ``/* */`` comments."""
    code_lines, in_block = 0, False
    for raw in text.splitlines():
        line, i, has_code = raw.strip(), 0, False
        while i < len(line):
            if in_block:
                end = line.find("*/", i)
                if end < 0:
                    break
                in_block, i = False, end + 2
                continue
            if line_comments and line.startswith("//", i):
                break
            if line.startswith("/*", i):
                in_block, i = True, i + 2
                continue
            has_code = True
            starts = [p for p in (line.find("/*", i), line.find("//", i) if line_comments else -1) if p >= 0]
            if not starts:
                break
            i = min(starts)
        if has_code:
            code_lines += 1
    return code_lines


def count_hash_comments(text: str) -> int:
    return sum(1 for line in text.splitlines() if line.strip() and not line.strip().startswith("#"))


def count_loc(language: str, text: str) -> int:
    if language in ("Rust", "TypeScript"):
        return count_c_like(text)
    if language == "CSS":
        return count_c_like(text, line_comments=False)
    if language in ("Python", "TOML"):
        return count_hash_comments(text)
    return sum(1 for line in text.splitlines() if line.strip())


def _nested(path: str, units: list[dict[str, str]]) -> set[str]:
    """Paths of other units nested inside ``path`` (e.g. apps/desktop/src inside apps/desktop)."""
    return {u["path"] for u in units if u["path"] != path and u["path"].startswith(path.rstrip("/") + "/")}


def _unit_files(ctx: Context, unit: dict[str, str], units: list[dict[str, str]]) -> list[Path]:
    nested = _nested(unit["path"], units)
    files = []
    for path in ctx.walk(unit["path"]):
        rel = ctx.rel(path)
        if any(rel.startswith(n + "/") for n in nested):
            continue
        files.append(path)
    return files


def collect_code(ctx: Context, units: list[dict[str, str]]) -> dict[str, Any]:
    rows = []
    totals = {lang: 0 for lang in LANGUAGES}
    files_total = 0
    for unit in units:
        by_lang = {lang: 0 for lang in LANGUAGES}
        files_by_lang = {lang: 0 for lang in LANGUAGES}
        for path in _unit_files(ctx, unit, units):
            lang = SUFFIX_LANG.get(path.suffix)
            if lang is None:
                continue
            by_lang[lang] += count_loc(lang, ctx.read_text(path))
            files_by_lang[lang] += 1
        files = sum(files_by_lang.values())
        files_total += files
        for lang in LANGUAGES:
            totals[lang] += by_lang[lang]
        rows.append(
            {
                "unit": unit["unit"],
                "path": unit["path"],
                "kind": unit["kind"],
                "loc": sum(by_lang.values()),
                "files": files,
                "by_language": by_lang,
                "files_by_language": files_by_lang,
            }
        )
    return {
        "languages": list(LANGUAGES),
        "units": rows,
        "loc_by_language": totals,
        "loc_total": sum(totals.values()),
        "files_total": files_total,
        "excludes": "blank and comment lines; target/, node_modules/, dist/, gen/ and dot-directories",
    }


# --------------------------------------------------------------------------- #
# Static test inventory
# --------------------------------------------------------------------------- #


def count_rust_tests(text: str) -> tuple[int, int]:
    """Returns (attribute tests, doctests). Doctests = fenced blocks in ``///``/``//!`` docs."""
    attrs = len(RUST_TEST_RE.findall(_strip_rust_comments(text)))
    doctests, in_fence = 0, False
    for line in text.splitlines():
        match = DOC_LINE_RE.match(line)
        if not match:
            in_fence = False
            continue
        fence = FENCE_RE.match(match.group(1).strip())
        if not fence:
            continue
        if in_fence:
            in_fence = False
            continue
        in_fence = True
        tags = {t.strip().lower() for t in re.split(r"[,\s]+", fence.group(2)) if t.strip()}
        if not tags & DOCTEST_SKIP and (not tags or tags <= {"rust", "compile_fail", "should_panic", "no_run", "edition2021"}):
            doctests += 1
    return attrs, doctests


def _strip_rust_comments(text: str) -> str:
    text = re.sub(r"/\*.*?\*/", lambda m: "\n" * m.group(0).count("\n"), text, flags=re.DOTALL)
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


def is_ts_test_file(rel: str) -> bool:
    name = rel.rsplit("/", 1)[-1]
    parts = rel.split("/")
    return bool(re.search(r"\.(test|spec)\.[cm]?tsx?$", name)) or "__tests__" in parts or "tests" in parts


def count_ts_tests(text: str) -> int:
    return len(TS_TEST_RE.findall(_strip_rust_comments(text)))


def count_py_tests(text: str) -> int:
    return len(PY_TEST_RE.findall(text))


def collect_tests(ctx: Context, units: list[dict[str, str]], gates: list[dict[str, Any]]) -> dict[str, Any]:
    rows = []
    totals = {"rust": 0, "rust_doctests": 0, "typescript": 0, "python": 0}
    for unit in units:
        counts = {"rust": 0, "rust_doctests": 0, "typescript": 0, "python": 0}
        test_files = 0
        for path in _unit_files(ctx, unit, units):
            rel = ctx.rel(path)
            found = 0
            if path.suffix == ".rs":
                attrs, docs = count_rust_tests(ctx.read_text(path))
                counts["rust"] += attrs
                counts["rust_doctests"] += docs
                found = attrs
            elif path.suffix in LANGUAGES["TypeScript"] and is_ts_test_file(rel):
                found = count_ts_tests(ctx.read_text(path))
                counts["typescript"] += found
            elif path.suffix == ".py" and path.name.startswith("test"):
                found = count_py_tests(ctx.read_text(path))
                counts["python"] += found
            if found:
                test_files += 1
        for key in totals:
            totals[key] += counts[key]
        rows.append({"unit": unit["unit"], "path": unit["path"], "total": sum(counts.values()), "test_files": test_files, **counts})
    last = None
    dated = [g for g in gates if isinstance(g.get("tests_passed"), int)]
    if dated:
        gate = max(dated, key=lambda g: str(g.get("at", "")))
        last = {
            "tests_passed": gate["tests_passed"],
            "at": gate.get("at"),
            "ref": gate.get("ref"),
            "note": gate.get("note"),
            "checks": gate.get("checks", {}),
        }
    return {"units": rows, "by_kind": totals, "total_static": sum(totals.values()), "last_verified": last}


# --------------------------------------------------------------------------- #
# Dependencies
# --------------------------------------------------------------------------- #

DEP_TABLES = ("dependencies", "dev-dependencies", "build-dependencies")


def _dep_names(table: Any) -> list[str]:
    if not isinstance(table, dict):
        return []
    return sorted({str(name).split(".", 1)[0] for name in table})


def parse_cargo_lock(text: str) -> dict[str, int]:
    blocks = re.split(r"^\[\[package\]\]\s*$", text, flags=re.MULTILINE)[1:]
    external = sum(1 for block in blocks if re.search(r"^source\s*=", block, flags=re.MULTILINE))
    return {"packages": len(blocks), "external": external, "workspace": len(blocks) - external}


def parse_package_lock(text: str) -> int:
    data = json.loads(text)
    packages = data.get("packages")
    if isinstance(packages, dict):
        return sum(1 for key in packages if key)
    def walk(deps: Any) -> int:
        if not isinstance(deps, dict):
            return 0
        return sum(1 + walk(v.get("dependencies")) for v in deps.values() if isinstance(v, dict))
    return walk(data.get("dependencies"))


def collect_deps(ctx: Context, units: list[dict[str, str]]) -> dict[str, Any]:
    out: dict[str, Any] = {"cargo_lock": None, "npm_lock": None, "crates": []}
    lock = ctx.root / "Cargo.lock"
    if lock.is_file():
        out["cargo_lock"] = parse_cargo_lock(ctx.read_text(lock))
    npm = ctx.root / "apps" / "desktop" / "package-lock.json"
    if npm.is_file():
        try:
            out["npm_lock"] = {"packages": parse_package_lock(ctx.read_text(npm)), "path": ctx.rel(npm)}
        except (json.JSONDecodeError, AttributeError) as exc:
            ctx.error("deps", f"package-lock.json does not parse: {exc}")
    internal = {u["unit"] for u in units}
    for unit in units:
        manifest = ctx.root / unit["path"] / "Cargo.toml"
        if not manifest.is_file():
            continue
        try:
            data = parse_toml(ctx.read_text(manifest))
        except TOML_ERRORS as exc:
            ctx.error("deps", f"{unit['path']}/Cargo.toml does not parse: {exc}")
            continue
        tables = {key: _dep_names(data.get(key)) for key in DEP_TABLES}
        for target in (data.get("target") or {}).values():
            if isinstance(target, dict):
                for key in DEP_TABLES:
                    tables[key] = sorted(set(tables[key]) | set(_dep_names(target.get(key))))
        normal = tables["dependencies"]
        out["crates"].append(
            {
                "unit": unit["unit"],
                "path": unit["path"],
                "direct": len(normal),
                "internal": sorted(n for n in normal if n in internal),
                "external": sorted(n for n in normal if n not in internal),
                "dev": len(tables["dev-dependencies"]),
                "build": len(tables["build-dependencies"]),
            }
        )
    return out
