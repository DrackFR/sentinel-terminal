#!/usr/bin/env python3
"""Sentinel static progress dashboard generator (SPEC-0001 section 4.5).

Python 3 standard library only. Deterministically scans the repository and writes:

* ``docs/progress.json``  -- machine-readable snapshot (contract in SPEC-0001).
* ``docs/history.jsonl``  -- cumulative series, one JSON object per line,
  de-duplicated per ``(git_sha, UTC day)``: re-running on the same commit on the
  same day replaces that point instead of appending a duplicate.
* ``docs/progress.html``  -- single self-contained page (inline CSS, inline JS,
  embedded JSON payload, inline SVG charts; zero CDNs, fonts or ``fetch()``),
  themed with the Obsidian & Brushed Silver tokens, openable via ``file://``.

Modes::

    python3 tools/sentinel_progress.py --local
    python3 tools/sentinel_progress.py --include-github-prs [--merge-history PREV.jsonl]

Scanners:

1. Commands  -- ``#[sentinel_cmd(code = "...", domain = "...", status = "...")]``
   annotations under ``crates/`` and ``apps/`` reconciled against the canonical
   82-command catalog. ``Implemented`` additionally requires an integration test
   (a ``fn cmd_<code>_...`` inside a ``tests/`` directory); otherwise the command
   is reported as ``BackendOnly``.
2. Providers -- ``crates/sentinel-providers/**/provider.toml`` manifests.
3. Tech debt -- ``todo!()``, ``unimplemented!()``, ``// FIXME(perf)`` and
   ``#[ignore]`` per crate.
4. Benchmarks -- latest CI benchmark JSON (``$SENTINEL_BENCH_JSON`` or
   ``target/sentinel-bench/latest.json``); every metric defaults to ``0.0``.
"""

from __future__ import annotations

import argparse
import datetime as dt
import html
import json
import os
import re
import shutil
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path
from typing import Any

try:  # Python >= 3.11
    import tomllib
except ModuleNotFoundError:  # pragma: no cover - exercised only on old interpreters
    tomllib = None  # type: ignore[assignment]

REPO_ROOT = Path(__file__).resolve().parent.parent
DOCS_DIR = REPO_ROOT / "docs"
SCAN_ROOTS = ("crates", "apps")
SKIP_DIRS = frozenset({"target", "node_modules", "dist", "gen", ".git", "__pycache__"})
HISTORY_LIMIT_IN_HTML = 730
# Only the fields the chart needs are embedded per point (full entries stay in history.jsonl).
HISTORY_FIELDS_IN_HTML = ("generated_at_utc", "git_sha", "pct_implemented", "pct_projected")
HTML_BUDGET_BYTES = 250 * 1024

STATUSES = ("Implemented", "BackendOnly", "Stub", "BlockedByKey", "Planned")

# (display name, annotation identifier, [(code, aliases)]) -- SPEC-0001 section 4.4.
CATALOG: list[tuple[str, str, list[tuple[str, tuple[str, ...]]]]] = [
    (
        "Core & Navigation",
        "CoreNavigation",
        [(c, ()) for c in ("CMD", "WS", "HELP", "SET", "KEYS", "CONNECT", "ENT", "SECF", "AL", "NOTE", "CALC", "CHANGE")],
    ),
    (
        "Equities & Fundamentals",
        "EquitiesFundamentals",
        [
            ("DES", ()), ("FA", ()), ("EQS", ()), ("ERN", ()), ("EM", ()), ("EE", ()),
            ("EEG", ()), ("CF", ()), ("HDS", ("OWN",)), ("ANR", ()), ("DVD", ("DIV",)), ("SI", ()),
            ("SPLC", ()), ("EVT", ()), ("GICS", ()), ("RA", ()), ("STAT", ()), ("KPI", ()),
        ],
    ),
    (
        "Charting & Quant Stats",
        "ChartingQuantStats",
        [
            ("G", ()), ("GIP", ("GIP5",)), ("GN", ()), ("HMS", ()), ("HP", ()),
            ("BETA", ()), ("HRH", ()), ("GV", ()), ("GR", ()), ("GG", ()),
        ],
    ),
    (
        "Market Surveillance & Macro",
        "MarketSurveillanceMacro",
        [
            ("QM", ()), ("WL", ()), ("FOCUS", ()), ("MOST", ("MOV",)), ("IMAP", ("HMAP",)),
            ("WEI", ()), ("WEIF", ()), ("MKT", ()), ("GC", ()), ("WIRP", ()), ("GTM", ()),
            ("MECO", ("ECO",)), ("COT", ()), ("MAP", ()),
        ],
    ),
    (
        "Derivatives, FX & Crypto/Perps",
        "DerivativesFxCryptoPerps",
        [
            ("OMON", ("VOMON",)), ("OVD", ()), ("OVME", ()), ("DOM", ()), ("TAS", ()),
            ("FX", ("FXIP", "FXG")), ("GLCO", ("CO",)), ("FG", ()), ("HYPE", ("PERP",)), ("ALLQ", ()),
        ],
    ),
    (
        "News, Events & Predictions",
        "NewsEventsPredictions",
        [
            ("N", ()), ("TOP", ()), ("TREND", ()), ("ECAL", ()), ("TRAN", ("CALL",)),
            ("IPO", ()), ("HALT", ()), ("POLY", ()), ("KALSHI", ()), ("GEO", ()),
        ],
    ),
    (
        "BQuant & AI Cockpit",
        "BQuantAiCockpit",
        [
            ("QNT", ()), ("WIDGETS", ()), ("NASK", ()), ("MATRIX", ()),
            ("KPI_EXT", ()), ("MCP", ()), ("PORT", ("PRTU",)), ("JRNL", ()),
        ],
    ),
]
EXPECTED_DOMAIN_TOTALS = [12, 18, 10, 14, 10, 10, 8]

DEBT_TARGETS = [
    ("sentinel-core", "crates/sentinel-core"),
    ("sentinel-storage", "crates/sentinel-storage"),
    ("sentinel-providers", "crates/sentinel-providers"),
    ("sentinel-bquant", "crates/sentinel-bquant"),
    ("apps/desktop", "apps/desktop"),
]

# metric key -> (label, unit, SLA ceiling or None)
PERF_METRICS: list[tuple[str, str, str, float | None]] = [
    ("duckdb_p95_ms", "DuckDB analytical query p95", "ms", None),
    ("arrow_ipc_100k_ms", "Arrow IPC 100k OHLCV bars", "ms", 8.33),
    ("ram_12_panels_mb", "RAM, 12 active panels", "MB", 1500.0),
    ("webview_frame_p95_ms", "WebView frame time p95", "ms", 16.67),
    ("binary_size_mb", "Desktop binary / bundle size", "MB", 50.0),
]

AGENT_LABELS = ("agent:claude", "agent:codex", "agent:antigravity")
SPEC_RE = re.compile(r"SPEC-\d{4}", re.IGNORECASE)
CMD_ATTR_RE = re.compile(r"#\s*\[\s*sentinel_cmd\s*\((.*?)\)\s*\]", re.DOTALL)
KV_RE = re.compile(r"(\w+)\s*=\s*\"([^\"]*)\"")
TEST_FN_RE = re.compile(r"\bfn\s+(cmd_[a-z0-9_]+)\s*\(")


def log(message: str) -> None:
    sys.stderr.write(f"sentinel_progress: {message}\n")


# --------------------------------------------------------------------------- #
# Repository helpers
# --------------------------------------------------------------------------- #


def rel(path: Path) -> str:
    return path.relative_to(REPO_ROOT).as_posix()


def iter_files(roots: tuple[str, ...], suffixes: tuple[str, ...]) -> list[Path]:
    found: list[Path] = []
    for root in roots:
        base = REPO_ROOT / root
        if not base.is_dir():
            continue
        for dirpath, dirnames, filenames in os.walk(base):
            dirnames[:] = sorted(d for d in dirnames if d not in SKIP_DIRS and not d.startswith("."))
            for name in sorted(filenames):
                if name.endswith(suffixes):
                    found.append(Path(dirpath) / name)
    return found


def read_text(path: Path) -> str:
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as exc:
        log(f"skipping unreadable file {rel(path)}: {exc}")
        return ""


def split_comment(line: str) -> tuple[str, str]:
    """Naively splits a Rust line into (code, comment) at the first ``//``."""
    idx = line.find("//")
    if idx < 0:
        return line, ""
    return line[:idx], line[idx:]


def strip_comments(source: str) -> str:
    source = re.sub(r"/\*.*?\*/", lambda m: "\n" * m.group(0).count("\n"), source, flags=re.DOTALL)
    return "\n".join(split_comment(line)[0] for line in source.splitlines())


def git(*args: str) -> str | None:
    try:
        proc = subprocess.run(
            ["git", *args], cwd=REPO_ROOT, capture_output=True, text=True, encoding="utf-8", check=False
        )
    except OSError:
        return None
    return proc.stdout.strip() if proc.returncode == 0 else None


def git_sha() -> str:
    sha = git("rev-parse", "--short=7", "HEAD")
    if sha:
        return sha
    env_sha = os.environ.get("GITHUB_SHA", "")
    return env_sha[:7] if env_sha else "unknown"


# --------------------------------------------------------------------------- #
# Scanner 1: commands
# --------------------------------------------------------------------------- #


def scan_commands() -> tuple[list[dict[str, Any]], list[str]]:
    by_code: dict[str, dict[str, Any]] = {}
    domain_of: dict[str, tuple[str, str]] = {}
    for name, ident, commands in CATALOG:
        for code, aliases in commands:
            domain_of[code] = (name, ident)
            by_code[code] = {
                "code": code,
                "aliases": list(aliases),
                "status": "Planned",
                "declared_status": None,
                "source": None,
                "has_integration_test": False,
            }

    anomalies: list[str] = []
    rust_files = iter_files(SCAN_ROOTS, (".rs",))

    # Integration tests: `fn cmd_<code>_...` inside any `tests/` directory.
    codes_longest_first = sorted(by_code, key=len, reverse=True)
    for path in rust_files:
        if "tests" not in path.relative_to(REPO_ROOT).parts:
            continue
        for fn_name in TEST_FN_RE.findall(strip_comments(read_text(path))):
            for code in codes_longest_first:
                prefix = f"cmd_{code.lower()}"
                if fn_name == prefix or fn_name.startswith(prefix + "_"):
                    by_code[code]["has_integration_test"] = True
                    break

    for path in rust_files:
        source = read_text(path)
        if "sentinel_cmd" not in source:
            continue
        code_only = strip_comments(source)
        for match in CMD_ATTR_RE.finditer(code_only):
            fields = dict(KV_RE.findall(match.group(1)))
            line_no = code_only.count("\n", 0, match.start()) + 1
            where = f"{rel(path)}:{line_no}"
            code = fields.get("code", "").upper()
            if code not in by_code:
                anomalies.append(f"{where}: unknown command code {fields.get('code')!r}")
                continue
            entry = by_code[code]
            if entry["source"] is not None:
                anomalies.append(f"{where}: duplicate registration of {code} (first at {entry['source']})")
                continue
            status = fields.get("status", "")
            if status not in STATUSES:
                anomalies.append(f"{where}: invalid status {status!r} for {code}")
                status = "Stub"
            domain = fields.get("domain")
            if domain is not None and domain not in domain_of[code]:
                anomalies.append(f"{where}: {code} declared in domain {domain!r}, expected {domain_of[code][1]!r}")
            entry["declared_status"] = status
            entry["source"] = where
            entry["status"] = status
            if status == "Implemented" and not entry["has_integration_test"]:
                entry["status"] = "BackendOnly"
                anomalies.append(f"{where}: {code} declared Implemented without integration test -> BackendOnly")

    domains: list[dict[str, Any]] = []
    for name, ident, commands in CATALOG:
        entries = [by_code[code] for code, _ in commands]
        counts = {status: sum(1 for e in entries if e["status"] == status) for status in STATUSES}
        domains.append(
            {
                "name": name,
                "id": ident,
                "implemented": counts["Implemented"],
                "backend_only": counts["BackendOnly"],
                "stub": counts["Stub"],
                "blocked_by_key": counts["BlockedByKey"],
                "planned": counts["Planned"],
                "total": len(entries),
                "commands": entries,
            }
        )
    return domains, anomalies


# --------------------------------------------------------------------------- #
# Scanner 2: providers
# --------------------------------------------------------------------------- #


def parse_toml(text: str) -> dict[str, Any]:
    if tomllib is not None:
        return tomllib.loads(text)
    # Minimal fallback: top-level `key = value` pairs and one level of tables.
    data: dict[str, Any] = {}
    table = data
    for raw in text.splitlines():
        line = raw.split("#", 1)[0].strip()
        if not line:
            continue
        if line.startswith("[") and line.endswith("]"):
            table = data.setdefault(line.strip("[]").strip(), {})
            continue
        if "=" in line:
            key, value = (part.strip() for part in line.split("=", 1))
            try:
                table[key] = json.loads(value.replace("'", '"'))
            except json.JSONDecodeError:
                table[key] = value.strip('"')
    return data


def contract_tests_verified(manifest: dict[str, Any]) -> bool:
    contract = manifest.get("contract_tests")
    if isinstance(contract, bool):
        return contract
    if isinstance(contract, dict):
        if contract.get("verified") is True:
            return True
        return str(contract.get("status", "")).lower() in {"pass", "passed", "verified"}
    return False


def scan_providers() -> list[dict[str, Any]]:
    providers: list[dict[str, Any]] = []
    for path in iter_files(("crates/sentinel-providers",), ("provider.toml",)):
        if path.name != "provider.toml":
            continue
        try:
            manifest = parse_toml(read_text(path))
        except (ValueError, TypeError) as exc:
            providers.append({"id": rel(path), "manifest": rel(path), "error": str(exc), "verified": False})
            continue
        protocols = manifest.get("protocols", [])
        providers.append(
            {
                "id": str(manifest.get("id", path.parent.name)),
                "manifest": rel(path),
                "region": str(manifest.get("region", "")),
                "protocols": [str(p) for p in protocols] if isinstance(protocols, list) else [str(protocols)],
                "pit_vintages": bool(manifest.get("pit_vintages", False)),
                "byok_required": bool(manifest.get("byok_required", False)),
                "verified": contract_tests_verified(manifest),
            }
        )
    providers.sort(key=lambda p: p["id"])
    return providers


# --------------------------------------------------------------------------- #
# Scanner 3: technical debt
# --------------------------------------------------------------------------- #


def scan_debt() -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    for crate, root in DEBT_TARGETS:
        counts = {"todo": 0, "unimplemented": 0, "fixme_perf": 0, "ignored_tests": 0}
        for path in iter_files((root,), (".rs",)):
            text = re.sub(r"/\*.*?\*/", "", read_text(path), flags=re.DOTALL)
            for line in text.splitlines():
                code, comment = split_comment(line)
                counts["todo"] += len(re.findall(r"\btodo!\s*\(", code))
                counts["unimplemented"] += len(re.findall(r"\bunimplemented!\s*\(", code))
                counts["ignored_tests"] += len(re.findall(r"#\s*\[\s*ignore\b", code))
                counts["fixme_perf"] += len(re.findall(r"FIXME\(perf\)", comment))
        rows.append(
            {
                "crate": crate,
                "count": counts["todo"] + counts["unimplemented"],
                **counts,
            }
        )
    return rows


# --------------------------------------------------------------------------- #
# Scanner 4: benchmarks
# --------------------------------------------------------------------------- #


def scan_benchmarks() -> tuple[dict[str, float], str | None]:
    perf = {key: 0.0 for key, *_ in PERF_METRICS}
    candidates = []
    if os.environ.get("SENTINEL_BENCH_JSON"):
        candidates.append(Path(os.environ["SENTINEL_BENCH_JSON"]))
    candidates.append(REPO_ROOT / "target" / "sentinel-bench" / "latest.json")
    for path in candidates:
        if not path.is_file():
            continue
        try:
            payload = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, json.JSONDecodeError) as exc:
            log(f"ignoring unreadable benchmark file {path}: {exc}")
            continue
        if isinstance(payload, dict) and isinstance(payload.get("performance_latest"), dict):
            payload = payload["performance_latest"]
        if not isinstance(payload, dict):
            continue
        for key in perf:
            value = payload.get(key)
            if isinstance(value, (int, float)) and not isinstance(value, bool):
                perf[key] = float(value)
        return perf, path.as_posix()
    return perf, None


# --------------------------------------------------------------------------- #
# Open PR queue (--include-github-prs)
# --------------------------------------------------------------------------- #


def empty_open_prs() -> dict[str, Any]:
    return {
        "total": 0,
        "included": 0,
        "excluded_conflict": 0,
        "excluded_perf_regression": 0,
        "excluded_ci_fail": 0,
        "excluded_missing_spec": 0,
        "by_agent": {},
    }


def detect_repo() -> str | None:
    if os.environ.get("GITHUB_REPOSITORY"):
        return os.environ["GITHUB_REPOSITORY"]
    url = git("remote", "get-url", "origin") or ""
    match = re.search(r"github\.com[:/]([^/]+/[^/.]+?)(?:\.git)?$", url)
    return match.group(1) if match else None


FAILED_CHECKS = {"FAILURE", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE", "ERROR"}


def fetch_prs_gh(repo: str | None) -> list[dict[str, Any]]:
    cmd = [
        "gh", "pr", "list", "--state", "open", "--limit", "500",
        "--json", "number,title,body,headRefName,labels,mergeable,statusCheckRollup,url",
    ]
    if repo:
        cmd += ["--repo", repo]
    proc = subprocess.run(cmd, cwd=REPO_ROOT, capture_output=True, text=True, encoding="utf-8", check=False)
    if proc.returncode != 0:
        raise RuntimeError(proc.stderr.strip() or "gh pr list failed")
    prs = []
    for raw in json.loads(proc.stdout or "[]"):
        checks = raw.get("statusCheckRollup") or []
        states = {str(c.get("conclusion") or c.get("state") or "").upper() for c in checks}
        prs.append(
            {
                "number": raw["number"],
                "title": raw.get("title", ""),
                "body": raw.get("body") or "",
                "branch": raw.get("headRefName", ""),
                "labels": [lbl.get("name", "") for lbl in raw.get("labels", [])],
                "conflict": raw.get("mergeable") == "CONFLICTING",
                "ci_failed": bool(states & FAILED_CHECKS),
                "url": raw.get("url", ""),
            }
        )
    return prs


def github_get(url: str, token: str) -> Any:
    request = urllib.request.Request(
        url,
        headers={
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {token}",
            "User-Agent": "sentinel-progress",
            "X-GitHub-Api-Version": "2022-11-28",
        },
    )
    with urllib.request.urlopen(request, timeout=20) as response:  # noqa: S310 - fixed https host
        return json.loads(response.read().decode("utf-8"))


def fetch_prs_rest(repo: str) -> list[dict[str, Any]]:
    token = os.environ.get("GITHUB_TOKEN") or os.environ.get("GH_TOKEN")
    if not token:
        raise RuntimeError("neither `gh` nor GITHUB_TOKEN/GH_TOKEN is available")
    api = f"https://api.github.com/repos/{repo}"
    prs = []
    for pr in github_get(f"{api}/pulls?state=open&per_page=100", token):
        detail = github_get(f"{api}/pulls/{pr['number']}", token)
        runs = github_get(f"{api}/commits/{pr['head']['sha']}/check-runs?per_page=100", token)
        conclusions = {str(r.get("conclusion") or "").upper() for r in runs.get("check_runs", [])}
        prs.append(
            {
                "number": pr["number"],
                "title": pr.get("title", ""),
                "body": pr.get("body") or "",
                "branch": pr["head"].get("ref", ""),
                "labels": [lbl.get("name", "") for lbl in pr.get("labels", [])],
                "conflict": detail.get("mergeable") is False or detail.get("mergeable_state") == "dirty",
                "ci_failed": bool(conclusions & FAILED_CHECKS),
                "url": pr.get("html_url", ""),
            }
        )
    return prs


def classify_prs(prs: list[dict[str, Any]], valid_codes: set[str]) -> dict[str, Any]:
    summary = empty_open_prs()
    summary["by_agent"] = {label: {"total": 0, "included": 0} for label in AGENT_LABELS}
    items = []
    projected_codes: set[str] = set()
    for pr in sorted(prs, key=lambda p: p["number"]):
        labels = {lbl.lower() for lbl in pr["labels"]}
        if pr["conflict"]:
            state = "excluded_conflict"
        elif labels & {"perf-regression", "perf:regression"}:
            state = "excluded_perf_regression"
        elif pr["ci_failed"]:
            state = "excluded_ci_fail"
        elif not SPEC_RE.search(" ".join((pr["title"], pr["body"], pr["branch"]))):
            state = "excluded_missing_spec"
        else:
            state = "included"
        summary["total"] += 1
        summary[state] += 1
        agent = next((label for label in AGENT_LABELS if label in labels), "unlabeled")
        bucket = summary["by_agent"].setdefault(agent, {"total": 0, "included": 0})
        bucket["total"] += 1
        if state == "included":
            bucket["included"] += 1
            for label in pr["labels"]:
                if label.lower().startswith("cmd:") and label[4:].upper() in valid_codes:
                    projected_codes.add(label[4:].upper())
        items.append(
            {
                "number": pr["number"],
                "title": pr["title"],
                "agent": agent,
                "state": state,
                "specs": sorted({s.upper() for s in SPEC_RE.findall(" ".join((pr["title"], pr["branch"])))}),
                "url": pr["url"],
            }
        )
    summary["items"] = items
    summary["projected_commands"] = sorted(projected_codes)
    return summary


def collect_open_prs(valid_codes: set[str]) -> dict[str, Any]:
    repo = detect_repo()
    try:
        if shutil.which("gh"):
            prs = fetch_prs_gh(repo)
        elif repo:
            prs = fetch_prs_rest(repo)
        else:
            raise RuntimeError("cannot determine GitHub repository")
    except (RuntimeError, OSError, urllib.error.URLError, json.JSONDecodeError, KeyError) as exc:
        log(f"open PR scan failed, publishing without PR data: {exc}")
        data = empty_open_prs()
        data["error"] = str(exc)[:300]
        return data
    data = classify_prs(prs, valid_codes)
    data["source"] = f"github:{repo}" if repo else "github"
    return data


# --------------------------------------------------------------------------- #
# History
# --------------------------------------------------------------------------- #


def read_history(path: Path) -> list[dict[str, Any]]:
    if not path.is_file():
        return []
    entries = []
    for line_no, line in enumerate(path.read_text(encoding="utf-8").splitlines(), start=1):
        if not line.strip():
            continue
        try:
            entry = json.loads(line)
        except json.JSONDecodeError:
            log(f"dropping malformed history line {path.name}:{line_no}")
            continue
        if isinstance(entry, dict) and "generated_at_utc" in entry:
            entries.append(entry)
    return entries


def history_key(entry: dict[str, Any]) -> tuple[str, str]:
    return str(entry.get("git_sha", "")), str(entry.get("generated_at_utc", ""))[:10]


def update_history(path: Path, new_entry: dict[str, Any], merge_from: Path | None) -> list[dict[str, Any]]:
    entries = read_history(path)
    if merge_from is not None:
        entries += read_history(merge_from)
    merged: dict[tuple[str, str], dict[str, Any]] = {}
    for entry in entries + [new_entry]:
        merged[history_key(entry)] = entry  # later entries win
    ordered = sorted(merged.values(), key=lambda e: (str(e["generated_at_utc"]), str(e.get("git_sha", ""))))
    path.write_text(
        "".join(json.dumps(e, sort_keys=True, separators=(",", ":")) + "\n" for e in ordered),
        encoding="utf-8",
        newline="\n",
    )
    return ordered


# --------------------------------------------------------------------------- #
# HTML rendering
# --------------------------------------------------------------------------- #

CSS = """
:root{--surface-root:#000000;--surface-panel:#07080A;--surface-header:#0E1116;--surface-elevated:#161B22;
--hairline-default:#1F242D;--hairline-focus:#384152;--hairline-active:#C0C8D2;--text-primary:#E6EAF0;
--text-secondary:#9AA4B2;--text-meta:#5C6675;--signal-up:#18C97E;--signal-down:#F2484B;--signal-warn:#F5A524;
--signal-ai:#4CC9F0;--font-sans:"Segoe UI",system-ui,-apple-system,"Helvetica Neue",Arial,sans-serif;
--font-mono:"Cascadia Mono","SFMono-Regular",Menlo,Consolas,"Liberation Mono",monospace;color-scheme:dark}
*{box-sizing:border-box}
html,body{margin:0;background:var(--surface-root);color:var(--text-primary);font-family:var(--font-sans);font-size:12px}
.num,.mono,td,th,code,.tile b{font-family:var(--font-mono);font-variant-numeric:tabular-nums;line-height:1.25}
a{color:var(--text-secondary)}a:hover{color:var(--text-primary)}
.top{display:flex;justify-content:space-between;align-items:center;gap:8px;padding:6px 12px;background:var(--surface-header);border-bottom:1px solid var(--hairline-default);position:sticky;top:0;z-index:2}
.brand{font-family:var(--font-mono);letter-spacing:.2em;font-size:13px}
.meta{color:var(--text-meta);font-family:var(--font-mono);font-size:11px;display:flex;gap:12px;flex-wrap:wrap}
main{display:grid;gap:8px;padding:8px;max-width:1600px;margin:0 auto}
section{background:var(--surface-panel);border:1px solid var(--hairline-default)}
section>h2{margin:0;padding:5px 8px;font-size:11px;font-weight:600;letter-spacing:.08em;text-transform:uppercase;color:var(--text-secondary);background:var(--surface-header);border-bottom:1px solid var(--hairline-default);display:flex;justify-content:space-between;gap:8px}
section>h2 span{color:var(--text-meta);font-weight:400;text-transform:none;letter-spacing:0}
.body{padding:8px}
.tiles{display:grid;grid-template-columns:repeat(auto-fit,minmax(108px,1fr));gap:1px;padding:1px;margin-bottom:8px}
.tile{background:var(--surface-panel);box-shadow:0 0 0 1px var(--hairline-default);padding:6px 8px}
.tile small{display:block;color:var(--text-secondary);font-size:11px;text-transform:uppercase;letter-spacing:.06em}
.tile b{display:block;font-size:20px;font-weight:500;margin-top:2px}
.tile i{font-style:normal;color:var(--text-meta);font-size:11px;font-family:var(--font-mono)}
svg{display:block;width:100%;height:auto}
.chart-grid{stroke:var(--text-meta);stroke-opacity:.35;stroke-width:1}
.chart-axis{fill:var(--text-meta);font-family:var(--font-mono);font-size:10px}
.chart-main{fill:none;stroke:var(--hairline-active);stroke-width:1.5}
.chart-proj{fill:none;stroke:var(--signal-ai);stroke-width:1;stroke-dasharray:4 3}
.dot-main{fill:var(--hairline-active)}.dot-proj{fill:var(--signal-ai)}
.legend{display:flex;gap:12px;flex-wrap:wrap;color:var(--text-secondary);font-size:11px;margin-top:6px}
.sw{display:inline-block;width:10px;height:10px;margin-right:4px;vertical-align:-1px;border:1px solid var(--hairline-focus)}
.toolbar{display:flex;gap:6px;flex-wrap:wrap;align-items:center;margin-bottom:8px}
.toolbar input{background:var(--surface-root);border:1px solid var(--hairline-default);color:var(--text-primary);font-family:var(--font-mono);font-size:12px;padding:3px 6px;width:180px}
.toolbar input:focus{outline:none;border-color:var(--hairline-active)}
.chip{background:var(--surface-header);border:1px solid var(--hairline-default);color:var(--text-secondary);font-family:var(--font-mono);font-size:11px;padding:2px 8px;cursor:pointer}
.chip[aria-pressed=true]{border-color:var(--hairline-active);color:var(--text-primary)}
.domains{display:grid;grid-template-columns:repeat(auto-fill,minmax(360px,1fr));gap:8px}
.domain{border:1px solid var(--hairline-default)}
.domain header{display:flex;justify-content:space-between;padding:4px 6px;background:var(--surface-header);border-bottom:1px solid var(--hairline-default);color:var(--text-secondary);font-size:11px}
.domain header b{color:var(--text-primary);font-family:var(--font-mono);font-weight:500}
.bar{display:flex;height:3px;background:var(--hairline-default)}
.bar span{display:block;height:100%}
.cells{display:grid;grid-template-columns:repeat(auto-fill,minmax(64px,1fr));gap:1px;padding:1px}
.cell{background:var(--surface-panel);box-shadow:0 0 0 1px var(--hairline-default);padding:4px 5px;font-family:var(--font-mono);font-size:12px;border-left:2px solid var(--text-meta);min-height:34px}
.cell small{display:block;color:var(--text-meta);font-size:10px}
.cell[hidden]{display:none}
.st-Implemented{border-left-color:var(--signal-up)}.st-BackendOnly{border-left-color:var(--hairline-active)}
.st-Stub{border-left-color:var(--signal-warn)}.st-BlockedByKey{border-left-color:var(--signal-down)}
.st-Planned{border-left-color:var(--text-meta)}
.bg-Implemented{background:var(--signal-up)}.bg-BackendOnly{background:var(--hairline-active)}
.bg-Stub{background:var(--signal-warn)}.bg-BlockedByKey{background:var(--signal-down)}.bg-Planned{background:var(--text-meta)}
table{width:100%;border-collapse:collapse;font-size:12px}
th{text-align:left;font-weight:500;color:var(--text-secondary);font-size:11px;padding:4px 6px;border-bottom:1px solid var(--hairline-focus);background:var(--surface-header)}
td{padding:3px 6px;border-bottom:1px solid var(--hairline-default)}
tr:hover td{background:var(--surface-header)}
td.r,th.r{text-align:right}
.empty{color:var(--text-meta);padding:10px 2px;font-size:12px}
.ok{color:var(--signal-up)}.bad{color:var(--signal-down)}.warn{color:var(--signal-warn)}.muted{color:var(--text-meta)}
.gauge{position:relative;height:6px;background:var(--surface-root);border:1px solid var(--hairline-default);min-width:120px}
.gauge span{position:absolute;left:0;top:0;bottom:0;background:var(--hairline-active)}
.gauge span.over{background:var(--signal-down)}
.split{display:grid;grid-template-columns:repeat(auto-fit,minmax(420px,1fr));gap:8px}
.anomalies{margin:8px 0 0;padding:6px 8px;border:1px solid var(--signal-warn);color:var(--signal-warn);font-family:var(--font-mono);font-size:11px;list-style:none}
footer{color:var(--text-meta);font-size:11px;padding:8px 12px 16px;text-align:center;font-family:var(--font-mono)}
"""

JS = """
(function(){
  var q=document.getElementById('cmd-filter');
  var chips=[].slice.call(document.querySelectorAll('.chip[data-status]'));
  var cells=[].slice.call(document.querySelectorAll('.cell[data-code]'));
  var counter=document.getElementById('cmd-visible');
  var active={};
  function apply(){
    var term=(q.value||'').trim().toUpperCase();
    var any=Object.keys(active).some(function(k){return active[k];});
    var shown=0;
    cells.forEach(function(c){
      var hay=c.getAttribute('data-code')+' '+c.getAttribute('data-aliases');
      var ok=(!term||hay.indexOf(term)>-1)&&(!any||active[c.getAttribute('data-status')]);
      c.hidden=!ok; if(ok){shown++;}
    });
    counter.textContent=shown+' / '+cells.length;
  }
  q.addEventListener('input',apply);
  chips.forEach(function(ch){ch.addEventListener('click',function(){
    var s=ch.getAttribute('data-status'); active[s]=!active[s];
    ch.setAttribute('aria-pressed',active[s]?'true':'false'); apply();
  });});
  apply();
})();
"""


def esc(value: Any) -> str:
    return html.escape(str(value), quote=True)


def pct(part: float, whole: float) -> float:
    return round(100.0 * part / whole, 2) if whole else 0.0


def render_history_svg(history: list[dict[str, Any]]) -> str:
    points = history[-HISTORY_LIMIT_IN_HTML:]
    width, height = 960, 200
    left, right, top, bottom = 44, 16, 12, 26
    plot_w, plot_h = width - left - right, height - top - bottom
    parts = [f'<svg viewBox="0 0 {width} {height}" role="img" aria-label="Historical command parity curve">']
    for tick in (0, 25, 50, 75, 100):
        y = top + plot_h * (1 - tick / 100)
        parts.append(f'<line class="chart-grid" x1="{left}" y1="{y:.1f}" x2="{width - right}" y2="{y:.1f}"/>')
        parts.append(f'<text class="chart-axis" x="{left - 6}" y="{y + 3:.1f}" text-anchor="end">{tick}%</text>')
    if not points:
        parts.append(f'<text class="chart-axis" x="{width / 2}" y="{height / 2}" text-anchor="middle">no history yet</text>')
        parts.append("</svg>")
        return "".join(parts)

    def xy(index: int, value: float) -> tuple[float, float]:
        x = left + plot_w / 2 if len(points) == 1 else left + plot_w * index / (len(points) - 1)
        return x, top + plot_h * (1 - max(0.0, min(100.0, value)) / 100)

    for key, line_cls, dot_cls in (("pct_projected", "chart-proj", "dot-proj"), ("pct_implemented", "chart-main", "dot-main")):
        coords = [xy(i, float(p.get(key, 0.0))) for i, p in enumerate(points)]
        if len(coords) > 1:
            path = " ".join(f"{x:.1f},{y:.1f}" for x, y in coords)
            parts.append(f'<polyline class="{line_cls}" points="{path}"/>')
        x, y = coords[-1]
        parts.append(f'<circle class="{dot_cls}" cx="{x:.1f}" cy="{y:.1f}" r="3"/>')
    first, last = points[0], points[-1]
    first_x, anchor = (left, "start") if len(points) > 1 else (left + plot_w / 2, "middle")
    parts.append(
        f'<text class="chart-axis" x="{first_x:.1f}" y="{height - 8}" text-anchor="{anchor}">'
        f'{esc(str(first["generated_at_utc"])[:10])}</text>'
    )
    if len(points) > 1:
        parts.append(
            f'<text class="chart-axis" x="{width - right}" y="{height - 8}" text-anchor="end">'
            f'{esc(str(last["generated_at_utc"])[:10])}</text>'
        )
    parts.append("</svg>")
    return "".join(parts)


def render_domains(domains: list[dict[str, Any]]) -> str:
    out = ['<div class="domains">']
    for domain in domains:
        total = domain["total"]
        segments = "".join(
            f'<span class="bg-{status}" style="width:{pct(sum(1 for c in domain["commands"] if c["status"] == status), total)}%"></span>'
            for status in STATUSES[:-1]
        )
        cells = []
        for cmd in domain["commands"]:
            aliases = " ".join(cmd["aliases"])
            title = f'{cmd["code"]} - {cmd["status"]}' + (f' ({cmd["source"]})' if cmd["source"] else "")
            cells.append(
                f'<div class="cell st-{esc(cmd["status"])}" data-code="{esc(cmd["code"])}" data-aliases="{esc(aliases)}" '
                f'data-status="{esc(cmd["status"])}" title="{esc(title)}">{esc(cmd["code"])}'
                f'<small>{esc(aliases) if aliases else "&nbsp;"}</small></div>'
            )
        out.append(
            f'<div class="domain"><header><span>{esc(domain["name"])}</span>'
            f'<b>{domain["implemented"]}/{total}</b></header><div class="bar">{segments}</div>'
            f'<div class="cells">{"".join(cells)}</div></div>'
        )
    out.append("</div>")
    return "".join(out)


def render_providers(providers: list[dict[str, Any]]) -> str:
    if not providers:
        return (
            '<p class="empty">No <code>provider.toml</code> manifests found under '
            "<code>crates/sentinel-providers/</code>. Connectors land in SPEC-0004 / SPEC-0007 / SPEC-0010.</p>"
        )
    rows = "".join(
        f'<tr><td>{esc(p["id"])}</td><td>{esc(p.get("region", ""))}</td><td>{esc(", ".join(p.get("protocols", [])))}</td>'
        f'<td>{"yes" if p.get("pit_vintages") else "no"}</td><td>{"yes" if p.get("byok_required") else "no"}</td>'
        f'<td class="{"ok" if p["verified"] else "warn"}">{"VERIFIED" if p["verified"] else "UNVERIFIED"}</td>'
        f'<td class="muted">{esc(p["manifest"])}</td></tr>'
        for p in providers
    )
    return (
        "<table><thead><tr><th>Provider</th><th>Region</th><th>Protocols</th><th>PIT</th><th>BYOK</th>"
        f"<th>Contract tests</th><th>Manifest</th></tr></thead><tbody>{rows}</tbody></table>"
    )


def render_debt(rows: list[dict[str, Any]]) -> str:
    peak = max((r["count"] + r["fixme_perf"] + r["ignored_tests"] for r in rows), default=0) or 1
    body = "".join(
        f'<tr><td>{esc(r["crate"])}</td><td class="r">{r["todo"]}</td><td class="r">{r["unimplemented"]}</td>'
        f'<td class="r">{r["fixme_perf"]}</td><td class="r">{r["ignored_tests"]}</td>'
        f'<td class="r {"warn" if r["count"] else "ok"}">{r["count"]}</td>'
        f'<td><div class="gauge"><span style="width:{pct(r["count"] + r["fixme_perf"] + r["ignored_tests"], peak)}%"></span></div></td></tr>'
        for r in rows
    )
    return (
        '<table><thead><tr><th>Crate</th><th class="r">todo!()</th><th class="r">unimplemented!()</th>'
        '<th class="r">FIXME(perf)</th><th class="r">#[ignore]</th><th class="r">Sites</th><th>Load</th></tr></thead>'
        f"<tbody>{body}</tbody></table>"
    )


def render_perf(perf: dict[str, float], source: str | None) -> str:
    rows = []
    for key, label, unit, sla in PERF_METRICS:
        value = perf.get(key, 0.0)
        if value <= 0.0:
            status, cls = "NO DATA", "muted"
        elif sla is None:
            status, cls = "TRACKED", "muted"
        elif value < sla:
            status, cls = "PASS", "ok"
        else:
            status, cls = "FAIL", "bad"
        fill = pct(min(value, sla * 1.5), sla * 1.5) if sla else 0.0
        over = " over" if sla is not None and value >= sla else ""
        sla_txt = f"&lt; {sla:,.2f} {unit}" if sla is not None else "&mdash;"
        rows.append(
            f'<tr><td>{esc(label)} <span class="muted">{esc(key)}</span></td><td class="r">{value:,.2f} {unit}</td>'
            f'<td class="r">{sla_txt}</td><td><div class="gauge"><span class="{over.strip()}" style="width:{fill}%"></span></div></td>'
            f'<td class="{cls}">{status}</td></tr>'
        )
    src = (
        f'<p class="empty">Source: <code>{esc(source)}</code></p>'
        if source
        else '<p class="empty">No benchmark artifact found; metrics default to 0.0 until runtime benchmarks land.</p>'
    )
    return (
        '<table><thead><tr><th>Metric</th><th class="r">Latest</th><th class="r">SLA</th><th>Budget</th>'
        f'<th>Status</th></tr></thead><tbody>{"".join(rows)}</tbody></table>{src}'
    )


def render_prs(open_prs: dict[str, Any]) -> str:
    tiles = "".join(
        f'<div class="tile"><small>{esc(label)}</small><b class="{cls if open_prs.get(key, 0) else "muted"}">{open_prs.get(key, 0)}</b></div>'
        for key, label, cls in (
            ("total", "Open PRs", ""),
            ("included", "Included", "ok"),
            ("excluded_conflict", "Merge conflict", "bad"),
            ("excluded_perf_regression", "Perf regression", "bad"),
            ("excluded_ci_fail", "CI failing", "bad"),
            ("excluded_missing_spec", "Missing spec", "warn"),
        )
    )
    out = [f'<div class="tiles">{tiles}</div>']
    by_agent = open_prs.get("by_agent") or {}
    if by_agent:
        rows = "".join(
            f'<tr><td>{esc(agent)}</td><td class="r">{v.get("total", 0)}</td><td class="r">{v.get("included", 0)}</td></tr>'
            for agent, v in sorted(by_agent.items())
        )
        out.append(
            '<table><thead><tr><th>Agent</th><th class="r">Open</th><th class="r">Included</th></tr></thead>'
            f"<tbody>{rows}</tbody></table>"
        )
    items = open_prs.get("items") or []
    if items:
        rows = "".join(
            f'<tr><td class="r"><a href="{esc(i["url"])}">#{i["number"]}</a></td><td>{esc(i["title"])}</td>'
            f'<td>{esc(i["agent"])}</td><td>{esc(", ".join(i["specs"]) or "-")}</td>'
            f'<td class="{"ok" if i["state"] == "included" else "warn"}">{esc(i["state"])}</td></tr>'
            for i in items
        )
        out.append(
            '<table style="margin-top:8px"><thead><tr><th class="r">PR</th><th>Title</th><th>Agent</th><th>Spec</th>'
            f"<th>Queue state</th></tr></thead><tbody>{rows}</tbody></table>"
        )
    if "error" in open_prs:
        out.append(f'<p class="empty warn">PR scan failed: {esc(open_prs["error"])}</p>')
    elif not open_prs.get("source"):
        out.append(
            '<p class="empty">Local mode: open PR queue not scanned. '
            "Run <code>tools/sentinel_progress.py --include-github-prs</code> (CI does this daily).</p>"
        )
    return "".join(out)


def render_html(progress: dict[str, Any], history: list[dict[str, Any]]) -> str:
    summary = progress["summary"]
    total = summary["functions_total"]
    latest = history[-1] if history else {}
    slim_history = [
        {key: entry.get(key) for key in HISTORY_FIELDS_IN_HTML} for entry in history[-HISTORY_LIMIT_IN_HTML:]
    ]
    payload = json.dumps({"progress": progress, "history": slim_history}, sort_keys=True, separators=(",", ":"))
    payload = payload.replace("</", "<\\/")
    legend = "".join(f'<span><i class="sw bg-{s}"></i>{s}</span>' for s in STATUSES)
    chips = "".join(f'<button type="button" class="chip" data-status="{s}" aria-pressed="false">{s}</button>' for s in STATUSES)
    anomalies = progress.get("registry_anomalies") or []
    anomaly_html = (
        '<ul class="anomalies">' + "".join(f"<li>{esc(a)}</li>" for a in anomalies) + "</ul>" if anomalies else ""
    )
    tiles = "".join(
        f'<div class="tile"><small>{label}</small><b>{value}</b><i>{sub}</i></div>'
        for label, value, sub in (
            ("Commands implemented", f'{summary["functions_implemented"]}/{total}', f'{pct(summary["functions_implemented"], total):.2f}%'),
            ("Backend only", summary["functions_backend_only"], "UI widget pending"),
            ("Projected w/ clean PRs", f'{latest.get("pct_projected", 0.0):.2f}%', "open PRs labelled cmd:&lt;CODE&gt;"),
            ("Providers verified", f'{summary["providers_verified"]}/{summary["providers_total"]}', "contract tests"),
            ("todo!() sites", summary["todo_sites_total"], "todo!() + unimplemented!()"),
            ("History points", len(history), "docs/history.jsonl"),
        )
    )
    return f"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Sentinel Progress</title>
<style>{CSS}</style>
</head>
<body>
<div class="top">
  <span class="brand">SENTINEL // PROGRESS</span>
  <span class="meta"><span>generated {esc(progress["generated_at_utc"])}</span><span>git {esc(progress["git_sha"])}</span>
  <a href="progress.json">progress.json</a><a href="history.jsonl">history.jsonl</a></span>
</div>
<main>
<section id="overview"><h2>1. Global header &amp; historical curve<span>% of 82 canonical commands Implemented on main vs. projection with clean open PRs</span></h2>
<div class="body"><div class="tiles">{tiles}</div>{render_history_svg(history)}
<div class="legend"><span><i class="sw" style="background:var(--hairline-active)"></i>main</span><span><i class="sw" style="background:var(--signal-ai)"></i>projected (clean PRs)</span></div></div></section>

<section id="commands"><h2>2. Command parity matrix<span>{summary["functions_implemented"]}/{total} implemented across {len(progress["domains"])} domains</span></h2>
<div class="body"><div class="toolbar"><input id="cmd-filter" type="search" placeholder="filter code / alias" aria-label="Filter commands">{chips}
<span class="meta">visible <span id="cmd-visible" class="num">{total} / {total}</span></span></div>
{render_domains(progress["domains"])}<div class="legend">{legend}</div>{anomaly_html}</div></section>

<div class="split">
<section id="providers"><h2>3. Data providers coverage &amp; health<span>{summary["providers_verified"]}/{summary["providers_total"]} verified</span></h2>
<div class="body">{render_providers(progress["providers"])}</div></section>
<section id="debt"><h2>4. todo!() / unimplemented!() inventory<span>{summary["todo_sites_total"]} sites</span></h2>
<div class="body">{render_debt(progress["todo_sites_by_crate"])}</div></section>
</div>

<div class="split">
<section id="performance"><h2>5. Anti-regression performance telemetry<span>SLA ceilings from AGENTS.md</span></h2>
<div class="body">{render_perf(progress["performance_latest"], progress.get("performance_source"))}</div></section>
<section id="prs"><h2>6. Open PR queue &amp; multi-agent telemetry<span>{esc(progress["open_prs"].get("source", "local"))}</span></h2>
<div class="body">{render_prs(progress["open_prs"])}</div></section>
</div>
</main>
<footer>generated by tools/sentinel_progress.py &middot; self-contained &middot; offline</footer>
<script type="application/json" id="progress-data">{payload}</script>
<script>{JS}</script>
</body>
</html>
"""


# --------------------------------------------------------------------------- #
# Entry point
# --------------------------------------------------------------------------- #


def build_progress(include_prs: bool) -> dict[str, Any]:
    domains, anomalies = scan_commands()
    providers = scan_providers()
    debt = scan_debt()
    perf, perf_source = scan_benchmarks()
    valid_codes = {cmd["code"] for d in domains for cmd in d["commands"]}
    open_prs = collect_open_prs(valid_codes) if include_prs else empty_open_prs()

    totals = [d["total"] for d in domains]
    if totals != EXPECTED_DOMAIN_TOTALS or sum(totals) != 82:
        raise SystemExit(f"catalog drift: domain totals {totals} != {EXPECTED_DOMAIN_TOTALS}")

    now = dt.datetime.now(dt.timezone.utc).replace(microsecond=0)
    return {
        "generated_at_utc": now.strftime("%Y-%m-%dT%H:%M:%SZ"),
        "git_sha": git_sha(),
        "summary": {
            "functions_implemented": sum(d["implemented"] for d in domains),
            "functions_backend_only": sum(d["backend_only"] for d in domains),
            "functions_stub": sum(d["stub"] for d in domains),
            "functions_blocked_by_key": sum(d["blocked_by_key"] for d in domains),
            "functions_planned": sum(d["planned"] for d in domains),
            "functions_total": sum(totals),
            "providers_verified": sum(1 for p in providers if p["verified"]),
            "providers_total": len(providers),
            "todo_sites_total": sum(r["count"] for r in debt),
        },
        "domains": domains,
        "providers": providers,
        "todo_sites_by_crate": debt,
        "performance_latest": perf,
        "performance_source": perf_source,
        "open_prs": open_prs,
        "registry_anomalies": anomalies,
    }


def history_entry(progress: dict[str, Any]) -> dict[str, Any]:
    summary = progress["summary"]
    total = summary["functions_total"]
    implemented_codes = {
        c["code"] for d in progress["domains"] for c in d["commands"] if c["status"] == "Implemented"
    }
    projected = implemented_codes | set(progress["open_prs"].get("projected_commands", []))
    return {
        "generated_at_utc": progress["generated_at_utc"],
        "git_sha": progress["git_sha"],
        "functions_implemented": summary["functions_implemented"],
        "functions_backend_only": summary["functions_backend_only"],
        "functions_total": total,
        "pct_implemented": pct(summary["functions_implemented"], total),
        "pct_projected": pct(len(projected), total),
        "providers_verified": summary["providers_verified"],
        "providers_total": summary["providers_total"],
        "todo_sites_total": summary["todo_sites_total"],
        "open_prs_total": progress["open_prs"]["total"],
        "open_prs_included": progress["open_prs"]["included"],
        "performance": progress["performance_latest"],
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Generate Sentinel's static progress dashboard.")
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--local", action="store_true", help="offline repository scan")
    mode.add_argument("--include-github-prs", action="store_true", help="also scan open GitHub PRs (gh / GITHUB_TOKEN)")
    parser.add_argument("--merge-history", type=Path, help="merge a previously published history.jsonl before writing")
    parser.add_argument("--out-dir", type=Path, default=DOCS_DIR, help="output directory (default: docs/)")
    args = parser.parse_args()

    started = time.perf_counter()
    progress = build_progress(include_prs=args.include_github_prs)

    out_dir: Path = args.out_dir
    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "progress.json").write_text(
        json.dumps(progress, indent=2, sort_keys=False) + "\n", encoding="utf-8", newline="\n"
    )
    merge_from = args.merge_history if args.merge_history and args.merge_history.is_file() else None
    history = update_history(out_dir / "history.jsonl", history_entry(progress), merge_from)
    page = render_html(progress, history)
    (out_dir / "progress.html").write_text(page, encoding="utf-8", newline="\n")
    page_bytes = len(page.encode("utf-8"))
    if page_bytes >= HTML_BUDGET_BYTES:
        log(f"progress.html is {page_bytes} B, exceeding the {HTML_BUDGET_BYTES} B (250 KB) budget")
        return 1

    summary = progress["summary"]
    elapsed = time.perf_counter() - started
    print(
        f"PROGRESS_OK commands {summary['functions_implemented']}/{summary['functions_total']} implemented"
        f" | domains {[d['total'] for d in progress['domains']]}"
        f" | providers {summary['providers_verified']}/{summary['providers_total']}"
        f" | todo_sites {summary['todo_sites_total']}"
        f" | open_prs {progress['open_prs']['total']}"
        f" | history {len(history)} pts | html {len(page.encode('utf-8'))} B | {elapsed:.3f}s"
    )
    for anomaly in progress["registry_anomalies"]:
        log(f"registry anomaly: {anomaly}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
