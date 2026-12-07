"""Collector 2: Spec documents reconciled with the ledger and git; waves, review, benchmarks."""

from __future__ import annotations

import re
from statistics import mean
from typing import Any

from .context import Context

SPEC_FILE_RE = re.compile(r"^SPEC-(\d{4})(?:-.*)?\.md$", re.IGNORECASE)
TITLE_RE = re.compile(r"^#\s*(SPEC-\d{4})\s*:\s*(.+?)\s*$", re.MULTILINE)
HEADER_RE = re.compile(r"^-\s*\*\*(?P<key>[^*]+?):\*\*\s*(?P<value>.*)$", re.MULTILINE)
AMENDMENT_RE = re.compile(r"Amendment\s+A(\d+)")
AMENDMENT_DATE_RE = re.compile(r"Amendment\s+A\d+[^\n]{0,60}?(\d{4}-\d{2}-\d{2})")
CRITERIA_RE = re.compile(r"^\s*[-*]\s+\[( |x|X)\]", re.MULTILINE)
WAVE_RE = re.compile(r"\bWave\s+(\d+)\b", re.IGNORECASE)
TICKED_RE = re.compile(r"`([^`]+)`")

STATUS_ORDER = ["merged", "in_review", "correction", "blocked", "in_progress", "drafting", "planned"]
STATUS_LABEL = {
    "merged": "merged",
    "in_review": "in review",
    "correction": "correction",
    "blocked": "blocked",
    "in_progress": "in progress",
    "drafting": "drafting",
    "planned": "planned",
}


def short_title(title: str) -> str:
    """``Cargo Workspace Foundation, Guardrails, ...`` -> ``Cargo Workspace Foundation``."""
    text = re.sub(r"`", "", title)
    text = re.split(r"\s+[—–-]\s+|,\s+|\s+\(", text, maxsplit=1)[0]
    return text.strip(" .:")


def _section(text: str, number: int) -> str:
    match = re.search(rf"^##\s+{number}\.[^\n]*\n(?P<body>.*?)(?=^##\s|\Z)", text, flags=re.MULTILINE | re.DOTALL)
    return match.group("body") if match else ""


def parse_spec_doc(text: str, filename: str, size: int) -> dict[str, Any]:
    title_match = TITLE_RE.search(text)
    headers = {m.group("key").strip().lower(): m.group("value").strip() for m in HEADER_RE.finditer(text[:4000])}
    status_raw = headers.get("status", "")
    ticked = TICKED_RE.search(status_raw)
    wave_text = TICKED_RE.sub(lambda m: m.group(1), headers.get("execution wave", "")).strip()
    # "Out-of-band tooling (... Wave 2 close-out ...)" mentions a wave but belongs to none.
    wave_match = WAVE_RE.match(wave_text)
    subsystems_raw = headers.get("target subsystem(s)", headers.get("target subsystem", ""))
    subsystems = TICKED_RE.findall(subsystems_raw) or [s.strip() for s in subsystems_raw.split(",") if s.strip()]
    amendments = sorted({int(n) for n in AMENDMENT_RE.findall(text)})
    amendment_dates = sorted(set(AMENDMENT_DATE_RE.findall(text)))
    criteria = CRITERIA_RE.findall(_section(text, 7))
    spec_id = title_match.group(1).upper() if title_match else filename[:9].upper()
    title = title_match.group(2).strip() if title_match else filename
    return {
        "id": spec_id,
        "title": title,
        "short_title": short_title(title),
        "file": f"specs/{filename}",
        "doc_status": (ticked.group(1) if ticked else status_raw).strip(),
        "doc_wave": int(wave_match.group(1)) if wave_match else None,
        "wave_text": wave_text,
        "subsystems": [s.strip() for s in subsystems],
        "amendments": len(amendments),
        "amendment_last": amendment_dates[-1] if amendment_dates else None,
        "criteria_total": len(criteria),
        "criteria_done": sum(1 for c in criteria if c.lower() == "x"),
        "size_bytes": size,
    }


def scan_spec_docs(ctx: Context) -> list[dict[str, Any]]:
    docs = []
    spec_dir = ctx.root / "specs"
    if not spec_dir.is_dir():
        ctx.error("specs", "specs/ directory not found")
        return docs
    for path in sorted(spec_dir.iterdir()):
        if not path.is_file() or not SPEC_FILE_RE.match(path.name):
            continue
        raw = path.read_bytes()
        docs.append(parse_spec_doc(raw.decode("utf-8", errors="replace"), path.name, len(raw)))
    return docs


def _blank_spec(spec_id: str) -> dict[str, Any]:
    return {
        "id": spec_id,
        "title": None,
        "short_title": None,
        "file": None,
        "doc_status": None,
        "doc_wave": None,
        "wave_text": "",
        "subsystems": [],
        "amendments": 0,
        "amendment_last": None,
        "criteria_total": 0,
        "criteria_done": 0,
        "size_bytes": 0,
    }


def _live_links(spec_id: str, live: dict[str, Any] | None) -> tuple[dict[str, Any] | None, dict[str, Any] | None]:
    """The spec's PR (open first, else the latest merged) and branch, matched by ``feat/spec-XXXX-*``."""
    if not live or not live.get("available"):
        return None, None
    prs = [p for p in live.get("prs", []) if p.get("spec") == spec_id]
    open_prs = [p for p in prs if p["state"] == "open"]
    pr = (open_prs or prs or [None])[0]
    branches = [b for b in live.get("branches", []) if b.get("spec") == spec_id]
    branch = branches[0] if branches else None
    pr_link = (
        {k: pr.get(k) for k in ("number", "url", "state", "draft", "checks", "branch", "updated_at", "merged_at")}
        if pr
        else None
    )
    branch_link = {k: branch.get(k) for k in ("name", "sha", "last_commit_at", "subject", "stale")} if branch else None
    return pr_link, branch_link


SHA_RE = re.compile(r"^[0-9a-f]{7,40}$", re.IGNORECASE)


def _is_ancestor(ctx: Context, sha: Any) -> bool:
    """True when the ledger-recorded merge commit ``sha`` is an ancestor of (or equal to) HEAD."""
    if not isinstance(sha, str) or not SHA_RE.match(sha):
        return False
    return ctx.git("merge-base", "--is-ancestor", sha, "HEAD") is not None


def collect_specs(
    ctx: Context, ledger: dict[str, Any], git_data: dict[str, Any], repo: str | None, live: dict[str, Any] | None = None
) -> list[dict[str, Any]]:
    docs = {d["id"]: d for d in scan_spec_docs(ctx)}
    ledger_specs = {str(s["id"]).upper(): s for s in ledger.get("specs", [])}
    merges: dict[str, dict[str, Any]] = git_data.get("spec_merges", {}) or {}
    approvals: dict[str, dict[str, Any]] = git_data.get("spec_approvals", {}) or {}
    git_complete = bool(git_data.get("available")) and not git_data.get("shallow")
    commits_per_spec = git_data.get("commits_per_spec", {}) or {}

    specs = []
    for spec_id in sorted(set(docs) | set(ledger_specs)):
        base = dict(docs.get(spec_id) or _blank_spec(spec_id))
        entry = ledger_specs.get(spec_id, {})
        ledger_status = entry.get("status")
        git_merge = merges.get(spec_id)
        approval = approvals.get(spec_id)
        status = ledger_status or "planned"
        merge_commit = entry.get("merge_commit")
        merged_at = entry.get("merged_at")
        if not git_merge and ledger_status == "merged" and _is_ancestor(ctx, merge_commit):
            # The ledger's recorded merge commit is reachable from HEAD: that is proof enough.
            git_merge = {"commit": str(merge_commit), "at": merged_at}
        if git_merge:
            if ledger_status and ledger_status != "merged":
                ctx.error(
                    "specs",
                    f"{spec_id}: ledger status '{ledger_status}' but merge commit {git_merge['commit']} is on this branch; git wins",
                )
            status = "merged"
            merge_commit = merge_commit or git_merge["commit"]
            merged_at = merged_at or git_merge["at"]
        elif ledger_status == "merged" and git_complete:
            ctx.error(
                "specs",
                f"{spec_id}: ledger says merged but no merge commit for it (a 'merge {spec_id}' subject, a spec-branch "
                "PR merge, or the ledger's merge_commit) is on this branch; git wins (shown as in review)",
            )
            status = "in_review"
        wave = entry.get("wave") if "wave" in entry else base["doc_wave"]
        rounds = sorted(entry.get("rounds") or [], key=lambda r: r.get("round", 0))
        if status == "in_review" and rounds and rounds[-1]["verdict"] == "REQUEST_CHANGES":
            status = "correction"
        pr, branch = _live_links(spec_id, live)
        on_branch = status != "merged" and (
            (pr is not None and pr["state"] == "open") or (branch is not None and not branch["stale"])
        )
        status_label = STATUS_LABEL.get(status, status)
        if on_branch and status in ("planned", "drafting", "in_progress"):
            # Live GitHub data beats a lagging ledger: work is visibly happening on a branch.
            status, status_label = "in_progress", "in progress on branch"
        title = base["title"]
        url = f"https://github.com/{repo}/blob/main/{base['file']}" if repo and base["file"] else None
        base.update(
            {
                "status": status,
                "status_label": status_label,
                "pr": pr,
                "branch": branch,
                "live_on_branch": on_branch,
                "ledger_status": ledger_status,
                "wave": wave,
                "merged": status == "merged",
                "merge_commit": merge_commit if status == "merged" else None,
                "merged_at": merged_at if status == "merged" else None,
                # A docs/ branch merge landed the spec text: approved, not implemented (the ledger keeps the status).
                "spec_approved_commit": approval["commit"] if approval else None,
                "spec_approved_at": approval["at"] if approval else None,
                "implementer_models": [m for m in entry.get("implementer_models") or [] if m != "not_recorded"],
                "reviewer_models": [m for m in entry.get("reviewer_models") or [] if m != "not_recorded"],
                "rounds": rounds,
                "note": entry.get("note"),
                "url": url,
                "in_ledger": bool(entry),
                "on_disk": base["file"] is not None,
                "commits": commits_per_spec.get(spec_id, 0),
                "title": title,
            }
        )
        specs.append(base)
    return specs


def collect_waves(ledger: dict[str, Any], specs: list[dict[str, Any]]) -> list[dict[str, Any]]:
    by_id = {s["id"]: s for s in specs}
    waves: list[dict[str, Any]] = []
    if ledger.get("waves"):
        for wave in sorted(ledger["waves"], key=lambda w: w["id"]):
            members = [str(s).upper() for s in wave.get("specs", [])]
            for spec in specs:
                if spec["wave"] == wave["id"] and spec["id"] not in members:
                    members.append(spec["id"])
            waves.append(
                {
                    "id": wave["id"],
                    "name": wave.get("name", f"Wave {wave['id']}"),
                    "mode": wave.get("mode", ""),
                    "status": wave["status"],
                    "specs": members,
                }
            )
    else:  # derive from the documents
        numbers = sorted({s["wave"] for s in specs if isinstance(s["wave"], int)})
        for number in numbers:
            members = [s["id"] for s in specs if s["wave"] == number]
            merged = all(by_id[m]["merged"] for m in members)
            started = any(by_id[m]["status"] not in ("planned", "drafting") for m in members)
            waves.append(
                {
                    "id": number,
                    "name": f"Wave {number}",
                    "mode": "",
                    "status": "done" if merged else "in_progress" if started else "planned",
                    "specs": members,
                }
            )
    for wave in waves:
        known = [by_id[s] for s in wave["specs"] if s in by_id]
        wave["merged"] = sum(1 for s in known if s["merged"])
        wave["total"] = len(wave["specs"])
    return waves


def current_wave(waves: list[dict[str, Any]]) -> dict[str, Any] | None:
    for status in ("in_progress", "planned"):
        for wave in waves:
            if wave["status"] == status:
                return wave
    return waves[-1] if waves else None


def review_stats(specs: list[dict[str, Any]]) -> dict[str, Any]:
    reviewed = [s for s in specs if any(r["verdict"] != "PENDING" for r in s["rounds"])]
    first_pass = [s for s in reviewed if s["rounds"][0]["verdict"] == "APPROVE"]
    approved_rounds = []
    rescued = []
    by_round: dict[int, dict[str, Any]] = {}
    by_reviewer: dict[str, dict[str, Any]] = {}
    blocking_total = 0
    unrecorded = 0
    for spec in specs:
        rounds = spec["rounds"]
        approve_idx = next((i for i, r in enumerate(rounds) if r["verdict"] == "APPROVE"), None)
        if approve_idx is not None:
            approved_rounds.append(approve_idx + 1)
            prior = rounds[:approve_idx]
            if any(re.search(r"\bblocked\b|human", str(r.get("note", "")), re.IGNORECASE) for r in prior):
                rescued.append(spec["id"])
        for rnd in rounds:
            bucket = by_round.setdefault(rnd["round"], {"round": rnd["round"], "blocking": 0, "rounds": 0, "approvals": 0})
            if rnd["verdict"] != "PENDING":
                bucket["rounds"] += 1
            if rnd["verdict"] == "APPROVE":
                bucket["approvals"] += 1
            blocking = rnd.get("blocking")
            if isinstance(blocking, int):
                bucket["blocking"] += blocking
                blocking_total += blocking
            elif rnd["verdict"] == "REQUEST_CHANGES":
                unrecorded += 1
            reviewer = rnd.get("reviewer")
            if not reviewer:
                models = spec["reviewer_models"]
                reviewer = models[0] if len(models) == 1 else "not recorded"
            if rnd["verdict"] == "PENDING":
                continue
            rev = by_reviewer.setdefault(reviewer, {"model": reviewer, "rounds": 0, "blocking": 0, "approvals": 0})
            rev["rounds"] += 1
            rev["blocking"] += blocking if isinstance(blocking, int) else 0
            rev["approvals"] += 1 if rnd["verdict"] == "APPROVE" else 0
    series = [
        {
            "spec": s["id"],
            "rounds": [
                {"round": r["round"], "verdict": r["verdict"], "blocking": r.get("blocking"), "commit": r.get("commit")}
                for r in s["rounds"]
            ],
        }
        for s in specs
        if s["rounds"]
    ]
    return {
        "specs_reviewed": len(reviewed),
        "first_pass_approvals": len(first_pass),
        "first_pass_rate_pct": round(100.0 * len(first_pass) / len(reviewed), 1) if reviewed else None,
        "approved_specs": len(approved_rounds),
        "mean_rounds_to_approval": round(mean(approved_rounds), 2) if approved_rounds else None,
        "blocking_total": blocking_total,
        "blocking_unrecorded_rounds": unrecorded,
        "rounds_total": sum(b["rounds"] for b in by_round.values()),
        "pending_rounds": sum(1 for s in specs for r in s["rounds"] if r["verdict"] == "PENDING"),
        "rescued_by_human": len(rescued),
        "rescued_specs": rescued,
        "blocked_now": sum(1 for s in specs if s["status"] == "blocked"),
        "by_round": [by_round[k] for k in sorted(by_round)],
        "by_reviewer": sorted(by_reviewer.values(), key=lambda r: (-r["blocking"], r["model"])),
        "series": series,
    }


UNIT_TO_NS = {"ns": 1.0, "us": 1e3, "ms": 1e6, "s": 1e9}


def enrich_benchmarks(items: list[dict[str, Any]]) -> list[dict[str, Any]]:
    out = []
    for item in items:
        value, budget = float(item["value"]), float(item["budget"])
        ratio = value / budget if budget > 0 else 0.0
        out.append(
            {
                "spec": item.get("spec"),
                "name": item["name"],
                "stat": item["stat"],
                "value": value,
                "unit": item["unit"],
                "budget": budget,
                "measured_at": item.get("measured_at"),
                "scope": item["scope"],
                "proxy": bool(item.get("proxy", False)),
                "ratio": round(ratio, 6),
                "headroom_pct": round(100.0 * (1.0 - ratio), 2),
                "within_budget": value <= budget,
                "near_budget": value <= budget and ratio >= 0.85,
            }
        )
    return out
