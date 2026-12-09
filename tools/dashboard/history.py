"""``docs/history.jsonl``: append-only, v1-compatible, de-duplicated per (git_sha, UTC day)."""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from .context import log
from .legacy import pct

# Fields embedded in the HTML per point (full entries stay in history.jsonl).
HTML_FIELDS = (
    "generated_at_utc",
    "git_sha",
    "pct_implemented",
    "specs_merged",
    "specs_total",
    "tests_static",
    "loc_total",
)
HTML_LIMIT = 365  # newest days charted in the page (one point per UTC day, render.daily_points); history.jsonl keeps every point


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


def merge_history(entries: list[dict[str, Any]], new_entry: dict[str, Any] | None) -> list[dict[str, Any]]:
    merged: dict[tuple[str, str], dict[str, Any]] = {}
    for entry in entries + ([new_entry] if new_entry else []):
        merged[history_key(entry)] = entry  # later entries win
    return sorted(merged.values(), key=lambda e: (str(e["generated_at_utc"]), str(e.get("git_sha", ""))))


def update_history(path: Path, new_entry: dict[str, Any], merge_from: Path | None) -> list[dict[str, Any]]:
    entries = read_history(path)
    if merge_from is not None:
        entries += read_history(merge_from)
    ordered = merge_history(entries, new_entry)
    path.write_text(
        "".join(json.dumps(e, sort_keys=True, separators=(",", ":")) + "\n" for e in ordered),
        encoding="utf-8",
        newline="\n",
    )
    return ordered


def history_entry(progress: dict[str, Any]) -> dict[str, Any]:
    summary = progress["summary"]
    total = summary["functions_total"]
    implemented_codes = {c["code"] for d in progress["domains"] for c in d["commands"] if c["status"] == "Implemented"}
    projected = implemented_codes | set(progress["open_prs"].get("projected_commands", []))
    return {
        # v1 fields (unchanged meaning)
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
        # v2 fields (SPEC-0019 4.3)
        "specs_merged": summary["specs_merged"],
        "specs_total": summary["specs_total"],
        "tests_static": summary["tests_static"],
        "loc_total": summary["loc_total"],
        "bench_within_budget": summary["bench_within_budget"],
        "bench_total": summary["bench_total"],
        "commits_total": summary["commits_total"],
    }
