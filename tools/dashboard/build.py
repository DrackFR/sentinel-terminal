"""Orchestration: run every collector (each isolated), assemble progress.json, write outputs."""

from __future__ import annotations

import argparse
import json
import time
from pathlib import Path
from typing import Any, Callable

from .code import collect_code, collect_deps, collect_tests, discover_units
from .context import Context, iso_utc, log, resolve_now
from .gallery import collect_gallery
from .github import (
    Budget,
    collect_ci,
    collect_live,
    collect_open_prs,
    default_fetcher,
    detect_repo,
    empty_live,
    empty_open_prs,
    open_prs_from_live,
    unavailable_ci,
)
from .gitlog import collect_git, empty_git
from .history import history_entry, update_history
from .ledger import empty_ledger, load_ledger
from .legacy import EXPECTED_DOMAIN_TOTALS, debt_targets, scan_commands, scan_debt, scan_perf_probes, scan_providers
from .render import render_html
from .specs import collect_specs, collect_waves, current_wave, enrich_benchmarks, review_stats

HTML_BUDGET_BYTES = 250 * 1024


def guarded(ctx: Context, name: str, fn: Callable[[], Any], fallback: Callable[[], Any]) -> Any:
    """Runs one collector; any unexpected failure becomes a collector_errors entry."""
    try:
        return fn()
    except Exception as exc:  # noqa: BLE001 - a failing optional collector must never fail the run
        ctx.error(name, f"collector crashed: {type(exc).__name__}: {exc}")
        return fallback()


def _health(ctx: Context, gates: list[dict[str, Any]], benches: list[dict[str, Any]], ci: dict[str, Any]) -> dict[str, Any]:
    reasons_fail, reasons_warn = [], []
    if gates:
        latest = max(gates, key=lambda g: str(g.get("at", "")))
        failed = sorted(k for k, v in latest.get("checks", {}).items() if v == "fail")
        if failed:
            reasons_fail.append(f"latest gate {latest.get('ref')} failed: {', '.join(failed)}")
    for wf in ci.get("workflows", []):
        # Only main decides health: a red run on a feature branch is the review loop working.
        on_main = [r for r in wf["runs"] if r.get("branch") in (None, "main")]
        last = next((r for r in on_main if r["conclusion"] not in ("in_progress", "cancelled", "skipped")), None)
        if last and last["conclusion"] != "success":
            reasons_fail.append(f"last {wf['name']} run on main concluded {last['conclusion']}")
    over = [b["name"] for b in benches if not b["within_budget"]]
    if over:
        reasons_warn.append(f"over budget: {', '.join(over)}")
    if ctx.errors:
        reasons_warn.append(f"{len(ctx.errors)} collector error(s)")
    if reasons_fail:
        return {"state": "fail", "label": "Attention required", "reasons": reasons_fail + reasons_warn}
    if reasons_warn:
        return {"state": "warn", "label": "Healthy with warnings", "reasons": reasons_warn}
    return {"state": "ok", "label": "All gates green", "reasons": []}


def build_progress(ctx: Context, include_prs: bool = False, local: bool = False) -> dict[str, Any]:
    repo = detect_repo(ctx)
    domains, anomalies = scan_commands(ctx)
    totals = [d["total"] for d in domains]
    if totals != EXPECTED_DOMAIN_TOTALS or sum(totals) != sum(EXPECTED_DOMAIN_TOTALS):
        raise SystemExit(f"catalog drift: domain totals {totals} != {EXPECTED_DOMAIN_TOTALS}")

    ledger = guarded(ctx, "ledger", lambda: load_ledger(ctx), empty_ledger)
    units = guarded(ctx, "code", lambda: discover_units(ctx), list)
    unit_paths = [(u["unit"], u["path"]) for u in units]
    git = guarded(ctx, "git", lambda: collect_git(ctx, unit_paths), lambda: empty_git("collector crashed"))

    # Network collectors share one budget: <= MAX_API_CALLS calls and DEADLINE_S seconds per build.
    fetch = None
    if ctx.network and not local:
        raw_fetch = ctx.fetcher if ctx.fetcher is not None else default_fetcher(ctx)
        fetch = Budget(raw_fetch) if raw_fetch is not None else None
    if local:
        live = empty_live("local mode (--local): live pull requests and branches are fetched by pages.yml")
    else:
        live = guarded(ctx, "github", lambda: collect_live(ctx, repo, fetch), lambda: empty_live("collector crashed"))
    specs = guarded(ctx, "specs", lambda: collect_specs(ctx, ledger, git, repo, live), list)
    waves = guarded(ctx, "specs", lambda: collect_waves(ledger, specs), list)
    review = guarded(ctx, "review", lambda: review_stats(specs), lambda: review_stats([]))
    benchmarks = guarded(ctx, "benchmarks", lambda: enrich_benchmarks(ledger["benchmarks"]), list)
    providers = guarded(ctx, "providers", lambda: scan_providers(ctx), list)
    members = [u["path"] for u in units if u["kind"] in ("crate", "app")]
    debt = guarded(ctx, "debt", lambda: scan_debt(ctx, debt_targets(members)), list)
    perf, perf_source = scan_perf_probes(ctx)
    code = guarded(
        ctx,
        "code",
        lambda: collect_code(ctx, units),
        lambda: {"languages": [], "units": [], "loc_by_language": {}, "loc_total": 0, "files_total": 0},
    )
    tests = guarded(
        ctx,
        "tests",
        lambda: collect_tests(ctx, units, ledger["gates"]),
        lambda: {"units": [], "by_kind": {"rust": 0, "rust_doctests": 0, "typescript": 0, "python": 0}, "total_static": 0, "last_verified": None},
    )
    deps = guarded(ctx, "deps", lambda: collect_deps(ctx, units), lambda: {"cargo_lock": None, "npm_lock": None, "crates": []})

    gallery = guarded(ctx, "gallery", lambda: collect_gallery(ctx), lambda: {"dir": "docs/screenshots", "items": [], "total": 0})
    if local:
        ci = unavailable_ci("local mode (--local): CI runs are fetched by pages.yml")
    else:
        ci = guarded(ctx, "ci", lambda: collect_ci(ctx, repo, fetch), lambda: unavailable_ci("collector crashed"))
    valid_codes = {cmd["code"] for d in domains for cmd in d["commands"]}
    if include_prs and ctx.network and live["available"]:
        open_prs = open_prs_from_live(live, valid_codes, repo)
    elif include_prs and ctx.network:
        open_prs = guarded(ctx, "open_prs", lambda: collect_open_prs(ctx, repo, valid_codes, fetch=fetch), empty_open_prs)
    else:
        open_prs = empty_open_prs()
    for pr in live["prs"]:
        pr.pop("body", None)  # used for SPEC-id matching only; never published
    if fetch is not None:
        live["api_calls_total"] = fetch.calls

    generated = iso_utc(ctx.now)
    specs_merged = sum(1 for s in specs if s["merged"])
    summary = {
        # v1 keys (unchanged meaning; providers_verified uses the SPEC-0019 contract-test rule)
        "functions_implemented": sum(d["implemented"] for d in domains),
        "functions_backend_only": sum(d["backend_only"] for d in domains),
        "functions_stub": sum(d["stub"] for d in domains),
        "functions_blocked_by_key": sum(d["blocked_by_key"] for d in domains),
        "functions_planned": sum(d["planned"] for d in domains),
        "functions_total": sum(totals),
        "providers_verified": sum(1 for p in providers if p["verified"]),
        "providers_total": len(providers),
        "todo_sites_total": sum(r["count"] for r in debt),
        # v2 additions
        "specs_merged": specs_merged,
        "specs_total": len(specs),
        "tests_static": tests["total_static"],
        "tests_last_verified": (tests.get("last_verified") or {}).get("tests_passed"),
        "loc_total": code["loc_total"],
        "bench_within_budget": sum(1 for b in benchmarks if b["within_budget"]),
        "bench_total": len(benchmarks),
        "commits_total": git["commits_total"],
        "prs_open": live["open_prs"] if live["available"] else None,
        "screenshots": gallery["total"],
    }
    progress: dict[str, Any] = {
        # ---- v1 (SPEC-0001) keys, same order and meaning ----
        "generated_at_utc": generated,
        "git_sha": ctx.git_sha(),
        "summary": summary,
        "domains": domains,
        "providers": providers,
        "todo_sites_by_crate": debt,
        "performance_latest": perf,
        "performance_source": perf_source,
        "open_prs": open_prs,
        "registry_anomalies": anomalies,
        # ---- v2 (SPEC-0019) keys ----
        "generated_at": generated,
        "generator": {"name": "tools/sentinel_progress.py", "version": _version()},
        "repo": repo,
        "ledger": {k: ledger.get(k) for k in ("present", "valid", "path", "schema_version", "updated_at")},
        "specs": specs,
        "waves": waves,
        "current_wave": current_wave(waves),
        "review": review,
        "benchmarks": benchmarks,
        "code": code,
        "tests": tests,
        "deps": deps,
        "git": git,
        "ci": ci,
        "github": live,
        "gallery": gallery,
        "decisions": ledger["decisions"],
        "open_risks": ledger["open_risks"],
        "ledger_gates": ledger["gates"],
    }
    progress["health"] = _health(ctx, ledger["gates"], benchmarks, ci)
    progress["collector_errors"] = list(ctx.errors)
    return progress


def _version() -> str:
    from . import GENERATOR_VERSION

    return GENERATOR_VERSION


def write_outputs(ctx: Context, progress: dict[str, Any], out_dir: Path, merge_from: Path | None) -> tuple[str, list[dict[str, Any]]]:
    out_dir.mkdir(parents=True, exist_ok=True)
    (out_dir / "progress.json").write_text(json.dumps(progress, indent=2) + "\n", encoding="utf-8", newline="\n")
    history = update_history(out_dir / "history.jsonl", history_entry(progress), merge_from)
    page = render_html(progress, history)
    (out_dir / "progress.html").write_text(page, encoding="utf-8", newline="\n")
    return page, history


def parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Generate Sentinel's static progress dashboard (SPEC-0001, SPEC-0019).")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--local", action="store_true", help="repository scan without the GitHub PR queue (v1 meaning)")
    mode.add_argument("--include-github-prs", action="store_true", help="also scan open GitHub PRs (gh / GITHUB_TOKEN)")
    parser.add_argument("--merge-history", type=Path, help="merge a previously published history.jsonl before writing")
    parser.add_argument("--repo", help="GitHub OWNER/NAME (default: $GITHUB_REPOSITORY or the origin remote)")
    parser.add_argument("--no-network", action="store_true", help="disable every GitHub collector (CI health, PR queue)")
    parser.add_argument("--out-dir", type=Path, help="output directory (default: <repo>/docs)")
    parser.add_argument("--root", type=Path, help=argparse.SUPPRESS)
    return parser.parse_args(argv)


def main(argv: list[str] | None = None, *, root: Path | None = None, now=None, env: dict[str, str] | None = None, fetcher=None) -> int:
    args = parse_args(argv)
    started = time.perf_counter()
    repo_root = (args.root or root or Path(__file__).resolve().parents[2]).resolve()
    ctx = Context(
        repo_root,
        now if now is not None else resolve_now(env),
        network=not args.no_network,
        repo=args.repo,
        env=env,
        fetcher=fetcher,
    )
    progress = build_progress(ctx, include_prs=args.include_github_prs, local=args.local)
    out_dir: Path = args.out_dir or (repo_root / "docs")
    merge_from = args.merge_history if args.merge_history and args.merge_history.is_file() else None
    page, history = write_outputs(ctx, progress, out_dir, merge_from)
    page_bytes = len(page.encode("utf-8"))
    if page_bytes >= HTML_BUDGET_BYTES:
        log(f"progress.html is {page_bytes} B, exceeding the {HTML_BUDGET_BYTES} B (250 KiB) budget")
        return 1

    s = progress["summary"]
    elapsed = time.perf_counter() - started
    for err in progress["collector_errors"]:
        log(f"collector {err['collector']}: {err['message']}")
    for anomaly in progress["registry_anomalies"]:
        log(f"registry anomaly: {anomaly}")
    print(
        f"PROGRESS_OK commands {s['functions_implemented']}/{s['functions_total']} implemented"
        f" | domains {[d['total'] for d in progress['domains']]}"
        f" | providers {s['providers_verified']}/{s['providers_total']}"
        f" | todo_sites {s['todo_sites_total']}"
        f" | open_prs {progress['open_prs']['total']}"
        f" | specs {s['specs_merged']}/{s['specs_total']}"
        f" | tests {s['tests_static']}"
        f" | loc {s['loc_total']}"
        f" | bench {s['bench_within_budget']}/{s['bench_total']}"
        f" | history {len(history)} pts | html {page_bytes} B | {elapsed:.3f}s"
    )
    return 0
