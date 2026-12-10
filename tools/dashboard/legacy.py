"""v1 scanners (SPEC-0001 section 4.5), retained: commands, providers, tech debt, SLA probes."""

from __future__ import annotations

import json
import re
from pathlib import Path
from typing import Any

from .context import TOML_ERRORS, Context, log, parse_toml

SCAN_ROOTS = ("crates", "apps")
STATUSES = ("Implemented", "BackendOnly", "Stub", "BlockedByKey", "Planned")

# (display name, annotation identifier, [(code, aliases)]) -- SPEC-0001 section 4.4.
CATALOG: list[tuple[str, str, list[tuple[str, tuple[str, ...]]]]] = [
    (
        "Core & Navigation",
        "CoreNavigation",
        [(c, ()) for c in ("CMD", "WS", "HELP", "SET", "KEYS", "CONNECT", "ENT", "SECF", "AL", "NOTE", "CALC", "CHANGE",
                                   "FAV", "RTN", "SNAP", "CLOCK", "IMPORT", "XL", "FLDS", "HOME", "TV", "IB", "MT5")],
    ),
    (
        "Equities & Fundamentals",
        "EquitiesFundamentals",
        [
            ("DES", ()), ("FA", ()), ("EQS", ()), ("ERN", ()), ("EM", ()), ("EE", ()),
            ("EEG", ()), ("CF", ()), ("HDS", ("OWN",)), ("ANR", ()), ("DVD", ("DIV",)), ("SI", ()),
            ("SPLC", ()), ("EVT", ()), ("GICS", ()), ("RA", ()), ("STAT", ()), ("KPI", ()),
            ("SEGM", ()), ("OWNN", ()), ("COMP", ()), ("FDMT", ()), ("MGMT", ()), ("FH", ()), ("INS", ()),
            ("FHLD", ()), ("FHLDU", ()), ("RELS", ()), ("IDS", ()), ("CNPJ", ()), ("RATG", ()), ("BANKS", ()),
            ("GOVC", ()), ("CO2", ()), ("SKPI", ()), ("SETOR", ()), ("EST", ()), ("MODL", ()), ("ERNM", ()),
            ("WACC", ()), ("DCF", ()), ("DCFMC", ()), ("FFLD", ()), ("SCORE", ()),
        ],
    ),
    (
        "Charting & Quant Stats",
        "ChartingQuantStats",
        [
            ("G", ()), ("GIP", ("GIP5",)), ("GN", ()), ("HMS", ()), ("HP", ()),
            ("BETA", ()), ("HRH", ()), ("GV", ()), ("GR", ()), ("GG", ()), ("GRID", ()),
            ("GLIB", ()), ("SEAS", ()), ("CIX", ()), ("CORR", ()), ("CORM", ()), ("REG", ()), ("SDIAG", ()),
            ("DRAW", ()), ("VOLS", ()), ("ANOM", ()), ("EVTS", ()), ("FCST", ()), ("BENCH", ()), ("NEFIN", ()),
            ("FAMA", ()), ("FCTR", ()), ("TSCR", ()), ("RRG", ()), ("RMAP", ()), ("REGM", ()), ("PAIR", ()),
            ("HYPO", ()), ("OBT", ()),
        ],
    ),
    (
        "Market Surveillance & Macro",
        "MarketSurveillanceMacro",
        [
            ("QM", ()), ("WL", ()), ("FOCUS", ()), ("MOST", ("MOV",)), ("IMAP", ("HMAP",)),
            ("WEI", ()), ("WEIF", ()), ("MKT", ()), ("GC", ()), ("WIRP", ()), ("GTM", ()),
            ("MECO", ("ECO",)), ("CENB", ()), ("COT", ()), ("MAP", ()),
            ("BRDTH", ()), ("GMM", ()), ("DSET", ()), ("FII", ()), ("FIIS", ()), ("FIIM", ()), ("FUND", ()),
            ("FUNDS", ()), ("FFLOW", ()), ("FSCR", ()), ("FCOMP", ()), ("ICOMP", ()), ("MEMB", ()), ("CROWD", ()),
            ("SWAP", ()), ("BOND", ()), ("TD", ()), ("DEB", ()), ("AUCT", ()), ("CRED", ()), ("CRPR", ()),
            ("TERMP", ()), ("TRACE", ()), ("LIQ", ()), ("FLOW", ()), ("FEDS", ()), ("CYCL", ()), ("NOWC", ()),
            ("WMA", ()), ("ECFC", ()), ("BECO", ()), ("FEDM", ()), ("ALT", ()), ("FORM", ()), ("BAS", ()),
        ],
    ),
    (
        "Derivatives, FX & Crypto/Perps",
        "DerivativesFxCryptoPerps",
        [
            ("OMON", ("VOMON",)), ("OVD", ()), ("OVME", ()), ("DOM", ()), ("TAS", ()),
            ("FX", ("FXIP", "FXG")), ("GLCO", ("CO",)), ("FG", ()), ("HYPE", ("PERP",)), ("CRYP", ()), ("ALLQ", ()),
            ("COMM", ()), ("CT", ()), ("CFVL", ()), ("FUTOPT", ()), ("OPTA", ()), ("VXC", ()), ("DEFI", ()),
            ("DVOL", ()), ("USD", ()), ("FXFC", ()), ("FXFM", ()), ("FRD", ()), ("BRMFX", ()), ("SDRV", ()),
            ("YASQ", ()), ("CDSW", ()), ("SWPM", ()), ("OPOS", ()),
        ],
    ),
    (
        "News, Events & Predictions",
        "NewsEventsPredictions",
        [
            ("N", ()), ("TOP", ()), ("TREND", ()), ("ECAL", ()), ("TRAN", ("CALL",)),
            ("IPO", ()), ("HALT", ()), ("POLY", ()), ("KALSHI", ()), ("GEO", ()),
            ("MNA", ()), ("ALTD", ()), ("ATTN", ()), ("REGS", ()), ("SMF", ()), ("BI", ()), ("BNEF", ()),
            ("NSIG", ()), ("ALRT", ()), ("PRED", ()),
        ],
    ),
    (
        "SQuant & AI Cockpit",
        "SQuantAiCockpit",
        [
            ("QNT", ()), ("WIDGETS", ()), ("NASK", ()), ("MATRIX", ()),
            ("KPI_EXT", ()), ("MCP", ()), ("PORT", ("PRTU",)), ("JRNL", ()),
            ("ALOC", ()), ("VTGT", ()), ("PLAN", ()), ("LOOK", ()), ("RMSI", ()), ("RMST", ()), ("UDF", ()),
            ("AIOD", ()), ("BRIEF", ()), ("WATCH", ()), ("RPT", ()),
        ],
    ),
]
EXPECTED_DOMAIN_TOTALS = [23, 44, 34, 50, 29, 20, 19]
# Pre-SPEC-0011 names of the 7th domain (BQuant -> SQuant rename); both resolve to the same domain.
DOMAIN_ALIASES = {"BQuantAiCockpit": "SQuantAiCockpit", "BQuant & AI Cockpit": "SQuant & AI Cockpit"}

# metric key -> (label, unit, SLA ceiling or None)
PERF_METRICS: list[tuple[str, str, str, float | None]] = [
    ("duckdb_p95_ms", "DuckDB analytical query p95", "ms", None),
    ("arrow_ipc_100k_ms", "Arrow IPC 100k OHLCV bars", "ms", 8.33),
    ("ram_12_panels_mb", "RAM, 12 active panels", "MB", 1500.0),
    ("webview_frame_p95_ms", "WebView frame time p95", "ms", 16.67),
    ("binary_size_mb", "Desktop binary / bundle size", "MB", 50.0),
]

CMD_ATTR_RE = re.compile(r"#\s*\[\s*sentinel_cmd\s*\((.*?)\)\s*\]", re.DOTALL)
KV_RE = re.compile(r"(\w+)\s*=\s*\"([^\"]*)\"")
TEST_FN_RE = re.compile(r"\bfn\s+(cmd_[a-z0-9_]+)\s*\(")


def split_comment(line: str) -> tuple[str, str]:
    """Naively splits a Rust line into (code, comment) at the first ``//``."""
    idx = line.find("//")
    if idx < 0:
        return line, ""
    return line[:idx], line[idx:]


def strip_comments(source: str) -> str:
    source = re.sub(r"/\*.*?\*/", lambda m: "\n" * m.group(0).count("\n"), source, flags=re.DOTALL)
    return "\n".join(split_comment(line)[0] for line in source.splitlines())


def pct(part: float, whole: float) -> float:
    return round(100.0 * part / whole, 2) if whole else 0.0


# --------------------------------------------------------------------------- #
# Commands
# --------------------------------------------------------------------------- #


def scan_commands(ctx: Context) -> tuple[list[dict[str, Any]], list[str]]:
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
    rust_files = ctx.iter_files(SCAN_ROOTS, (".rs",))

    codes_longest_first = sorted(by_code, key=len, reverse=True)
    for path in rust_files:
        if "tests" not in Path(ctx.rel(path)).parts:
            continue
        for fn_name in TEST_FN_RE.findall(strip_comments(ctx.read_text(path))):
            for code in codes_longest_first:
                prefix = f"cmd_{code.lower()}"
                if fn_name == prefix or fn_name.startswith(prefix + "_"):
                    by_code[code]["has_integration_test"] = True
                    break

    for path in rust_files:
        source = ctx.read_text(path)
        if "sentinel_cmd" not in source:
            continue
        code_only = strip_comments(source)
        for match in CMD_ATTR_RE.finditer(code_only):
            fields = dict(KV_RE.findall(match.group(1)))
            line_no = code_only.count("\n", 0, match.start()) + 1
            where = f"{ctx.rel(path)}:{line_no}"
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
            if domain is not None and DOMAIN_ALIASES.get(domain, domain) not in domain_of[code]:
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
# Providers (SPEC-0019 4.2.8: verified = manifest parses AND a matching contract test exists)
# --------------------------------------------------------------------------- #

PROVIDERS_ROOT = "crates/sentinel-providers"
PROVIDER_TESTS_ROOT = "crates/sentinel-providers/tests"


def contract_test_files(ctx: Context) -> list[Path]:
    return [p for p in ctx.walk(PROVIDER_TESTS_ROOT) if p.suffix == ".rs" and "contract" in p.stem.lower()]


def matching_contract_tests(provider_id: str, tests: list[Path], ctx: Context) -> list[str]:
    """Contract test files whose name contains the manifest id as a ``_``/``-`` delimited token."""
    pid = provider_id.strip().lower()
    if not pid:
        return []
    token = re.compile(rf"(?:^|[_\-]){re.escape(pid)}(?:[_\-]|$)")
    return [ctx.rel(p) for p in tests if token.search(p.stem.lower())]


def _rate_limit_text(rate: Any) -> str:
    if not isinstance(rate, dict):
        return ""
    kind = str(rate.get("kind") or rate.get("strategy") or "").replace("_", " ")
    req, per, burst = rate.get("requests"), rate.get("per_seconds"), rate.get("burst")
    parts = [kind] if kind else []
    if req is not None and per is not None:
        parts.append(f"{req}/{per}s")
    if burst is not None:
        parts.append(f"burst {burst}")
    return " · ".join(parts)


def _provider_tier(manifest: dict[str, Any], rel_path: str) -> str:
    explicit = manifest.get("tier") or manifest.get("plan")
    if explicit:
        return str(explicit)
    parts = rel_path.split("/")
    if "src" in parts:
        idx = parts.index("src")
        group = parts[idx + 1] if idx + 2 < len(parts) - 1 else ""
        if group in {"official", "stream", "global"}:
            return group
    return "vendor"


def scan_providers(ctx: Context) -> list[dict[str, Any]]:
    tests = contract_test_files(ctx)
    providers: list[dict[str, Any]] = []
    for path in ctx.walk(PROVIDERS_ROOT):
        if path.name != "provider.toml":
            continue
        rel_path = ctx.rel(path)
        try:
            manifest = parse_toml(ctx.read_text(path))
        except TOML_ERRORS as exc:
            providers.append(
                {
                    "id": path.parent.name,
                    "manifest": rel_path,
                    "error": str(exc)[:200],
                    "parses": False,
                    "verified": False,
                    "contract_tests": [],
                }
            )
            continue
        provider_id = str(manifest.get("id", path.parent.name))
        protocols = manifest.get("protocols", [])
        matched = matching_contract_tests(provider_id, tests, ctx)
        rate = manifest.get("rate_limit")
        byok = bool(manifest.get("byok_required", False))
        providers.append(
            {
                "id": provider_id,
                "manifest": rel_path,
                "region": str(manifest.get("region", "")),
                "protocols": [str(p) for p in protocols] if isinstance(protocols, list) else [str(protocols)],
                "asset_classes": [str(a) for a in manifest.get("asset_classes", []) or []],
                "pit_vintages": bool(manifest.get("pit_vintages", False)),
                "byok_required": byok,
                "auth": "BYOK" if byok else "none",
                "tier": _provider_tier(manifest, rel_path),
                "rate_limit": rate if isinstance(rate, dict) else None,
                "rate_limit_text": _rate_limit_text(rate),
                "parses": True,
                "contract_tests": matched,
                "verified": bool(matched),
            }
        )
    providers.sort(key=lambda p: p["id"])
    return providers


# --------------------------------------------------------------------------- #
# Technical debt (per crate, discovered dynamically)
# --------------------------------------------------------------------------- #


def debt_targets(members: list[str]) -> list[tuple[str, str]]:
    """``crates/<x>`` -> ``<x>``; ``apps/<app>/...`` collapses to ``apps/<app>`` (v1 rows)."""
    targets: list[tuple[str, str]] = []
    for member in members:
        parts = member.strip("/").split("/")
        if parts[0] == "apps" and len(parts) >= 2:
            label = root = f"apps/{parts[1]}"
        else:
            label, root = parts[-1], member.strip("/")
        if (label, root) not in targets:
            targets.append((label, root))
    return targets


def scan_debt(ctx: Context, targets: list[tuple[str, str]]) -> list[dict[str, Any]]:
    rows: list[dict[str, Any]] = []
    for crate, root in targets:
        counts = {"todo": 0, "unimplemented": 0, "fixme_perf": 0, "ignored_tests": 0}
        for path in ctx.iter_files((root,), (".rs",)):
            text = re.sub(r"/\*.*?\*/", "", ctx.read_text(path), flags=re.DOTALL)
            for line in text.splitlines():
                code, comment = split_comment(line)
                counts["todo"] += len(re.findall(r"\btodo!\s*\(", code))
                counts["unimplemented"] += len(re.findall(r"\bunimplemented!\s*\(", code))
                counts["ignored_tests"] += len(re.findall(r"#\s*\[\s*ignore\b", code))
                counts["fixme_perf"] += len(re.findall(r"FIXME\(perf\)", comment))
        rows.append({"crate": crate, "count": counts["todo"] + counts["unimplemented"], **counts})
    return rows


# --------------------------------------------------------------------------- #
# v1 runtime SLA probes (benchmark JSON artifact)
# --------------------------------------------------------------------------- #


def scan_perf_probes(ctx: Context) -> tuple[dict[str, float], str | None]:
    perf = {key: 0.0 for key, *_ in PERF_METRICS}
    candidates = []
    if ctx.env.get("SENTINEL_BENCH_JSON"):
        candidates.append(Path(ctx.env["SENTINEL_BENCH_JSON"]))
    candidates.append(ctx.root / "target" / "sentinel-bench" / "latest.json")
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
        return perf, ctx.rel(path)
    return perf, None
