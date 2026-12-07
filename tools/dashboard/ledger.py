"""Collector 1: the Architect-maintained ``docs/ledger.json`` (schema v1, SPEC-0019 4.2.1).

Invalid items are dropped one by one and reported, so a single typo never blanks the
page; a missing or unparsable ledger yields an empty (but well-formed) ledger.
"""

from __future__ import annotations

import json
from pathlib import Path
from typing import Any

from .context import Context

LEDGER_PATH = "docs/ledger.json"

WAVE_STATUSES = {"done", "in_progress", "planned"}
SPEC_STATUSES = {"merged", "in_review", "correction", "blocked", "planned", "drafting", "in_progress"}
VERDICTS = {"APPROVE", "REQUEST_CHANGES", "PENDING"}
BENCH_STATS = {"p95", "median", "mean"}
BENCH_UNITS = {"ns", "us", "ms", "s", "MB"}
BENCH_SCOPES = {"main", "branch"}
SEVERITIES = {"high", "medium", "low"}
DECIDERS = {"human", "architect"}
CHECK_STATES = {"pass", "fail"}


def empty_ledger() -> dict[str, Any]:
    return {
        "present": False,
        "valid": False,
        "path": LEDGER_PATH,
        "schema_version": None,
        "updated_at": None,
        "waves": [],
        "specs": [],
        "benchmarks": [],
        "gates": [],
        "decisions": [],
        "open_risks": [],
    }


def _is_num(value: Any) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def _is_str_list(value: Any) -> bool:
    return isinstance(value, list) and all(isinstance(v, str) for v in value)


def _check_wave(item: dict[str, Any]) -> str | None:
    if not isinstance(item.get("id"), int) or isinstance(item.get("id"), bool):
        return "id must be an integer"
    if not isinstance(item.get("name"), str):
        return "name must be a string"
    if item.get("status") not in WAVE_STATUSES:
        return f"status {item.get('status')!r} not in {sorted(WAVE_STATUSES)}"
    if not _is_str_list(item.get("specs", [])):
        return "specs must be a list of spec ids"
    return None


def _check_round(rnd: Any) -> str | None:
    if not isinstance(rnd, dict):
        return "round must be an object"
    if not isinstance(rnd.get("round"), int):
        return "round.round must be an integer"
    if rnd.get("verdict") not in VERDICTS:
        return f"round verdict {rnd.get('verdict')!r} not in {sorted(VERDICTS)}"
    blocking = rnd.get("blocking")
    if blocking is not None and (not isinstance(blocking, int) or isinstance(blocking, bool) or blocking < 0):
        return "round.blocking must be a non-negative integer or null"
    return None


def _check_spec(item: dict[str, Any]) -> str | None:
    if not isinstance(item.get("id"), str) or not item["id"].upper().startswith("SPEC-"):
        return "id must look like SPEC-XXXX"
    wave = item.get("wave")
    if wave is not None and (not isinstance(wave, int) or isinstance(wave, bool)):
        return "wave must be an integer or null"
    if item.get("status") not in SPEC_STATUSES:
        return f"status {item.get('status')!r} not in {sorted(SPEC_STATUSES)}"
    for key in ("implementer_models", "reviewer_models"):
        if key in item and item[key] is not None and not _is_str_list(item[key]):
            return f"{key} must be a list of strings"
    rounds = item.get("rounds")
    if rounds is not None:
        if not isinstance(rounds, list):
            return "rounds must be a list"
        for rnd in rounds:
            problem = _check_round(rnd)
            if problem:
                return problem
    return None


def _check_benchmark(item: dict[str, Any]) -> str | None:
    if not isinstance(item.get("name"), str) or not item["name"]:
        return "name must be a non-empty string"
    if item.get("stat") not in BENCH_STATS:
        return f"stat {item.get('stat')!r} not in {sorted(BENCH_STATS)}"
    if item.get("unit") not in BENCH_UNITS:
        return f"unit {item.get('unit')!r} not in {sorted(BENCH_UNITS)}"
    if not _is_num(item.get("value")) or not _is_num(item.get("budget")):
        return "value and budget must be numbers"
    if item.get("scope") not in BENCH_SCOPES:
        return f"scope {item.get('scope')!r} not in {sorted(BENCH_SCOPES)}"
    if not isinstance(item.get("proxy", False), bool):
        return "proxy must be a boolean"
    return None


def _check_gate(item: dict[str, Any]) -> str | None:
    checks = item.get("checks")
    if not isinstance(checks, dict) or any(v not in CHECK_STATES for v in checks.values()):
        return "checks must map names to pass|fail"
    passed = item.get("tests_passed")
    if passed is not None and (not isinstance(passed, int) or isinstance(passed, bool)):
        return "tests_passed must be an integer"
    if not isinstance(item.get("at"), str):
        return "at must be a timestamp string"
    return None


def _check_decision(item: dict[str, Any]) -> str | None:
    if item.get("by") not in DECIDERS:
        return f"by {item.get('by')!r} not in {sorted(DECIDERS)}"
    if not isinstance(item.get("text"), str) or not isinstance(item.get("date"), str):
        return "date and text must be strings"
    return None


def _check_risk(item: dict[str, Any]) -> str | None:
    if item.get("severity") not in SEVERITIES:
        return f"severity {item.get('severity')!r} not in {sorted(SEVERITIES)}"
    if not isinstance(item.get("text"), str):
        return "text must be a string"
    return None


SECTIONS = (
    ("waves", _check_wave),
    ("specs", _check_spec),
    ("benchmarks", _check_benchmark),
    ("gates", _check_gate),
    ("decisions", _check_decision),
    ("open_risks", _check_risk),
)


def validate_ledger(raw: Any) -> tuple[dict[str, Any], list[str]]:
    """Returns (normalized ledger, problems). Never raises."""
    ledger = empty_ledger()
    problems: list[str] = []
    if not isinstance(raw, dict):
        return ledger, ["ledger root must be a JSON object"]
    ledger["present"] = True
    if raw.get("schema_version") != 1:
        problems.append(f"unsupported schema_version {raw.get('schema_version')!r} (expected 1)")
        return ledger, problems
    ledger["schema_version"] = 1
    ledger["updated_at"] = raw.get("updated_at") if isinstance(raw.get("updated_at"), str) else None
    if ledger["updated_at"] is None:
        problems.append("updated_at missing or not a string")
    for key, check in SECTIONS:
        items = raw.get(key, [])
        if not isinstance(items, list):
            problems.append(f"{key} must be a list")
            continue
        for index, item in enumerate(items):
            problem = "must be an object" if not isinstance(item, dict) else check(item)
            if problem:
                label = item.get("id") or item.get("name") if isinstance(item, dict) else None
                problems.append(f"{key}[{index}]{f' ({label})' if label else ''}: {problem}")
                continue
            ledger[key].append(item)
    ledger["valid"] = not problems
    return ledger, problems


def load_ledger(ctx: Context, path: Path | None = None) -> dict[str, Any]:
    target = path if path is not None else ctx.root / LEDGER_PATH
    if not target.is_file():
        ctx.error("ledger", f"{LEDGER_PATH} not found; spec/wave/review/benchmark widgets fall back to repository data")
        return empty_ledger()
    try:
        raw = json.loads(target.read_text(encoding="utf-8"))
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as exc:
        ctx.error("ledger", f"{LEDGER_PATH} is not valid JSON: {exc}")
        ledger = empty_ledger()
        ledger["present"] = True
        return ledger
    ledger, problems = validate_ledger(raw)
    for problem in problems:
        ctx.error("ledger", problem)
    return ledger
