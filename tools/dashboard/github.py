"""Collector 7 (CI health) and the v1 open-PR queue. Network is optional and injectable.

A *fetcher* is any callable ``fetch(api_path) -> parsed JSON`` (``api_path`` like
``/repos/o/r/actions/workflows/ci.yml/runs?per_page=20``). Tests pass stubs; production
uses the REST API with ``GITHUB_TOKEN``/``GH_TOKEN`` or ``gh api`` when available.
"""

from __future__ import annotations

import json
import re
import shutil
import subprocess
import urllib.error
import urllib.request
from statistics import median
from typing import Any, Callable

from .context import Context, parse_iso

API_ROOT = "https://api.github.com"
CI_WORKFLOWS = (("ci", "ci.yml"), ("pages", "pages.yml"))
CI_RUNS = 20
AGENT_LABELS = ("agent:claude", "agent:codex", "agent:antigravity")
SPEC_RE = re.compile(r"SPEC-\d{4}", re.IGNORECASE)
FAILED_CHECKS = {"FAILURE", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE", "ERROR"}
NETWORK_ERRORS: tuple[type[BaseException], ...] = (
    RuntimeError,
    OSError,
    urllib.error.URLError,
    json.JSONDecodeError,
    KeyError,
    TypeError,
    ValueError,
    subprocess.SubprocessError,
)

Fetcher = Callable[[str], Any]


class Unavailable(RuntimeError):
    """No credentials/transport: the collector reports 'unavailable' instead of failing."""


def detect_repo(ctx: Context) -> str | None:
    if ctx.repo:
        return ctx.repo
    if ctx.env.get("GITHUB_REPOSITORY"):
        return ctx.env["GITHUB_REPOSITORY"]
    url = (ctx.git("remote", "get-url", "origin") or "").strip()
    match = re.search(r"github\.com[:/]([^/]+/[^/]+?)(?:\.git)?/?$", url)
    return match.group(1) if match else None


def rest_fetcher(token: str, timeout: float = 20.0) -> Fetcher:
    def fetch(path: str) -> Any:
        request = urllib.request.Request(
            API_ROOT + path,
            headers={
                "Accept": "application/vnd.github+json",
                "Authorization": f"Bearer {token}",
                "User-Agent": "sentinel-progress",
                "X-GitHub-Api-Version": "2022-11-28",
            },
        )
        with urllib.request.urlopen(request, timeout=timeout) as response:  # noqa: S310 - fixed https host
            return json.loads(response.read().decode("utf-8"))

    return fetch


def gh_fetcher(gh: str, root: str, timeout: float = 30.0) -> Fetcher:
    def fetch(path: str) -> Any:
        proc = subprocess.run(
            [gh, "api", path.lstrip("/")],
            cwd=root,
            capture_output=True,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            check=False,
        )
        if proc.returncode != 0:
            raise RuntimeError(proc.stderr.strip()[:200] or "gh api failed")
        return json.loads(proc.stdout or "null")

    return fetch


def default_fetcher(ctx: Context, which: Callable[[str], str | None] = shutil.which) -> Fetcher | None:
    token = ctx.env.get("GITHUB_TOKEN") or ctx.env.get("GH_TOKEN")
    if token:
        return rest_fetcher(token)
    gh = which("gh")
    if gh:
        return gh_fetcher(gh, str(ctx.root))
    return None


def unavailable_ci(reason: str) -> dict[str, Any]:
    return {"available": False, "reason": reason, "workflows": [], "runs_total": 0, "success_rate_pct": None, "median_duration_s": None}


def _run_row(raw: dict[str, Any]) -> dict[str, Any]:
    started = parse_iso(raw.get("run_started_at") or raw.get("created_at"))
    updated = parse_iso(raw.get("updated_at"))
    completed = raw.get("status") == "completed"
    duration = int((updated - started).total_seconds()) if completed and started and updated else None
    return {
        "id": raw.get("id"),
        "number": raw.get("run_number"),
        "name": raw.get("name"),
        "event": raw.get("event"),
        "status": raw.get("status"),
        "conclusion": raw.get("conclusion") if completed else "in_progress",
        "duration_s": duration if duration is None or duration >= 0 else None,
        "head_sha": str(raw.get("head_sha") or "")[:7],
        "started_at": started.strftime("%Y-%m-%dT%H:%M:%SZ") if started else None,
        "url": raw.get("html_url"),
    }


def _health(runs: list[dict[str, Any]]) -> tuple[float | None, float | None]:
    decided = [r for r in runs if r["conclusion"] in ("success", "failure", "timed_out", "startup_failure")]
    rate = round(100.0 * sum(1 for r in decided if r["conclusion"] == "success") / len(decided), 1) if decided else None
    durations = [r["duration_s"] for r in runs if isinstance(r["duration_s"], int)]
    return rate, (float(median(durations)) if durations else None)


def collect_ci(ctx: Context, repo: str | None, fetch: Fetcher | None) -> dict[str, Any]:
    if not ctx.network:
        return unavailable_ci("network collectors disabled (--no-network)")
    if not repo:
        ctx.error("ci", "cannot determine the GitHub repository (use --repo OWNER/NAME)")
        return unavailable_ci("repository unknown")
    if fetch is None:
        return unavailable_ci("no GITHUB_TOKEN/GH_TOKEN and no gh CLI")
    workflows = []
    all_runs: list[dict[str, Any]] = []
    for name, file in CI_WORKFLOWS:
        try:
            payload = fetch(f"/repos/{repo}/actions/workflows/{file}/runs?per_page={CI_RUNS}")
            raws = payload.get("workflow_runs", []) if isinstance(payload, dict) else []
        except NETWORK_ERRORS as exc:
            ctx.error("ci", f"{file}: {exc}")
            continue
        runs = [_run_row(r) for r in raws[:CI_RUNS] if isinstance(r, dict)]
        rate, med = _health(runs)
        all_runs.extend(runs)
        workflows.append(
            {
                "name": name,
                "file": file,
                "url": f"https://github.com/{repo}/actions/workflows/{file}",
                "runs": runs,
                "success_rate_pct": rate,
                "median_duration_s": med,
            }
        )
    if not workflows:
        return unavailable_ci("GitHub API request failed")
    rate, med = _health(all_runs)
    return {
        "available": True,
        "reason": None,
        "workflows": workflows,
        "runs_total": len(all_runs),
        "success_rate_pct": rate,
        "median_duration_s": med,
    }


# --------------------------------------------------------------------------- #
# Open PR queue (v1, --include-github-prs)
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


def fetch_prs_gh(ctx: Context, gh: str, repo: str | None) -> list[dict[str, Any]]:
    cmd = [
        gh, "pr", "list", "--state", "open", "--limit", "500",
        "--json", "number,title,body,headRefName,labels,mergeable,statusCheckRollup,url",
    ]
    if repo:
        cmd += ["--repo", repo]
    proc = subprocess.run(
        cmd, cwd=ctx.root, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=60, check=False
    )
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


def fetch_prs_rest(fetch: Fetcher, repo: str) -> list[dict[str, Any]]:
    api = f"/repos/{repo}"
    prs = []
    for pr in fetch(f"{api}/pulls?state=open&per_page=100"):
        detail = fetch(f"{api}/pulls/{pr['number']}")
        runs = fetch(f"{api}/commits/{pr['head']['sha']}/check-runs?per_page=100")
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


def collect_open_prs(
    ctx: Context, repo: str | None, valid_codes: set[str], which: Callable[[str], str | None] = shutil.which
) -> dict[str, Any]:
    try:
        gh = which("gh")
        token = ctx.env.get("GITHUB_TOKEN") or ctx.env.get("GH_TOKEN")
        if ctx.fetcher is not None and repo:
            prs = fetch_prs_rest(ctx.fetcher, repo)
        elif gh:
            prs = fetch_prs_gh(ctx, gh, repo)
        elif repo and token:
            prs = fetch_prs_rest(rest_fetcher(token), repo)
        elif repo:
            raise RuntimeError("neither `gh` nor GITHUB_TOKEN/GH_TOKEN is available")
        else:
            raise RuntimeError("cannot determine GitHub repository")
    except NETWORK_ERRORS as exc:
        ctx.error("open_prs", f"open PR scan failed, publishing without PR data: {exc}")
        data = empty_open_prs()
        data["error"] = str(exc)[:300]
        return data
    data = classify_prs(prs, valid_codes)
    data["source"] = f"github:{repo}" if repo else "github"
    return data
