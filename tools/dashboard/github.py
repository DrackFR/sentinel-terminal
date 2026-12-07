"""GitHub collectors: CI health (4.2.7), live PRs / branches, and the v1 open-PR queue.

Network is optional and injectable. A *fetcher* is any callable
``fetch(api_path, body=None) -> parsed JSON``: ``api_path`` is a REST path such as
``/repos/o/r/actions/workflows/ci.yml/runs?per_page=20`` (GET) or ``/graphql`` with a
JSON ``body`` (POST). Tests pass stubs; production uses the REST API with
``GITHUB_TOKEN``/``GH_TOKEN`` or ``gh api`` when available. Every call goes through a
:class:`Budget` (at most ``MAX_API_CALLS`` calls and ``DEADLINE_S`` seconds per build).
"""

from __future__ import annotations

import datetime as dt
import json
import re
import shutil
import subprocess
import time
import urllib.error
import urllib.request
from statistics import median
from typing import Any, Callable

from .context import Context, iso_utc, parse_iso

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

Fetcher = Callable[..., Any]

MAX_API_CALLS = 28
DEADLINE_S = 50.0
REQUEST_TIMEOUT_S = 15.0
LIVE_PRS = 30
RECENT_MERGED_DAYS = 14
RECENT_MERGED_MAX = 12
BRANCH_PREFIXES = ("feat/", "fix/", "perf/")
BRANCHES_MAX = 20
STALE_BRANCH_DAYS = 14
REST_BRANCH_COMMITS = 8
REST_PR_CHECKS = 6
BRANCH_SPEC_RE = re.compile(r"^(?:feat|fix|perf)/spec-(\d{4})(?:[-_/]|$)", re.IGNORECASE)


class Unavailable(RuntimeError):
    """No credentials/transport: the collector reports 'unavailable' instead of failing."""


class Budget:
    """Wraps a fetcher with a hard per-build call cap and wall-clock deadline."""

    def __init__(
        self,
        fetch: Fetcher,
        max_calls: int = MAX_API_CALLS,
        deadline_s: float = DEADLINE_S,
        clock: Callable[[], float] = time.monotonic,
    ) -> None:
        self._fetch = fetch
        self.max_calls = max_calls
        self.deadline_s = deadline_s
        self._clock = clock
        self._start = clock()
        self.calls = 0

    def __call__(self, path: str, body: Any = None) -> Any:
        if self.calls >= self.max_calls:
            raise Unavailable(f"GitHub API budget of {self.max_calls} calls per build exhausted")
        if self._clock() - self._start > self.deadline_s:
            raise Unavailable(f"GitHub API deadline of {self.deadline_s:.0f} s per build exceeded")
        self.calls += 1
        return self._fetch(path) if body is None else self._fetch(path, body)


def detect_repo(ctx: Context) -> str | None:
    if ctx.repo:
        return ctx.repo
    if ctx.env.get("GITHUB_REPOSITORY"):
        return ctx.env["GITHUB_REPOSITORY"]
    url = (ctx.git("remote", "get-url", "origin") or "").strip()
    match = re.search(r"github\.com[:/]([^/]+/[^/]+?)(?:\.git)?/?$", url)
    return match.group(1) if match else None


def rest_fetcher(token: str, timeout: float = REQUEST_TIMEOUT_S) -> Fetcher:
    def fetch(path: str, body: Any = None) -> Any:
        headers = {
            "Accept": "application/vnd.github+json",
            "Authorization": f"Bearer {token}",
            "User-Agent": "sentinel-progress",
            "X-GitHub-Api-Version": "2022-11-28",
        }
        data = None
        if body is not None:
            data = json.dumps(body).encode("utf-8")
            headers["Content-Type"] = "application/json"
        request = urllib.request.Request(API_ROOT + path, data=data, headers=headers, method="POST" if data else "GET")
        with urllib.request.urlopen(request, timeout=timeout) as response:  # noqa: S310 - fixed https host
            return json.loads(response.read().decode("utf-8"))

    return fetch


def gh_fetcher(gh: str, root: str, timeout: float = REQUEST_TIMEOUT_S * 2) -> Fetcher:
    def fetch(path: str, body: Any = None) -> Any:
        cmd = [gh, "api", path.lstrip("/")]
        if body is not None:
            cmd += ["--input", "-"]
        proc = subprocess.run(
            cmd,
            cwd=root,
            input=None if body is None else json.dumps(body),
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
        "branch": raw.get("head_branch"),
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
# Live pull requests and branches (GraphQL in one call; bounded REST fallback)
# --------------------------------------------------------------------------- #

LIVE_QUERY = """
query($owner: String!, $name: String!, $prs: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequests(first: $prs, states: [OPEN, MERGED], orderBy: {field: UPDATED_AT, direction: DESC}) {
      nodes {
        number title url body isDraft state createdAt updatedAt mergedAt
        headRefName baseRefName additions deletions mergeable
        author { login }
        labels(first: 12) { nodes { name } }
        commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
      }
    }
    refs(refPrefix: "refs/heads/", first: 100, orderBy: {field: TAG_COMMIT_DATE, direction: DESC}) {
      nodes {
        name
        target { ... on Commit { abbreviatedOid committedDate messageHeadline } }
        associatedPullRequests(first: 1, orderBy: {field: UPDATED_AT, direction: DESC}) {
          nodes { number url state isDraft }
        }
      }
    }
  }
}
""".strip()

CHECK_STATES = {
    "SUCCESS": "success",
    "FAILURE": "failure",
    "ERROR": "failure",
    "PENDING": "pending",
    "EXPECTED": "pending",
}


def empty_live(reason: str) -> dict[str, Any]:
    return {"available": False, "reason": reason, "source": None, "api_calls": 0, "prs": [], "branches": [], "open_prs": 0, "merged_recent": 0}


def spec_of_branch(branch: str) -> str | None:
    match = BRANCH_SPEC_RE.match(branch or "")
    return f"SPEC-{match.group(1)}" if match else None


def _iso(value: Any) -> str | None:
    parsed = parse_iso(value)
    return iso_utc(parsed) if parsed else None


def _pr_row(
    number: Any,
    title: Any,
    url: Any,
    branch: Any,
    base: Any,
    author: Any,
    labels: list[str],
    draft: Any,
    state: str,
    checks: str | None,
    additions: Any,
    deletions: Any,
    created: Any,
    updated: Any,
    merged: Any,
    body: Any,
    conflict: bool,
) -> dict[str, Any]:
    branch = str(branch or "")
    return {
        "number": number,
        "title": str(title or ""),
        "url": url,
        "branch": branch,
        "base": base,
        "author": author,
        "labels": sorted(labels),
        "draft": bool(draft),
        "state": state,
        "checks": checks,
        "additions": additions if isinstance(additions, int) else None,
        "deletions": deletions if isinstance(deletions, int) else None,
        "created_at": _iso(created),
        "updated_at": _iso(updated),
        "merged_at": _iso(merged),
        "spec": spec_of_branch(branch),
        "conflict": conflict,
        "body": str(body or ""),
    }


def _graphql_live(fetch: Fetcher, repo: str) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    owner, name = repo.split("/", 1)
    payload = fetch("/graphql", {"query": LIVE_QUERY, "variables": {"owner": owner, "name": name, "prs": LIVE_PRS}})
    if not isinstance(payload, dict):
        raise ValueError("GraphQL response is not an object")
    if payload.get("errors"):
        first = payload["errors"][0]
        raise RuntimeError(f"GraphQL error: {first.get('message') if isinstance(first, dict) else first}")
    repository = (payload.get("data") or {}).get("repository")
    if not isinstance(repository, dict):
        raise RuntimeError("GraphQL response has no repository (token scope?)")
    prs = []
    for node in (repository.get("pullRequests") or {}).get("nodes") or []:
        if not isinstance(node, dict):
            continue
        commits = (node.get("commits") or {}).get("nodes") or []
        rollup = ((commits[0].get("commit") or {}).get("statusCheckRollup") or {}) if commits else {}
        prs.append(
            _pr_row(
                node.get("number"),
                node.get("title"),
                node.get("url"),
                node.get("headRefName"),
                node.get("baseRefName"),
                (node.get("author") or {}).get("login"),
                [str(lbl.get("name", "")) for lbl in (node.get("labels") or {}).get("nodes") or [] if isinstance(lbl, dict)],
                node.get("isDraft"),
                str(node.get("state") or "").lower(),
                CHECK_STATES.get(str(rollup.get("state") or "").upper()) if rollup else None,
                node.get("additions"),
                node.get("deletions"),
                node.get("createdAt"),
                node.get("updatedAt"),
                node.get("mergedAt"),
                node.get("body"),
                node.get("mergeable") == "CONFLICTING",
            )
        )
    branches = []
    for node in (repository.get("refs") or {}).get("nodes") or []:
        if not isinstance(node, dict):
            continue
        target = node.get("target") or {}
        assoc = ((node.get("associatedPullRequests") or {}).get("nodes") or [None])[0]
        branches.append(
            {
                "name": str(node.get("name") or ""),
                "sha": target.get("abbreviatedOid"),
                "last_commit_at": _iso(target.get("committedDate")),
                "subject": target.get("messageHeadline"),
                "pr": (
                    {"number": assoc.get("number"), "url": assoc.get("url"), "state": str(assoc.get("state") or "").lower(), "draft": bool(assoc.get("isDraft"))}
                    if isinstance(assoc, dict)
                    else None
                ),
            }
        )
    return prs, branches


def _rest_live(fetch: Fetcher, repo: str) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    api = f"/repos/{repo}"
    prs = []
    raws = fetch(f"{api}/pulls?state=all&sort=updated&direction=desc&per_page={LIVE_PRS}")
    checks_left = REST_PR_CHECKS
    for raw in raws if isinstance(raws, list) else []:
        if not isinstance(raw, dict):
            continue
        state = "merged" if raw.get("merged_at") else str(raw.get("state") or "")
        if state == "closed":
            continue
        head = raw.get("head") or {}
        checks = None
        if state == "open" and checks_left > 0 and head.get("sha"):
            checks_left -= 1
            try:
                runs = fetch(f"{api}/commits/{head['sha']}/check-runs?per_page=50").get("check_runs", [])
                conclusions = {str(r.get("conclusion") or r.get("status") or "").upper() for r in runs if isinstance(r, dict)}
                checks = (
                    "failure" if conclusions & FAILED_CHECKS
                    else "pending" if conclusions & {"QUEUED", "IN_PROGRESS", "PENDING", "WAITING"}
                    else "success" if conclusions
                    else None
                )
            except NETWORK_ERRORS:
                checks = None
        prs.append(
            _pr_row(
                raw.get("number"),
                raw.get("title"),
                raw.get("html_url"),
                head.get("ref"),
                (raw.get("base") or {}).get("ref"),
                (raw.get("user") or {}).get("login"),
                [str(lbl.get("name", "")) for lbl in raw.get("labels") or [] if isinstance(lbl, dict)],
                raw.get("draft"),
                state,
                checks,
                None,
                None,
                raw.get("created_at"),
                raw.get("updated_at"),
                raw.get("merged_at"),
                raw.get("body"),
                False,
            )
        )
    by_branch = {}
    for pr in prs:
        by_branch.setdefault(pr["branch"], pr)
    branches = []
    raw_branches = fetch(f"{api}/branches?per_page=100")
    names = [b for b in raw_branches if isinstance(b, dict) and str(b.get("name", "")).startswith(BRANCH_PREFIXES)] if isinstance(raw_branches, list) else []
    for i, raw in enumerate(names):
        sha = str((raw.get("commit") or {}).get("sha") or "")
        when, subject = None, None
        if i < REST_BRANCH_COMMITS and sha:
            try:
                commit = (fetch(f"{api}/commits/{sha}") or {}).get("commit") or {}
                when = _iso((commit.get("committer") or {}).get("date"))
                subject = str(commit.get("message") or "").split("\n", 1)[0]
            except NETWORK_ERRORS:
                pass
        pr = by_branch.get(raw["name"])
        branches.append(
            {
                "name": raw["name"],
                "sha": sha[:7] or None,
                "last_commit_at": when,
                "subject": subject,
                "pr": {"number": pr["number"], "url": pr["url"], "state": pr["state"], "draft": pr["draft"]} if pr else None,
            }
        )
    return prs, branches


def _select_live(ctx: Context, prs: list[dict[str, Any]], branches: list[dict[str, Any]]) -> tuple[list[dict[str, Any]], list[dict[str, Any]]]:
    horizon = ctx.now - dt.timedelta(days=RECENT_MERGED_DAYS)
    open_prs = sorted((p for p in prs if p["state"] == "open"), key=lambda p: (p["updated_at"] or "", p["number"] or 0), reverse=True)
    merged = [p for p in prs if p["state"] == "merged" and (parse_iso(p["merged_at"]) or horizon) > horizon]
    merged = sorted(merged, key=lambda p: (p["merged_at"] or "", p["number"] or 0), reverse=True)[:RECENT_MERGED_MAX]
    stale = ctx.now - dt.timedelta(days=STALE_BRANCH_DAYS)
    active = []
    for branch in branches:
        if not branch["name"].startswith(BRANCH_PREFIXES):
            continue
        when = parse_iso(branch["last_commit_at"])
        active.append(
            {
                **branch,
                "kind": branch["name"].split("/", 1)[0],
                "spec": spec_of_branch(branch["name"]),
                "stale": bool(when and when < stale),
            }
        )
    active.sort(key=lambda b: (b["last_commit_at"] or "", b["name"]), reverse=True)
    return open_prs + merged, active[:BRANCHES_MAX]


def collect_live(ctx: Context, repo: str | None, fetch: Fetcher | None) -> dict[str, Any]:
    """Open and recently merged PRs plus active feat/fix/perf branches (network, optional)."""
    if not ctx.network:
        return empty_live("network collectors disabled (--no-network)")
    if not repo or "/" not in repo:
        return empty_live("repository unknown")
    if fetch is None:
        return empty_live("no GITHUB_TOKEN/GH_TOKEN and no gh CLI")
    calls_before = getattr(fetch, "calls", 0)
    source = "graphql"
    try:
        prs, branches = _graphql_live(fetch, repo)
    except NETWORK_ERRORS as exc:
        ctx.error("github", f"GraphQL query failed, falling back to REST: {exc}")
        source = "rest"
        try:
            prs, branches = _rest_live(fetch, repo)
        except NETWORK_ERRORS as exc2:
            ctx.error("github", f"REST fallback failed: {exc2}")
            data = empty_live("GitHub API request failed")
            data["api_calls"] = getattr(fetch, "calls", 0) - calls_before
            return data
    selected, active = _select_live(ctx, prs, branches)
    return {
        "available": True,
        "reason": None,
        "source": source,
        "api_calls": getattr(fetch, "calls", 0) - calls_before,
        "prs": selected,
        "branches": active,
        "open_prs": sum(1 for p in selected if p["state"] == "open"),
        "merged_recent": sum(1 for p in selected if p["state"] == "merged"),
    }


def open_prs_from_live(live: dict[str, Any], valid_codes: set[str], repo: str | None) -> dict[str, Any]:
    """The v1 open-PR queue classification, derived from live data (no extra API calls)."""
    prs = [
        {
            "number": p["number"],
            "title": p["title"],
            "body": p.get("body", ""),
            "branch": p["branch"],
            "labels": p["labels"],
            "conflict": p.get("conflict", False),
            "ci_failed": p.get("checks") == "failure",
            "url": p["url"] or "",
        }
        for p in live["prs"]
        if p["state"] == "open"
    ]
    data = classify_prs(prs, valid_codes)
    data["source"] = f"github:{repo}" if repo else "github"
    return data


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
    ctx: Context,
    repo: str | None,
    valid_codes: set[str],
    which: Callable[[str], str | None] = shutil.which,
    fetch: Fetcher | None = None,
) -> dict[str, Any]:
    try:
        gh = which("gh")
        token = ctx.env.get("GITHUB_TOKEN") or ctx.env.get("GH_TOKEN")
        if ctx.fetcher is not None and repo:
            prs = fetch_prs_rest(fetch if fetch is not None else ctx.fetcher, repo)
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
