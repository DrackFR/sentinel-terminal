"""Collector 6: git activity (``git log`` only; never fetches, never mutates)."""

from __future__ import annotations

import datetime as dt
import re
from collections import Counter
from typing import Any

from .context import Context

SPEC_ID_RE = re.compile(r"SPEC-\d{4}", re.IGNORECASE)
MERGE_SPEC_RE = re.compile(r"\bmerge\s+(SPEC-\d{4})\b", re.IGNORECASE)
# GitHub PR merges: "Merge pull request #3 from owner/feat/spec-0019-progress-dashboard-v2".
PR_MERGE_RE = re.compile(r"^Merge pull request #\d+ from [^/\s]+/(?P<branch>\S+)", re.IGNORECASE)
# "feat/spec-0019-..." -> 0019; "docs/spec-0025-0026-..." -> 0025 and 0026 (several only for docs/).
PR_BRANCH_RE = re.compile(r"^(?P<kind>feat|fix|perf|docs)/spec-(?P<ids>\d{4}(?:-\d{4})*)-", re.IGNORECASE)
CONVENTIONAL_RE = re.compile(r"^(?P<type>[a-z]+)(?:\((?P<scope>[^)]*)\))?(?P<bang>!)?:\s*(?P<rest>.*)$", re.IGNORECASE)
COAUTHOR_RE = re.compile(r"^\s*co-authored-by:\s*(?P<name>[^<\n]+?)\s*(?:<(?P<email>[^>\n]*)>)?\s*$", re.IGNORECASE | re.MULTILINE)
SKIP_CI_RE = re.compile(r"\s*\[skip ci\]\s*$", re.IGNORECASE)

ACTIVITY_DAYS = 60
CHURN_DAYS = 30
RECENT_COMMITS = 25

FIELD = "\x1f"
RECORD = "\x1e"
LOG_FORMAT = f"{RECORD}%H{FIELD}%h{FIELD}%P{FIELD}%ct{FIELD}%aN{FIELD}%s{FIELD}%b{FIELD}"


def model_family(name: str) -> str:
    """``Claude Opus 5.5`` -> ``Claude Opus``; drops version tokens and bracketed tags."""
    cleaned = re.sub(r"\[[^\]]*\]|\([^)]*\)", " ", name)
    words = [w for w in cleaned.split() if not re.fullmatch(r"v?\d+(?:[.\-]\d+)*[a-z]?", w, re.IGNORECASE)]
    return " ".join(words) or name.strip() or "unknown"


def parse_conventional(subject: str) -> dict[str, Any]:
    clean = SKIP_CI_RE.sub("", subject).strip()
    match = CONVENTIONAL_RE.match(clean)
    if not match:
        kind = "merge" if clean.lower().startswith("merge ") else "other"
        return {"type": kind, "scope": None, "summary": clean, "breaking": False}
    return {
        "type": match.group("type").lower(),
        "scope": (match.group("scope") or "").strip() or None,
        "summary": match.group("rest").strip(),
        "breaking": bool(match.group("bang")),
    }


def _pr_spec_branch(subject: str) -> tuple[str, list[str]] | None:
    """``(kind, spec ids)`` for a GitHub PR merge of a ``<kind>/spec-NNNN[-NNNN...]-`` branch, else ``None``."""
    pr = PR_MERGE_RE.match(subject.strip())
    if not pr:
        return None
    branch = PR_BRANCH_RE.match(pr.group("branch"))
    if not branch:
        return None
    return branch.group("kind").lower(), [f"SPEC-{n}" for n in branch.group("ids").split("-")]


def merged_specs(subject: str) -> list[str]:
    """Spec ids IMPLEMENTED by a merge subject: ``merge SPEC-XXXX`` or a PR merge of a feat/fix/perf spec branch.

    A ``docs/`` branch only lands spec text (the spec was approved, not implemented): see ``approved_specs``.
    A code branch naming several specs credits its first spec alone.
    """
    match = MERGE_SPEC_RE.search(subject)
    if match:
        return [match.group(1).upper()]
    parsed = _pr_spec_branch(subject)
    if not parsed or parsed[0] == "docs":
        return []
    return parsed[1][:1]


def approved_specs(subject: str) -> list[str]:
    """Spec ids whose TEXT was approved by a PR merge of a ``docs/spec-NNNN[-NNNN...]-`` branch (each one named)."""
    if MERGE_SPEC_RE.search(subject):
        return []
    parsed = _pr_spec_branch(subject)
    return parsed[1] if parsed and parsed[0] == "docs" else []


def _numstat_path(raw: str) -> str:
    """Resolves git rename notation (``a/{b => c}/d`` or ``b => c``) to the new path."""
    if "=>" not in raw:
        return raw
    braced = re.sub(r"\{[^{}]*?=>\s*([^{}]*)\}", r"\1", raw)
    if "=>" in braced:
        braced = braced.split("=>", 1)[1]
    return re.sub(r"/{2,}", "/", braced.strip())


def parse_log(text: str) -> list[dict[str, Any]]:
    commits: list[dict[str, Any]] = []
    for record in text.split(RECORD):
        if not record.strip():
            continue
        parts = record.split(FIELD)
        if len(parts) < 8:
            continue
        sha, short, parents, ctime, author, subject, body, numstat = parts[:8]
        files: list[tuple[str, int, int]] = []
        for line in numstat.strip("\n").splitlines():
            cols = line.split("\t")
            if len(cols) != 3:
                continue
            added = int(cols[0]) if cols[0].isdigit() else 0
            removed = int(cols[1]) if cols[1].isdigit() else 0
            files.append((_numstat_path(cols[2]), added, removed))
        try:
            when = dt.datetime.fromtimestamp(int(ctime), tz=dt.timezone.utc)
        except ValueError:
            continue
        commits.append(
            {
                "sha": sha,
                "short": short,
                "parents": parents.split(),
                "at": when,
                "author": author,
                "subject": subject,
                "body": body,
                "files": files,
            }
        )
    return commits


def unit_for_path(path: str, units: list[tuple[str, str]]) -> str:
    best, best_len = "other", -1
    for label, root in units:
        root = root.rstrip("/")
        if (path == root or path.startswith(root + "/")) and len(root) > best_len:
            best, best_len = label, len(root)
    return best


def empty_git(reason: str) -> dict[str, Any]:
    return {
        "available": False,
        "reason": reason,
        "shallow": False,
        "commits_total": 0,
        "merges_total": 0,
        "first_commit_at": None,
        "last_commit_at": None,
        "per_day": [],
        "commits_last_30d": 0,
        "spec_merges": {},
        "spec_approvals": {},
        "commits_per_spec": {},
        "merges_per_spec": {},
        "churn_30d": [],
        "types": [],
        "scopes": [],
        "attribution": {"families": [], "models": [], "ai_commits": 0, "unattributed_commits": 0, "ai_share_pct": 0.0},
        "recent": [],
    }


def collect_git(ctx: Context, units: list[tuple[str, str]]) -> dict[str, Any]:
    if ctx.git("rev-parse", "--git-dir") is None:
        ctx.error("git", "not a git repository (or git unavailable); activity widgets disabled")
        return empty_git("git unavailable")
    shallow = (ctx.git("rev-parse", "--is-shallow-repository") or "").strip() == "true"
    raw = ctx.git("log", "HEAD", "--no-color", "--no-renames", f"--format={LOG_FORMAT}", "--numstat")
    if raw is None:
        ctx.error("git", "git log failed (empty repository?)")
        data = empty_git("git log failed")
        data["shallow"] = shallow
        return data
    commits = parse_log(raw)
    data = empty_git("")
    data.update({"available": True, "reason": None, "shallow": shallow})
    if shallow:
        ctx.error("git", "shallow clone: git history is truncated (pages.yml must check out with fetch-depth: 0)")
    if not commits:
        return data

    now = ctx.now
    today = now.date()
    data["commits_total"] = len(commits)
    data["merges_total"] = sum(1 for c in commits if len(c["parents"]) > 1)
    data["first_commit_at"] = min(c["at"] for c in commits).strftime("%Y-%m-%dT%H:%M:%SZ")
    data["last_commit_at"] = max(c["at"] for c in commits).strftime("%Y-%m-%dT%H:%M:%SZ")

    per_day = Counter(c["at"].date() for c in commits)
    days = [today - dt.timedelta(days=offset) for offset in range(ACTIVITY_DAYS - 1, -1, -1)]
    data["per_day"] = [{"date": d.isoformat(), "commits": per_day.get(d, 0)} for d in days]
    window_30 = now - dt.timedelta(days=CHURN_DAYS)
    data["commits_last_30d"] = sum(1 for c in commits if window_30 <= c["at"] <= now)

    spec_merges: dict[str, dict[str, Any]] = {}
    spec_approvals: dict[str, dict[str, Any]] = {}
    merges_per_spec: Counter[str] = Counter()
    commits_per_spec: Counter[str] = Counter()
    for commit in commits:
        text = f"{commit['subject']}\n{commit['body']}"
        for spec in {s.upper() for s in SPEC_ID_RE.findall(text)}:
            commits_per_spec[spec] += 1
            if len(commit["parents"]) > 1:
                merges_per_spec[spec] += 1
        if len(commit["parents"]) > 1:
            for spec in merged_specs(commit["subject"]):
                # git log lists newest first; keep the earliest merge as the landing commit.
                spec_merges[spec] = {"commit": commit["short"], "at": commit["at"].strftime("%Y-%m-%dT%H:%M:%SZ")}
            for spec in approved_specs(commit["subject"]):
                # docs/ merges land spec text only: approval, never implementation.
                spec_approvals[spec] = {"commit": commit["short"], "at": commit["at"].strftime("%Y-%m-%dT%H:%M:%SZ")}
    data["spec_merges"] = dict(sorted(spec_merges.items()))
    data["spec_approvals"] = dict(sorted(spec_approvals.items()))
    data["merges_per_spec"] = dict(sorted(merges_per_spec.items()))
    data["commits_per_spec"] = dict(sorted(commits_per_spec.items()))

    churn: dict[str, list[int]] = {}
    for commit in commits:
        if len(commit["parents"]) > 1 or not (window_30 <= commit["at"] <= now):
            continue
        for path, added, removed in commit["files"]:
            bucket = churn.setdefault(unit_for_path(path, units), [0, 0, 0])
            bucket[0] += added
            bucket[1] += removed
            bucket[2] += 1
    order = {label: i for i, (label, _) in enumerate(units)}
    data["churn_30d"] = [
        {"unit": unit, "added": v[0], "removed": v[1], "file_changes": v[2]}
        for unit, v in sorted(churn.items(), key=lambda kv: (order.get(kv[0], len(order)), kv[0]))
    ]

    types: Counter[str] = Counter()
    scopes: Counter[str] = Counter()
    for commit in commits:
        conv = parse_conventional(commit["subject"])
        types[conv["type"]] += 1
        if conv["scope"]:
            scopes[conv["scope"]] += 1
    data["types"] = [{"type": t, "count": n} for t, n in sorted(types.items(), key=lambda kv: (-kv[1], kv[0]))]
    data["scopes"] = [{"scope": s, "count": n} for s, n in sorted(scopes.items(), key=lambda kv: (-kv[1], kv[0]))]

    families: Counter[str] = Counter()
    models: Counter[str] = Counter()
    ai_commits = 0
    for commit in commits:
        names = sorted({m.group("name").strip() for m in COAUTHOR_RE.finditer(commit["body"])})
        if names:
            ai_commits += 1
        for name in names:
            models[name] += 1
        for family in sorted({model_family(n) for n in names}):
            families[family] += 1
    unattributed = len(commits) - ai_commits
    data["attribution"] = {
        "families": [{"family": f, "commits": n} for f, n in sorted(families.items(), key=lambda kv: (-kv[1], kv[0]))],
        "models": [{"model": m, "commits": n} for m, n in sorted(models.items(), key=lambda kv: (-kv[1], kv[0]))],
        "ai_commits": ai_commits,
        "unattributed_commits": unattributed,
        "ai_share_pct": round(100.0 * ai_commits / len(commits), 1),
    }

    recent = []
    for commit in commits[:RECENT_COMMITS]:
        conv = parse_conventional(commit["subject"])
        recent.append(
            {
                "sha": commit["short"],
                "type": conv["type"],
                "scope": conv["scope"],
                "summary": conv["summary"],
                "subject": commit["subject"],
                "date": commit["at"].strftime("%Y-%m-%dT%H:%M:%SZ"),
                "merge": len(commit["parents"]) > 1,
                "skip_ci": bool(SKIP_CI_RE.search(commit["subject"])),
            }
        )
    data["recent"] = recent
    return data
