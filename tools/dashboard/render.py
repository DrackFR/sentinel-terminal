"""Server-rendered HTML for the 16 sections of SPEC-0019 4.4 (+ gallery). JS only enhances."""

from __future__ import annotations

import json
import re
from typing import Any

from . import GENERATOR_VERSION
from .charts import commit_bars, esc, fnum, history_chart, history_series, review_chart, sparkline
from .code import LANGUAGES
from .context import parse_iso
from .gallery import HTML_LIMIT as GALLERY_LIMIT
from .github import RECENT_MERGED_DAYS as RECENT_DAYS
from .history import HTML_FIELDS, HTML_LIMIT
from .legacy import PERF_METRICS, STATUSES, pct
from .specs import STATUS_LABEL, STATUS_ORDER, UNIT_TO_NS
from .theme import CSS, JS

SECTIONS = (
    ("hero", "Status"),
    ("overview", "Overview"),
    ("gallery", "Product gallery"),
    ("roadmap", "Roadmap"),
    ("specs", "Spec board"),
    ("review", "Review telemetry"),
    ("benchmarks", "Benchmarks"),
    ("code", "Code & tests"),
    ("activity", "Activity"),
    ("ci", "CI health"),
    ("commands", "Command parity"),
    ("providers", "Providers"),
    ("debt", "Technical debt"),
    ("decisions", "Decisions & risks"),
    ("history", "History"),
    ("footer", "Sources"),
)
NAV = ("overview", "gallery", "roadmap", "specs", "review", "benchmarks", "code", "activity", "ci", "commands", "providers", "debt", "decisions", "history")
CI_RECENT = 12
NAV_LABEL = {"gallery": "Gallery", "specs": "Specs", "benchmarks": "Bench", "code": "Code", "ci": "CI", "decisions": "Risks", "commands": "Commands"}


# --------------------------------------------------------------------------- #
# Formatting helpers
# --------------------------------------------------------------------------- #


def statement(lead: str, dim: str = "") -> str:
    return f'<span class="lead">{esc(lead)}</span>' + (f' <span class="dim">{esc(dim)}</span>' if dim else "")


def eyebrow(sid: str) -> str:
    num = [s for s, _ in SECTIONS].index(sid) + 1
    return f'<p class="eyebrow"><span>{num:02d}</span> — {esc(dict(SECTIONS)[sid])}</p>'


def section(sid: str, lead: str, dim: str, body: str) -> str:
    return (
        f'<section class="sec rv" id="{sid}" aria-labelledby="h-{sid}"><div class="sec-h"><div>'
        f'{eyebrow(sid)}<h2 id="h-{sid}">{statement(lead, dim)}</h2></div></div>'
        f'<div class="sec-b" id="b-{sid}">{body}</div></section>'
    )


def panel(title: str, body: str, aside: str = "", cls: str = "") -> str:
    return (
        f'<div class="panel {cls}"><div class="ph"><h3>{esc(title)}</h3>'
        f'{f"<span>{aside}</span>" if aside else ""}</div>{body}</div>'
    )


def empty(title: str, text: str) -> str:
    return f'<div class="empty"><b>{esc(title)}</b>{esc(text)}</div>'


def sig3(value: float) -> str:
    text = f"{value:.3g}"
    if "e" in text:
        text = f"{value:.2f}"
    return text


def fmt_measure(value: float, unit: str) -> str:
    if unit not in UNIT_TO_NS:
        return f"{sig3(value)} {unit}"
    ns = value * UNIT_TO_NS[unit]
    for limit, name, div in ((1e3, "ns", 1.0), (1e6, "µs", 1e3), (1e9, "ms", 1e6)):
        if abs(ns) < limit:
            return f"{sig3(ns / div)} {name}"
    return f"{sig3(ns / 1e9)} s"


def fmt_seconds(seconds: float | None) -> str:
    if seconds is None:
        return "—"
    seconds = int(round(seconds))
    return f"{seconds // 60}m {seconds % 60:02d}s" if seconds >= 60 else f"{seconds}s"


def fmt_compact(value: int) -> tuple[str, str]:
    if value >= 10_000:
        return f"{value / 1000:.1f}", "k"
    return fnum(value), ""


def short_model(model: str) -> str:
    return model.split("/", 1)[-1] if "/" in model else model


def short_subsystem(text: str) -> str:
    text = text.strip().strip("`")
    text = re.sub(r"^crates/", "", text)
    text = re.sub(r"^sentinel-", "", text)
    text = re.sub(r"^apps/", "", text)
    text = re.sub(r"^\.github/workflows/", "", text)
    return text.split(" (", 1)[0]


def date_of(value: Any) -> str:
    return str(value or "")[:10]


def stamp(value: Any) -> str:
    text = str(value or "")
    return text[:16].replace("T", " ") + (" UTC" if len(text) >= 16 else "")


def hbar(ratio: float, cls: str = "plain", label: str = "") -> str:
    width = max(0.0, min(1.0, ratio)) * 100
    return f'<div class="hb {cls}" role="presentation" title="{esc(label)}"><i style="width:{width:.1f}%"></i></div>'


def status_mark(status: str, label: str | None = None) -> str:
    return f'<span class="st st-{esc(status)}">{esc(label or STATUS_LABEL.get(status, status))}</span>'


def spec_status_label(spec: dict[str, Any]) -> str:
    if spec["status"] == "correction" and spec["rounds"]:
        return f'correction R{spec["rounds"][-1]["round"] + 1}'
    return spec.get("status_label") or STATUS_LABEL.get(spec["status"], spec["status"])


CHECK_MARK = {"success": ("✓", "checks passing"), "failure": ("✕", "checks failing"), "pending": ("…", "checks running")}


def checks_mark(state: str | None) -> str:
    if state not in CHECK_MARK:
        return ""
    glyph, label = CHECK_MARK[state]
    return f'<span class="ck ck-{state}" title="{label}">{glyph}<span class="sr"> {label}</span></span>'


def pr_link(pr: dict[str, Any]) -> str:
    num = f'#{pr["number"]}'
    link = f'<a class="mono" href="{esc(pr["url"])}">{esc(num)}</a>' if pr.get("url") else f'<span class="mono">{esc(num)}</span>'
    state = "draft" if pr.get("draft") and pr.get("state") == "open" else pr.get("state") or ""
    return f'{link} <span class="ter sm">{esc(state)}</span> {checks_mark(pr.get("checks"))}'


def ago(moment: Any, now: Any) -> str:
    """Static relative time ('3h ago') from two ISO timestamps; JS-free and deterministic."""
    a, b = parse_iso(moment), parse_iso(now)
    if a is None or b is None:
        return "—"
    secs = max(0, int((b - a).total_seconds()))
    if secs < 3600:
        return f"{max(1, secs // 60)}m ago"
    if secs < 86400 * 2:
        return f"{secs // 3600}h ago"
    return f"{secs // 86400}d ago"


def round_pills(rounds: list[dict[str, Any]]) -> str:
    if not rounds:
        return '<span class="ter">—</span>'
    pills = []
    for rnd in rounds:
        verdict, blocking = rnd["verdict"], rnd.get("blocking")
        if verdict == "APPROVE":
            pills.append(f'<span class="pill ok" title="R{rnd["round"]} approved">R{rnd["round"]} ✓</span>')
        elif verdict == "PENDING":
            pills.append(f'<span class="pill pend" title="R{rnd["round"]} pending">R{rnd["round"]} …</span>')
        else:
            count = "" if blocking is None else str(blocking)
            title = f'R{rnd["round"]} request changes' + (f", {blocking} blocking" if blocking is not None else ", count not recorded")
            pills.append(f'<span class="pill" title="{esc(title)}">R{rnd["round"]} ✕{count}</span>')
    return '<span class="rounds">' + "<i>→</i>".join(pills) + "</span>"


def sortable_th(label: str, numeric: bool = False, cls: str = "") -> str:
    klass = f' class="{cls}"' if cls else ""
    return f'<th scope="col" aria-sort="none"{klass}><button type="button">{esc(label)}</button></th>'


# --------------------------------------------------------------------------- #
# Sections
# --------------------------------------------------------------------------- #


def render_hero(p: dict[str, Any]) -> str:
    s = p["summary"]
    wave = p["current_wave"]
    lead = f'{s["specs_merged"]} of {s["specs_total"]} specs on main.'
    if wave:
        remaining = wave["total"] - wave["merged"]
        verb = "closing" if wave["status"] == "in_progress" and remaining <= 1 else "in flight" if wave["status"] == "in_progress" else "next"
        dim = f'Wave {wave["id"]} {verb} — {wave["name"]}.'
    else:
        dim = "No wave plan recorded yet."
    in_review = sum(1 for spec in p["specs"] if spec["status"] in ("in_review", "correction"))
    if in_review:
        dim += f" {in_review} in review."
    health = p["health"]
    ledger_at = p["ledger"].get("updated_at")
    live = p.get("github") or {}
    if live.get("available"):
        active = sum(1 for b in live["branches"] if not b["stale"])
        live_html = (
            f'<span>{live["open_prs"]} open PR{"" if live["open_prs"] == 1 else "s"} · '
            f'{active} active branch{"" if active == 1 else "es"} · {live["merged_recent"]} merged in {RECENT_DAYS}d</span>'
        )
    else:
        live_html = ""
    commit = (
        f'<a class="mono" href="https://github.com/{esc(p["repo"])}/commit/{esc(p["git_sha"])}">{esc(p["git_sha"])}</a>'
        if p.get("repo")
        else f'<code>{esc(p["git_sha"])}</code>'
    )
    return (
        f'<header class="hero rv" id="hero" aria-labelledby="h-hero">{eyebrow("hero")}'
        f'<h1 id="h-hero">{statement(lead, dim)}</h1>'
        f'<div class="meta"><span class="live" title="{esc("; ".join(health["reasons"]) or health["label"])}">'
        f'<i class="dot {esc(health["state"])}"></i>{esc(health["label"])}</span>'
        f'<span>{freshness(p["generated_at"])}</span><span>commit {commit}</span>'
        f'{f"<span>ledger {esc(stamp(ledger_at))}</span>" if ledger_at else ""}{live_html}'
        '<a href="progress.json">progress.json</a><a href="history.jsonl">history.jsonl</a></div></header>'
    )


def freshness(generated_at: str) -> str:
    """Static 'generated <UTC stamp>' that the inline JS upgrades to 'updated N min ago'."""
    return (
        f'<time class="fresh" datetime="{esc(generated_at)}" title="generated {esc(stamp(generated_at))}">'
        f"generated {esc(stamp(generated_at))}</time>"
    )


def render_overview(p: dict[str, Any]) -> str:
    s = p["summary"]
    wave = p["current_wave"]
    tests = p["tests"]
    last = tests.get("last_verified")
    benches = p["benchmarks"]
    git = p["git"]
    risks = p["open_risks"]
    high = sum(1 for r in risks if r["severity"] == "high")
    loc_v, loc_s = fmt_compact(s["loc_total"])
    max_wave = max((w["id"] for w in p["waves"]), default=0)
    stats = [
        ("Specs merged", fnum(s["specs_merged"]), f'/{s["specs_total"]}', f'{pct(s["specs_merged"], s["specs_total"]):.0f}% of the roadmap is on main'),
        (
            "Current wave",
            str(wave["id"]) if wave else "—",
            f"/{max_wave}" if wave else "",
            f'{wave["name"]} · {wave["merged"]} of {wave["total"]} merged' if wave else "No wave plan in the ledger",
        ),
        (
            "Tests (static)",
            fnum(s["tests_static"]),
            "",
            f'Last verified run: {last["tests_passed"]} passed · {last.get("ref") or ""}' if last else "No verified run recorded yet",
        ),
        (
            "Benchmarks within budget",
            fnum(s["bench_within_budget"]),
            f'/{s["bench_total"]}',
            f'{sum(1 for b in benches if b["proxy"])} proxy · {sum(1 for b in benches if b["scope"] == "branch")} branch-scoped'
            if benches
            else "No data yet — lands with the first measured Spec",
        ),
        (
            "Commands implemented",
            fnum(s["functions_implemented"]),
            f'/{s["functions_total"]}',
            f'{s["functions_backend_only"]} backend-only · {s["functions_planned"]} planned',
        ),
        (
            "Providers verified",
            fnum(s["providers_verified"]),
            f'/{s["providers_total"]}',
            "Manifest parses and a matching contract test exists" if s["providers_total"] else "No manifests on main yet — lands with SPEC-0004",
        ),
        ("Lines of code", loc_v, loc_s, f'{fnum(p["code"]["files_total"])} files across {len(p["code"]["units"])} units'),
        (
            "Commits",
            fnum(s["commits_total"]),
            "",
            f'{git["commits_last_30d"]} in the last 30 days · {git["attribution"]["ai_share_pct"]:.0f}% AI co-authored'
            if git["available"]
            else "git history unavailable",
        ),
        (
            "Open high-severity risks",
            fnum(high),
            f"/{len(risks)}",
            f'{sum(1 for r in risks if r["severity"] == "medium")} medium · {sum(1 for r in risks if r["severity"] == "low")} low',
        ),
    ]
    # Three telemetry extras complete a 12-cell grid (3 x 4 or 4 x 3, no orphan cell).
    review = p["review"]
    rate = review.get("first_pass_rate_pct")
    mean_r = review.get("mean_rounds_to_approval")
    stats.append(
        (
            "First-pass approval",
            "—" if rate is None else f"{rate:.0f}",
            "" if rate is None else "%",
            f'{mean_r:.2f} rounds to approval on average' if mean_r is not None else "No approved reviews yet",
        )
    )
    ci = p["ci"]
    ci_rate = ci.get("success_rate_pct")
    stats.append(
        (
            "CI success",
            "—" if ci_rate is None else f"{ci_rate:.0f}",
            "" if ci_rate is None else "%",
            f'Last {ci["runs_total"]} runs of ci and pages · median {fmt_seconds(ci["median_duration_s"])}'
            if ci.get("available")
            else "Live in the published dashboard (pages.yml)",
        )
    )
    live = p.get("github") or {}
    stats.append(
        (
            "Open pull requests",
            fnum(live["open_prs"]) if live.get("available") else "—",
            "",
            f'{live["merged_recent"]} merged in {RECENT_DAYS} days · {_count(sum(1 for b in live["branches"] if not b["stale"]), "active branch", "active branches")}'
            if live.get("available")
            else "Live in the published dashboard (pages.yml)",
        )
    )
    cells = "".join(
        f'<div class="stat"><p class="k">{esc(k)}</p><p class="fig">{esc(v)}{_suffix(suf)}</p>'
        f'<p class="cap">{esc(cap)}</p></div>'
        for k, v, suf, cap in stats
    )
    return section(
        "overview",
        "Telemetry at a glance.",
        f'Every figure is computed from the repository at {p["git_sha"]} and the Architect ledger.',
        f'<div class="stats">{cells}</div>',
    )


def _count(n: int, one: str, many: str) -> str:
    return f"{n} {one if n == 1 else many}"


def _suffix(suf: str) -> str:
    if not suf:
        return ""
    return f'<small{"" if suf.startswith("/") else " class=u"}>{esc(suf)}</small>'


def render_gallery(p: dict[str, Any]) -> str:
    gallery = p.get("gallery") or {"items": [], "total": 0}
    items = gallery["items"][:GALLERY_LIMIT]
    if not items:
        return section(
            "gallery",
            "No screenshots yet.",
            "App captures land in docs/screenshots/ as the desktop shell grows.",
            empty("No screenshots yet", "Add PNGs to docs/screenshots/ (optionally with index.json: file, caption, spec, date); pages.yml publishes them next to this page."),
        )
    figures = []
    for i, item in enumerate(items):
        lazy = ' loading="lazy"' if i >= 4 else ""  # the first row is above the fold on large screens
        meta = " · ".join(x for x in (item["spec"], item["date"]) if x)
        figures.append(
            f'<figure class="shot"><a href="{esc(item["src"])}" class="frame">'
            f'<img src="{esc(item["src"])}" width="{item["width"]}" height="{item["height"]}"{lazy} decoding="async" alt="{esc(item["caption"])}"></a>'
            f'<figcaption><span class="lead">{esc(item["caption"])}</span> <span class="dim">{esc(meta)}</span></figcaption></figure>'
        )
    newest = items[0]
    dim = f'Latest: {newest["caption"]}' + (f' ({newest["date"]}).' if newest["date"] else ".")
    lead = f'{gallery["total"]} screenshot{"" if gallery["total"] == 1 else "s"} of the product.'
    return section("gallery", lead, dim, f'<div class="gal">{"".join(figures)}</div>')


def _chip(spec: dict[str, Any]) -> str:
    title = spec["short_title"] or ("Draft — not on main yet" if not spec["on_disk"] else "")
    full = spec["title"] or spec.get("note") or title
    pr = spec.get("pr")
    pr_html = f'<p class="cpr">{pr_link(pr)}</p>' if pr and not spec["merged"] else ""
    return (
        f'<li class="chip c-{esc(spec["status"])}" title="{esc(spec["id"] + " — " + (full or ""))}">'
        f'<p class="id">{esc(spec["id"])}</p><p class="tt">{esc(title)}</p>'
        f'{status_mark(spec["status"], spec_status_label(spec))}{pr_html}</li>'
    )


def render_roadmap(p: dict[str, Any]) -> str:
    waves, specs = p["waves"], {s["id"]: s for s in p["specs"]}
    if not waves:
        return section("roadmap", "No wave plan yet.", "Add waves[] to docs/ledger.json.", empty("No data yet", "The ledger has no waves."))
    done = sum(1 for w in waves if w["status"] == "done")
    wave = p["current_wave"]
    cols = []
    for w in waves:
        chips = "".join(_chip(specs[sid]) for sid in w["specs"] if sid in specs)
        state = {"done": "done", "in_progress": "in progress", "planned": "planned"}[w["status"]]
        cols.append(
            f'<div class="wave {esc(w["status"])}" role="listitem"><div class="node-row"><span class="node"></span></div>'
            f'<p class="k">W{w["id"]} · {esc(state)}</p><p class="wn">{esc(w["name"])}</p>'
            f'<p class="wm">{esc(w["mode"] or "—")} · {w["merged"]}/{w["total"]} merged</p><ul class="chips">{chips}</ul></div>'
        )
    in_waves = {sid for w in waves for sid in w["specs"]}
    oob = [s for s in p["specs"] if s["id"] not in in_waves]
    oob_html = (
        '<div class="oob"><p class="k">Out of band</p><ul class="chips" style="display:flex;gap:6px">'
        + "".join(_chip(s) for s in oob)
        + "</ul></div>"
        if oob
        else ""
    )
    body = f'<div class="track" role="list" style="--waves:{len(waves)}">{"".join(cols)}</div>{oob_html}'
    dim = f'Wave {wave["id"]} — {wave["name"]} — {wave["merged"]} of {wave["total"]} merged.' if wave else ""
    return section("roadmap", f"{done} of {len(waves)} waves complete.", dim, body)


def render_spec_board(p: dict[str, Any]) -> str:
    specs = p["specs"]
    counts = {st: sum(1 for s in specs if s["status"] == st) for st in STATUS_ORDER}
    rows = []
    for s in specs:
        subs = [short_subsystem(x) for x in s["subsystems"]]
        sub_html = esc(", ".join(subs[:2])) + (f' <span class="ter">+{len(subs) - 2}</span>' if len(subs) > 2 else "")
        link = f'<a class="mono hi" href="{esc(s["url"])}">{esc(s["id"])}</a>' if s["url"] else f'<span class="mono hi">{esc(s["id"])}</span>'
        title = s["short_title"] or ("Draft — not on main yet" if not s["on_disk"] else "")
        impl = ", ".join(short_model(m) for m in s["implementer_models"]) or "—"
        rev = ", ".join(short_model(m) for m in s["reviewer_models"]) or "—"
        models = (
            f'<span class="ter">impl</span> {esc(impl)}<br><span class="ter">rev</span> {esc(rev)}'
            if s["implementer_models"] or s["reviewer_models"]
            else '<span class="ter">not recorded</span>'
        )
        merge = (
            f'<a class="mono" href="https://github.com/{esc(p["repo"])}/commit/{esc(s["merge_commit"])}">{esc(s["merge_commit"])}</a>'
            if s["merge_commit"] and p["repo"]
            else f'<span class="mono">{esc(s["merge_commit"])}</span>' if s["merge_commit"] else '<span class="ter">—</span>'
        )
        merged_day = f'<div class="sub">{esc(date_of(s["merged_at"]))}</div>' if s["merged_at"] else ""
        if s.get("pr") and not s["merge_commit"]:
            merge = pr_link(s["pr"])
            merged_day = f'<div class="sub mono" title="{esc(s["pr"].get("branch") or "")}">{esc(s["pr"].get("branch") or "")}</div>'
        elif s.get("branch") and not s["merge_commit"]:
            merge = '<span class="ter sm">branch</span>'
            merged_day = f'<div class="sub mono" title="{esc(s["branch"]["name"])}">{esc(s["branch"]["name"])}</div>'
        elif s.get("spec_approved_commit") and not s["merge_commit"]:
            approved = esc(s["spec_approved_commit"])
            approved_html = (
                f'<a class="mono" href="https://github.com/{esc(p["repo"])}/commit/{approved}">{approved}</a>'
                if p["repo"]
                else f'<span class="mono">{approved}</span>'
            )
            merge = f'<span class="ter sm">spec approved</span> {approved_html}'
            merged_day = f'<div class="sub">{esc(date_of(s["spec_approved_at"]))}</div>' if s.get("spec_approved_at") else ""
        crit = f'{s["criteria_done"]}/{s["criteria_total"]}' if s["criteria_done"] else str(s["criteria_total"] or "—")
        rows.append(
            f'<tr data-st="{esc(s["status"])}">'
            f'<td data-v="{esc(s["id"])}">{link}<div class="sub" title="{esc(s["title"] or "")}">{esc(title)}</div></td>'
            f'<td data-v="{s["wave"] if s["wave"] is not None else 99}">{"W" + str(s["wave"]) if s["wave"] is not None else "<span class=ter>oob</span>"}</td>'
            f'<td title="{esc(", ".join(s["subsystems"]))}">{sub_html or "<span class=ter>—</span>"}</td>'
            f'<td data-v="{STATUS_ORDER.index(s["status"]) if s["status"] in STATUS_ORDER else 9}">{status_mark(s["status"], spec_status_label(s))}</td>'
            f'<td data-v="{len(s["rounds"])}">{round_pills(s["rounds"])}</td>'
            f'<td class="sm">{models}</td>'
            f'<td class="r" data-v="{s["amendments"]}">{s["amendments"] or "<span class=ter>0</span>"}</td>'
            f'<td class="r" data-v="{s["criteria_total"]}">{esc(crit)}</td>'
            f'<td data-v="{esc(s["merged_at"] or "")}">{merge}{merged_day}</td></tr>'
        )
    chips = "".join(
        f'<button type="button" class="btn" data-f="{st}" aria-pressed="false">{esc(STATUS_LABEL[st])} <span class="ter">{counts[st]}</span></button>'
        for st in STATUS_ORDER
        if counts[st]
    )
    head = (
        sortable_th("Spec") + sortable_th("Wave") + '<th scope="col">Subsystem</th>' + sortable_th("Status")
        + sortable_th("Review rounds") + '<th scope="col">Models</th>' + sortable_th("Amd.", cls="r")
        + sortable_th("§7", cls="r") + sortable_th("Merge / PR")
    )
    body = (
        f'<div class="tools needs-js" role="search"><input id="spec-filter" class="inp" type="search" placeholder="Filter specs, models, subsystems" aria-label="Filter specs">'
        f'{chips}<span class="count" id="spec-count" aria-live="polite">{len(specs)} / {len(specs)}</span></div>'
        f'<table class="t" id="spec-table" data-sortable><caption class="sr">Spec board, sortable</caption><thead><tr>{head}</tr></thead>'
        f'<tbody>{"".join(rows)}</tbody></table>'
    )
    dim = (
        f'{counts["merged"]} merged, {counts["in_review"] + counts["correction"]} in review, '
        f'{counts["in_progress"]} in progress, {counts["drafting"]} drafting, {counts["planned"]} planned'
        + (f', {counts["blocked"]} blocked.' if counts["blocked"] else ".")
    )
    return section("specs", f"{len(specs)} specifications.", dim, body)


def render_review(p: dict[str, Any]) -> str:
    r = p["review"]
    if not r["specs_reviewed"]:
        return section("review", "No reviews recorded yet.", "Review rounds come from docs/ledger.json.", empty("No data yet", "No review rounds in the ledger."))
    rate = r["first_pass_rate_pct"]
    mean_r = r["mean_rounds_to_approval"]
    stats = (
        f'<div class="ms"><div><p class="k">First-pass approval</p><b>{rate:.0f}<small>%</small></b>'
        f'<p class="cap sm">{r["first_pass_approvals"]} of {r["specs_reviewed"]} reviewed specs</p></div>'
        f'<div><p class="k">Rounds to approval</p><b>{"—" if mean_r is None else f"{mean_r:.2f}"}</b>'
        f'<p class="cap sm">mean over {r["approved_specs"]} approved specs</p></div>'
        f'<div><p class="k">Blocking findings</p><b>{r["blocking_total"]}</b>'
        f'<p class="cap sm">{r["rounds_total"]} rounds · {r["blocking_unrecorded_rounds"]} uncounted · {r["pending_rounds"]} pending</p></div>'
        f'<div><p class="k">Rescued by human</p><b>{r["rescued_by_human"]}</b>'
        f'<p class="cap sm">{esc(", ".join(r["rescued_specs"]) or "none")} · {r["blocked_now"]} blocked now</p></div></div>'
    )
    peak = max((x["blocking"] for x in r["by_reviewer"]), default=0) or 1
    reviewers = "".join(
        f'<li><span>{esc(short_model(x["model"]))} <span class="ter sm">{x["rounds"]} rounds · {x["approvals"]} approvals</span></span>'
        f'<span class="v">{x["blocking"]}</span>{hbar(x["blocking"] / peak, "plain" if x["model"] != "not recorded" else "plain")}</li>'
        for x in r["by_reviewer"]
    )
    legend = (
        '<div class="legend">'
        + "".join(f'<span><i class="sw" style="background:rgba(237,237,238,{o})"></i>R{i}</span>' for i, o in enumerate(("0.88", "0.62", "0.40", "0.24")))
        + '<span><i class="sw" style="background:var(--accent)"></i>approved</span><span><i class="sw" style="border:1px dashed rgba(237,237,238,.45)"></i>not recorded / pending</span></div>'
    )
    body = (
        f'<div class="split">{panel("Blocking findings per round", legend + review_chart(r["series"]))}'
        f'<div>{stats}{panel("Findings by reviewer model", f"<ul class=rows>{reviewers}</ul>", cls="gap")}</div></div>'
    )
    lead = f"{rate:.0f}% first-pass approval."
    dim = f'{"—" if mean_r is None else f"{mean_r:.2f}"} rounds to approval on average; {r["blocking_total"]} blocking findings raised.'
    return section("review", lead, dim, body)


def render_benchmarks(p: dict[str, Any]) -> str:
    benches = p["benchmarks"]
    rows = []
    for b in benches:
        state = "over" if not b["within_budget"] else "near" if b["near_budget"] else "ok"
        ratio = b["ratio"]
        marker = f'<b style="left:{min(ratio, 1.0) * 100:.1f}%"></b>'
        bar = f'<div class="hb {"" if state == "ok" else state}" title="{esc(f"{ratio * 100:.1f}% of budget")}"><i style="width:{min(ratio, 1.0) * 100:.1f}%"></i>{marker}</div>'
        flags = []
        if b["scope"] == "branch":
            flags.append('<span class="pill flag" title="measured on a feature branch, not main">branch</span>')
        if b["proxy"]:
            flags.append('<span class="pill flag" title="proxy measurement (e.g. jsdom), not the production runtime">proxy</span>')
        head_cls = "over-t" if state == "over" else "near-t" if state == "near" else ""
        rows.append(
            f'<tr><td data-v="{esc(b["name"])}"><span class="mono hi">{esc(b["name"])}</span></td>'
            f'<td class="mono muted" data-v="{esc(b["spec"] or "")}">{esc((b["spec"] or "").replace("SPEC-", ""))}</td>'
            f'<td class="muted">{esc(b["stat"])}</td>'
            f'<td class="r" data-v="{b["value"] * UNIT_TO_NS.get(b["unit"], 1.0)}">{esc(fmt_measure(b["value"], b["unit"]))}</td>'
            f'<td class="r muted" data-v="{b["budget"] * UNIT_TO_NS.get(b["unit"], 1.0)}">{esc(fmt_measure(b["budget"], b["unit"]))}</td>'
            f'<td style="width:22%">{bar}</td>'
            f'<td class="r {head_cls}" data-v="{b["headroom_pct"]}">{b["headroom_pct"]:.0f}%{" ▲" if state != "ok" else ""}</td>'
            f'<td>{" ".join(flags) or "<span class=ter>main</span>"}</td></tr>'
        )
    within = sum(1 for b in benches if b["within_budget"])
    if benches:
        head = (
            sortable_th("Benchmark") + sortable_th("Spec") + '<th scope="col">Stat</th>' + sortable_th("Value", cls="r")
            + sortable_th("Budget", cls="r") + '<th scope="col">Value vs budget</th>' + sortable_th("Headroom", cls="r")
            + '<th scope="col">Scope</th>'
        )
        measured = sorted({date_of(b["measured_at"]) for b in benches if b["measured_at"]})
        table = (
            f'<table class="t" data-sortable><caption class="sr">Benchmarks against budgets</caption><thead><tr>{head}</tr></thead>'
            f'<tbody>{"".join(rows)}</tbody><tfoot><tr><td colspan="8">{within} of {len(benches)} within budget · '
            f'{sum(1 for b in benches if b["proxy"])} proxy · {sum(1 for b in benches if b["scope"] == "branch")} branch-scoped'
            f'{" · measured " + esc(", ".join(measured)) if measured else ""}</td></tr></tfoot></table>'
        )
    else:
        table = empty("No data yet", "Benchmarks land with the first measured Spec (ledger benchmarks[]).")
    probes = []
    for key, label, unit, sla in PERF_METRICS:
        value = p["performance_latest"].get(key, 0.0)
        status = "no data" if value <= 0 else "tracked" if sla is None else "pass" if value < sla else "fail"
        probes.append(
            f'<tr><td>{esc(label)} <span class="mono ter">{esc(key)}</span></td>'
            f'<td class="r">{"—" if value <= 0 else esc(f"{value:,.2f} {unit}")}</td>'
            f'<td class="r muted">{"—" if sla is None else esc(f"< {sla:,.2f} {unit}")}</td>'
            f'<td class="{"over-t" if status == "fail" else "muted"}">{esc(status)}</td></tr>'
        )
    src = p.get("performance_source")
    probe_panel = panel(
        "Runtime SLA probes",
        '<table class="t mini"><thead><tr><th>Probe</th><th class="r">Latest</th><th class="r">SLA</th><th>Status</th></tr></thead>'
        f'<tbody>{"".join(probes)}</tbody></table>',
        aside=f"source {esc(src)}" if src else "No data yet — runtime probes land with SPEC-0006/0008",
        cls="gap",
    )
    worst = min(benches, key=lambda b: b["headroom_pct"]) if benches else None
    dim = f'Tightest headroom {worst["headroom_pct"]:.0f}% on {worst["name"]}.' if worst else "Budgets come from each Spec's section 5."
    return section("benchmarks", f"{within} of {len(benches)} benchmarks within budget.", dim, table + probe_panel)


def render_code(p: dict[str, Any]) -> str:
    code, tests, deps = p["code"], p["tests"], p["deps"]
    tests_by_unit = {t["unit"]: t for t in tests["units"]}
    peak = max((u["loc"] for u in code["units"]), default=0) or 1
    rows = []
    for unit in code["units"]:
        segs = "".join(
            f'<i class="l-{lang}" style="width:{100 * n / peak:.2f}%" title="{esc(lang)}: {n:,}"></i>'
            for lang, n in unit["by_language"].items()
            if n
        )
        t = tests_by_unit.get(unit["unit"], {"total": 0})
        density = 1000 * t["total"] / unit["loc"] if unit["loc"] else 0.0
        rows.append(
            f'<tr><td data-v="{esc(unit["unit"])}"><span class="hi">{esc(unit["unit"])}</span><div class="sub mono">{esc(unit["path"])}</div></td>'
            f'<td class="muted">{esc(unit["kind"])}</td><td style="width:30%"><div class="stack">{segs}</div></td>'
            f'<td class="r" data-v="{unit["loc"]}">{unit["loc"]:,}</td><td class="r" data-v="{unit["files"]}">{unit["files"]:,}</td>'
            f'<td class="r" data-v="{t["total"]}">{t["total"]:,}</td><td class="r" data-v="{density:.2f}">{density:.1f}</td></tr>'
        )
    total_density = 1000 * tests["total_static"] / code["loc_total"] if code["loc_total"] else 0.0
    legend = '<div class="legend">' + "".join(
        f'<span><i class="sw l-{lang}"></i>{esc(lang)} <span class="ter">{code["loc_by_language"][lang]:,}</span></span>' for lang in LANGUAGES
    ) + "</div>"
    head = (
        sortable_th("Unit") + '<th scope="col">Kind</th><th scope="col">Composition</th>' + sortable_th("LOC", cls="r")
        + sortable_th("Files", cls="r") + sortable_th("Tests", cls="r") + sortable_th("Tests / kLOC", cls="r")
    )
    table = (
        f'{legend}<table class="t" data-sortable><caption class="sr">Lines of code and tests per unit</caption><thead><tr>{head}</tr></thead>'
        f'<tbody>{"".join(rows)}</tbody><tfoot><tr><td>Total</td><td></td><td></td><td class="r">{code["loc_total"]:,}</td>'
        f'<td class="r">{code["files_total"]:,}</td><td class="r">{tests["total_static"]:,}</td><td class="r">{total_density:.1f}</td></tr></tfoot></table>'
    )
    kinds = tests["by_kind"]
    kind_peak = max(kinds.values()) or 1
    kind_rows = "".join(
        f'<li><span>{esc(label)}</span><span class="v">{kinds[key]:,}</span>{hbar(kinds[key] / kind_peak)}</li>'
        for key, label in (("rust", "Rust #[test] / #[tokio::test]"), ("rust_doctests", "Rust doctests"), ("typescript", "Vitest it() / test()"), ("python", "Python def test_"))
    )
    last = tests.get("last_verified")
    if last:
        checks = " ".join(
            f'<span class="pill {"ok" if v == "pass" else ""}" title="{esc(k)}: {esc(v)}">{"✓" if v == "pass" else "✕"} {esc(k)}</span>'
            for k, v in sorted(last["checks"].items())
        )
        gates_rows = "".join(
            f'<li><span><span class="mono">{esc(g.get("ref", ""))}</span> <span class="ter sm">{esc(stamp(g.get("at")))}</span></span>'
            f'<span class="v">{esc(g.get("tests_passed", "—"))}</span></li>'
            for g in sorted(p["ledger_gates"], key=lambda g: str(g.get("at", "")), reverse=True)
        )
        verified = (
            f'<p class="fig" style="font-size:44px;margin-top:0">{last["tests_passed"]:,}<small>passed</small></p>'
            f'<p class="cap sm">{esc(last.get("note") or "")}</p><div class="rounds" style="margin:12px 0">{checks}</div><ul class="rows">{gates_rows}</ul>'
        )
    else:
        verified = empty("No verified run yet", "Gate results are recorded in docs/ledger.json gates[].")
    cargo, npm = deps.get("cargo_lock"), deps.get("npm_lock")
    dep_peak = max((c["direct"] for c in deps["crates"]), default=0) or 1
    dep_rows = "".join(
        f'<li><span>{esc(c["unit"])} <span class="ter sm" title="{esc(", ".join(c["external"]))}">'
        f'{len(c["internal"])} internal · {c["dev"]} dev</span></span><span class="v">{c["direct"]}</span>{hbar(c["direct"] / dep_peak)}</li>'
        for c in deps["crates"]
    )
    dep_head = (
        f'<div class="ms" style="margin-bottom:8px"><div><p class="k">Cargo.lock</p><b>{cargo["packages"] if cargo else "—"}</b>'
        f'<p class="cap sm">{cargo["external"] if cargo else 0} external · {cargo["workspace"] if cargo else 0} workspace</p></div>'
        f'<div><p class="k">npm lock</p><b>{npm["packages"] if npm else "—"}</b><p class="cap sm">apps/desktop packages</p></div></div>'
    )
    body = (
        f"{table}<div class=\"grid3 gap\">{panel('Tests by framework', f'<ul class=rows>{kind_rows}</ul>', aside='static count')}"
        f"{panel('Last verified run', verified, aside=esc(stamp(last['at'])) if last else '')}"
        f"{panel('Dependencies', dep_head + f'<ul class=rows>{dep_rows}</ul>', aside='direct per crate')}</div>"
    )
    lead = f'{code["loc_total"]:,} lines of code, {tests["total_static"]:,} tests.'
    dim = f"{total_density:.1f} tests per 1k LOC across {len(code['units'])} units; blank and comment lines excluded."
    return section("code", lead, dim, body)


def render_activity(p: dict[str, Any]) -> str:
    git = p["git"]
    if not git["available"]:
        return section("activity", "No git history.", git.get("reason") or "", empty("Unavailable", "Run the generator inside a git checkout."))
    notice = '<p class="notice">▲ Shallow clone: history is truncated; numbers below are lower bounds.</p>' if git["shallow"] else ""
    first = date_of(git["first_commit_at"])
    spark = panel(
        "Commits per day · last 60 days",
        commit_bars(git["per_day"]),
        aside=f'{git["commits_total"]} total · {git["merges_total"]} merges · since {esc(first)}',
    )
    type_peak = max((t["count"] for t in git["types"]), default=0) or 1
    types = "".join(
        f'<li><span class="mono">{esc(t["type"])}</span><span class="v">{t["count"]}</span>{hbar(t["count"] / type_peak)}</li>'
        for t in git["types"]
    )
    attr = git["attribution"]
    fam_rows = [(f["family"], f["commits"], "") for f in attr["families"]] + [("No AI co-author", attr["unattributed_commits"], "plain")]
    fam_peak = max((n for _, n, _ in fam_rows), default=0) or 1
    families = "".join(
        f'<li><span>{esc(name)}</span><span class="v">{n} <span class="ter sm">{pct(n, git["commits_total"]):.0f}%</span></span>'
        f'{hbar(n / fam_peak, "" if not cls and i == 0 else "plain")}</li>'
        for i, (name, n, cls) in enumerate(fam_rows)
    )
    churn_peak = max((c["added"] + c["removed"] for c in git["churn_30d"]), default=0) or 1
    churn = "".join(
        f'<li><span>{esc(c["unit"])} <span class="ter sm">{c["file_changes"]} file changes</span></span>'
        f'<span class="v">+{c["added"]:,} <span class="muted">−{c["removed"]:,}</span></span>{hbar((c["added"] + c["removed"]) / churn_peak)}</li>'
        for c in git["churn_30d"]
    ) or '<li><span class="ter">No changes in the last 30 days</span><span></span></li>'
    recent_rows = []
    for c in git["recent"]:
        sha = esc(c["sha"])
        sha_html = f'<a class="mono" href="https://github.com/{esc(p["repo"])}/commit/{sha}">{sha}</a>' if p["repo"] else f'<span class="mono">{sha}</span>'
        kind = esc(c["type"]) + (f'({esc(c["scope"])})' if c["scope"] else "")
        recent_rows.append(
            f'<li>{sha_html}<span class="ty">{kind}</span><span class="su" title="{esc(c["subject"])}">{esc(c["summary"])}</span>'
            f'<time datetime="{esc(c["date"])}">{esc(stamp(c["date"]))}</time></li>'
        )
    recent = "".join(recent_rows)
    pr_panel, branch_panel = _live_panels(p)
    scope_peak = max((x["count"] for x in git["scopes"]), default=0) or 1
    scope_rows = "".join(
        f'<li><span class="mono">{esc(x["scope"])}</span><span class="v">{x["count"]}</span>{hbar(x["count"] / scope_peak)}</li>'
        for x in git["scopes"][:6]
    ) or '<li><span class="ter">No scoped commits</span><span></span></li>'
    models_line = esc(", ".join(f'{m["model"]} · {m["commits"]}' for m in attr["models"]) or "none recorded")
    types_panel = panel("Commit types", f'<ul class="rows">{types}</ul>', aside="conventional commits")
    attr_panel = panel(
        "AI attribution",
        f'<ul class="rows">{families}</ul><p class="cap sm gap">Models: {models_line}</p>',
        aside="Co-Authored-By trailers",
    )
    churn_panel = panel("Churn per unit · 30 days", f'<ul class="rows">{churn}</ul>', aside="lines added / removed")
    recent_panel = panel("Recent commits", f'<ul class="commits">{recent}</ul>', aside=f'last {len(git["recent"])}')
    scope_panel = panel("Top scopes", f'<ul class="rows">{scope_rows}</ul>', aside=f'{len(git["scopes"])} scopes')
    body = (
        f'{notice}{spark}<div class="grid3 gap">{types_panel}{attr_panel}{churn_panel}</div>'
        f'<div class="grid2 gap">{pr_panel}{branch_panel}</div>'
        f'<div class="split gap">{recent_panel}{scope_panel}</div>'
    )
    lead = f'{git["commits_total"]} commits.'
    dim = f'{git["commits_last_30d"]} in the last 30 days, {attr["ai_share_pct"]:.0f}% co-authored by AI agents.'
    return section("activity", lead, dim, body)


def _queue_line(prs: dict[str, Any]) -> str:
    if prs.get("source"):
        return (
            f'<p class="cap sm gap">Merge queue (v1 rule): {prs["included"]} of {prs["total"]} open PRs clean and spec-linked · excluded '
            f'{prs["excluded_conflict"]} conflict · {prs["excluded_perf_regression"]} perf · {prs["excluded_ci_fail"]} CI · '
            f'{prs["excluded_missing_spec"]} no spec</p>'
        )
    if prs.get("error"):
        return f'<p class="cap sm gap">PR queue scan failed: {esc(prs["error"])}</p>'
    return ""


def _live_panels(p: dict[str, Any]) -> tuple[str, str]:
    live = p.get("github") or {}
    if not live.get("available"):
        reason = live.get("reason") or "unavailable"
        text = f"Unavailable in this build: {reason}. pages.yml publishes live GitHub data after every merge and on a local schedule."
        return (
            panel("Pull requests", f'<p class="cap sm">{esc(text)}</p>{_queue_line(p["open_prs"])}', aside="live"),
            panel("Active branches", f'<p class="cap sm">{esc(text)}</p>', aside="feat/ · fix/ · perf/"),
        )
    now = p["generated_at"]
    pr_rows = []
    for pr in live["prs"]:
        state = "draft" if pr["draft"] and pr["state"] == "open" else pr["state"]
        when = pr["merged_at"] if pr["state"] == "merged" else pr["updated_at"]
        size = (
            f'<span class="add">+{pr["additions"]:,}</span> <span class="del">−{pr["deletions"]:,}</span>'
            if isinstance(pr["additions"], int) and isinstance(pr["deletions"], int)
            else '<span class="ter">—</span>'
        )
        labels = "".join(f'<span class="pill flag">{esc(lbl)}</span>' for lbl in pr["labels"][:3])
        meta = " · ".join(x for x in (pr["branch"], pr["author"] and "@" + pr["author"]) if x)
        num = f'#{pr["number"]}'
        pr_rows.append(
            f'<li><a class="mono" href="{esc(pr["url"])}">{esc(num)}</a>'
            f'<div class="pt"><p class="ttl" title="{esc(pr["title"])}">{esc(pr["title"])}</p>'
            f'<p class="sub mono" title="{esc(meta)}">{esc(meta)}</p>{f"<p class=lbls>{labels}</p>" if labels else ""}</div>'
            f'<span class="st st-pr-{esc(state)}">{esc(state)}</span>{checks_mark(pr["checks"]) or "<span></span>"}'
            f'<span class="r mono sm">{size}</span>'
            f'<time class="r" datetime="{esc(when or "")}" title="{esc(stamp(when))}">{esc(ago(when, now))}</time></li>'
        )
    pr_body = (
        f'<ul class="prs">{"".join(pr_rows)}</ul>' if pr_rows else '<p class="cap sm">No open or recently merged pull requests.</p>'
    ) + _queue_line(p["open_prs"])
    br_rows = []
    for br in live["branches"]:
        pr = br.get("pr")
        link = pr_link(pr) if pr else '<span class="ter sm">no PR</span>'
        spec = f'<span class="mono muted">{esc(br["spec"])}</span> · ' if br.get("spec") else ""
        br_rows.append(
            f'<li class="{"stale" if br["stale"] else ""}"><div class="pt"><p class="ttl mono" title="{esc(br["name"])}">{esc(br["name"])}</p>'
            f'<p class="sub" title="{esc(br["subject"] or "")}">{spec}{esc(br["subject"] or "")}</p></div>'
            f'<span class="sm">{link}</span>'
            f'<time class="r" datetime="{esc(br["last_commit_at"] or "")}" title="{esc(stamp(br["last_commit_at"]))}">{esc(ago(br["last_commit_at"], now))}</time></li>'
        )
    br_body = f'<ul class="brs">{"".join(br_rows)}</ul>' if br_rows else '<p class="cap sm">No feat/, fix/ or perf/ branches on the remote.</p>'
    return (
        panel("Pull requests", pr_body, aside=f'{live["open_prs"]} open · {live["merged_recent"]} merged in {RECENT_DAYS}d'),
        panel("Active branches", br_body, aside=f'{sum(1 for b in live["branches"] if not b["stale"])} active · feat/ fix/ perf/'),
    )


def render_ci(p: dict[str, Any]) -> str:
    ci = p["ci"]
    if not ci["available"]:
        return section(
            "ci",
            "CI telemetry unavailable.",
            f'{(ci["reason"] or "unavailable")[:1].upper()}{(ci["reason"] or "unavailable")[1:]}.',
            empty(
                "Unavailable in this build",
                "Run without --no-network and with GITHUB_TOKEN/GH_TOKEN (pages.yml does) to see the last 20 runs of ci and pages.",
            ),
        )
    panels = []
    for wf in ci["workflows"]:
        runs = list(reversed(wf["runs"]))  # oldest -> newest, left to right
        squares = []
        for r in runs:
            tip = " · ".join(
                [f'#{r["number"]} {r["event"]}', str(r["conclusion"]), fmt_seconds(r["duration_s"]), r["head_sha"], stamp(r["started_at"])]
            )
            squares.append(
                f'<a class="run {esc(r["conclusion"] or "neutral")}" href="{esc(r["url"] or wf["url"])}" title="{esc(tip)}">'
                f'<span class="sr">run {esc(r["number"])} {esc(r["conclusion"])}</span></a>'
            )
        squares = "".join(squares)
        durations = [float(r["duration_s"]) for r in runs if isinstance(r["duration_s"], int)]
        rate = wf["success_rate_pct"]
        panels.append(
            panel(
                f'{wf["name"]} · {wf["file"]}',
                f'<div class="ms"><div><p class="k">Success</p><b>{"—" if rate is None else f"{rate:.0f}"}<small>%</small></b></div>'
                f'<div><p class="k">Median</p><b>{esc(fmt_seconds(wf["median_duration_s"]))}</b></div></div>'
                f'<div class="runs" aria-label="last runs, oldest first">{squares}</div>'
                f'{sparkline(durations, "run duration, oldest to newest")}'
                f'<p class="cap sm gap"><a href="{esc(wf["url"])}">All {esc(wf["name"])} runs</a></p>',
                aside=f'last {len(runs)} runs',
            )
        )
    legend = (
        '<div class="legend"><span><i class="sw" style="background:var(--accent)"></i>success</span>'
        '<span><i class="sw" style="background:var(--fail)"></i>failure</span><span><i class="sw" style="background:rgba(237,237,238,.2)"></i>cancelled / skipped</span>'
        '<span><i class="sw" style="box-shadow:inset 0 0 0 1px #fff"></i>in progress</span></div>'
    )
    rate = ci["success_rate_pct"]
    recent = sorted(
        ((wf["name"], r) for wf in ci["workflows"] for r in wf["runs"]),
        key=lambda x: (x[1]["started_at"] or "", x[1]["id"] or 0),
        reverse=True,
    )[:CI_RECENT]
    run_rows = "".join(
        f'<tr><td class="hi">{esc(name)}</td><td class="mono"><a href="{esc(r["url"] or "")}">#{esc(r["number"])}</a></td>'
        f'<td class="muted">{esc(r["event"] or "")}</td>'
        f'<td><span class="cc cc-{esc(r["conclusion"] or "neutral")}">{esc(str(r["conclusion"] or "—").replace("_", " "))}</span></td>'
        f'<td class="r">{esc(fmt_seconds(r["duration_s"]))}</td><td class="mono muted">{esc(r["head_sha"])}</td>'
        f'<td class="r muted"><time datetime="{esc(r["started_at"] or "")}">{esc(stamp(r["started_at"]))}</time></td></tr>'
        for name, r in recent
    )
    runs_table = panel(
        "Recent runs",
        '<table class="t mini"><thead><tr><th>Workflow</th><th>Run</th><th>Event</th><th>Conclusion</th>'
        f'<th class="r">Duration</th><th>Commit</th><th class="r">Started</th></tr></thead><tbody>{run_rows}</tbody></table>',
        aside=f"newest {len(recent)} across ci and pages",
        cls="gap",
    )
    lead = f'{"—" if rate is None else f"{rate:.0f}%"} green over the last {ci["runs_total"]} runs.'
    return section(
        "ci", lead, f'Median duration {fmt_seconds(ci["median_duration_s"])}.', legend + f'<div class="grid2">{"".join(panels)}</div>{runs_table}'
    )


def script_json(obj: Any, sort_keys: bool = False) -> str:
    """Compact JSON safe to inline in a <script> block (no </script>, no literal CDN host)."""
    out = json.dumps(obj, sort_keys=sort_keys, separators=(",", ":"), ensure_ascii=False).replace("</", "<\\/")
    return re.sub(r"(cdn)\.", r"\1\\u002e", out, flags=re.IGNORECASE)


def render_commands(p: dict[str, Any]) -> str:
    s = p["summary"]
    total = s["functions_total"]
    blocks = []
    data: list[Any] = []
    files: dict[str, int] = {}
    for domain in p["domains"]:
        n = domain["total"]
        segs = "".join(
            f'<span class="b-{st}" style="width:{pct(sum(1 for c in domain["commands"] if c["status"] == st), n)}%"></span>'
            for st in STATUSES[:-1]
        )
        rows = []
        for cmd in domain["commands"]:
            src, _, line = (cmd["source"] or "").rpartition(":")
            if src and src not in files:
                files[src] = len(files)
            rows.append([cmd["code"], STATUSES.index(cmd["status"]), " ".join(cmd["aliases"]), files[src] if src else -1, line])
        data.append(rows)
        blocks.append(
            f'<div class="domain"><header><span>{esc(domain["name"])}</span><b>{domain["implemented"]}<small>/{n}</small></b></header>'
            f'<div class="dbar">{segs}</div><div class="cells"></div></div>'
        )
    chips = "".join(f'<button type="button" class="btn" data-f="{st}" aria-pressed="false">{st}</button>' for st in STATUSES)
    legend = '<div class="legend gap">' + "".join(f'<span><i class="sw b-{st}"></i>{st}</span>' for st in STATUSES) + "</div>"
    anomalies = p.get("registry_anomalies") or []
    anom = '<ul class="anom">' + "".join(f"<li>{esc(a)}</li>" for a in anomalies) + "</ul>" if anomalies else ""
    body = (
        f'<div class="tools needs-js" role="search"><input id="cmd-filter" class="inp" type="search" placeholder="Filter code / alias" aria-label="Filter commands">'
        f'{chips}<span class="count" id="cmd-count" aria-live="polite">{total} / {total}</span></div>'
        f'<div class="domains">{"".join(blocks)}</div>{legend}{anom}'
        f'<script type="application/json" id="cmd-data">{script_json({"s": list(STATUSES), "f": list(files), "d": data})}</script>'
    )
    lead = f'{s["functions_implemented"]} of {total} commands implemented.'
    dim = f'{s["functions_backend_only"]} backend-only, {s["functions_stub"]} stubs, {s["functions_planned"]} planned across {len(p["domains"])} domains.'
    return section("commands", lead, dim, body)


def render_providers(p: dict[str, Any]) -> str:
    providers = p["providers"]
    s = p["summary"]
    if not providers:
        return section(
            "providers",
            "No provider manifests on main yet.",
            "Connectors land with SPEC-0004, then SPEC-0007 and SPEC-0010.",
            empty("No data yet — lands with SPEC-0004", "crates/sentinel-providers/**/provider.toml manifests appear here with their contract-test state."),
        )
    rows = "".join(
        f'<tr><td><span class="mono hi">{esc(pr["id"])}</span><div class="sub mono">{esc(pr["manifest"])}</div></td>'
        f'<td>{esc(pr.get("region", ""))}</td><td class="muted">{esc(", ".join(pr.get("protocols", [])))}</td>'
        f'<td class="muted">{esc(pr.get("rate_limit_text") or "—")}</td><td>{esc(pr.get("auth", "—"))}</td>'
        f'<td class="muted">{esc(pr.get("tier", "—"))}</td><td>{"yes" if pr.get("pit_vintages") else "<span class=ter>no</span>"}</td>'
        f'<td class="mono sm">{esc(", ".join(t.rsplit("/", 1)[-1] for t in pr.get("contract_tests", [])) or (pr.get("error") or "—"))}</td>'
        f'<td>{status_mark("merged", "verified") if pr["verified"] else status_mark("correction" if pr.get("parses", True) else "blocked", "unverified" if pr.get("parses", True) else "invalid")}</td></tr>'
        for pr in providers
    )
    table = (
        '<table class="t"><caption class="sr">Provider manifests</caption><thead><tr><th>Provider</th><th>Region</th><th>Protocols</th>'
        "<th>Rate limit</th><th>Auth</th><th>Tier</th><th>PIT</th><th>Contract test</th><th>State</th></tr></thead>"
        f"<tbody>{rows}</tbody></table>"
    )
    return section(
        "providers",
        f'{s["providers_verified"]} of {s["providers_total"]} providers verified.',
        "Verified means the manifest parses and a matching *_contract.rs test exists.",
        table,
    )


def render_debt(p: dict[str, Any]) -> str:
    rows_data = p["todo_sites_by_crate"]
    peak = max((r["count"] + r["fixme_perf"] + r["ignored_tests"] for r in rows_data), default=0) or 1
    rows = "".join(
        f'<tr><td class="hi">{esc(r["crate"])}</td><td class="r">{r["todo"]}</td><td class="r">{r["unimplemented"]}</td>'
        f'<td class="r">{r["fixme_perf"]}</td><td class="r">{r["ignored_tests"]}</td>'
        f'<td class="r {"near-t" if r["count"] else ""}">{r["count"]}</td>'
        f'<td style="width:28%">{hbar((r["count"] + r["fixme_perf"] + r["ignored_tests"]) / peak, "near" if r["count"] else "plain")}</td></tr>'
        for r in rows_data
    )
    table = (
        '<table class="t"><caption class="sr">Technical debt per crate</caption><thead><tr><th>Crate</th><th class="r c">todo!()</th>'
        '<th class="r c">unimplemented!()</th><th class="r c">FIXME(perf)</th><th class="r c">#[ignore]</th><th class="r">Sites</th><th>Load</th></tr></thead>'
        f"<tbody>{rows}</tbody></table>"
    )
    total = p["summary"]["todo_sites_total"]
    fixme = sum(r["fixme_perf"] for r in rows_data)
    ignored = sum(r["ignored_tests"] for r in rows_data)
    lead = "No todo!() sites." if total == 0 else f"{total} todo!() / unimplemented!() sites."
    return section("debt", lead, f"{fixme} FIXME(perf) markers and {ignored} ignored tests across {len(rows_data)} crates.", table)


# The decision log grows every day; the page shows the newest entries only, so it stays inside the
# 250 KiB page budget (SPEC-0019). The full log is docs/ledger.json and progress.json.
DECISIONS_SHOWN = 15


def render_decisions(p: dict[str, Any]) -> str:
    # Newest first; within one date, the later ledger entry first.
    indexed = list(enumerate(p["decisions"]))
    decisions = [d for _, d in sorted(indexed, key=lambda t: (str(t[1].get("date", "")), t[0]), reverse=True)]
    shown = decisions[:DECISIONS_SHOWN]
    older = len(decisions) - len(shown)
    risks = sorted(p["open_risks"], key=lambda r: (["high", "medium", "low"].index(r["severity"]), str(r.get("id", ""))))
    tl = "".join(
        f'<li><time datetime="{esc(d["date"])}">{esc(d["date"])}</time><span><span class="pill flag">{esc(d["by"])}</span></span><span>{esc(d["text"])}</span></li>'
        for d in shown
    ) or '<li><span class="ter">No decisions recorded.</span></li>'
    if older > 0:
        tl += f'<li><span class="ter">{older} older decisions are in docs/ledger.json.</span></li>'
    rk = "".join(
        f'<li><span class="mono hi">{esc(r.get("id", ""))}</span><span class="sev sev-{esc(r["severity"])}">{esc(r["severity"])}</span><span>{esc(r["text"])}</span></li>'
        for r in risks
    ) or '<li><span class="ter">No open risks.</span></li>'
    high = sum(1 for r in risks if r["severity"] == "high")
    body = f'<div class="grid2">{panel("Decision log", f"<ul class=tl>{tl}</ul>", aside=f"newest {len(shown)}, newest first")}{panel("Open risks", f"<ul class=risks>{rk}</ul>", aside="by severity")}</div>'
    return section("decisions", f"{len(decisions)} decisions logged.", f"{len(risks)} open risks, {high} high severity.", body)


def daily_points(history: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """The last point of each UTC day, newest HTML_LIMIT days.

    history.jsonl keeps one point per (git_sha, UTC day), so busy days add dozens of points; the
    page charts one point per day to stay inside the 250 KiB page budget (SPEC-0019)."""
    by_day: dict[str, dict[str, Any]] = {}
    for entry in history:
        by_day[date_of(str(entry.get("generated_at_utc", "")))] = entry
    if len(by_day) < 2:
        return history[-HTML_LIMIT:]  # a single day: chart its points as they are
    return [by_day[day] for day in sorted(by_day)][-HTML_LIMIT:]


def render_history(history: list[dict[str, Any]]) -> str:
    points = daily_points(history)
    series = history_series(points)
    toggles = "".join(
        f'<button type="button" class="btn" data-series-toggle="{s["key"]}" aria-pressed="true">'
        f'<i class="ln" style="border-top-color:{c};border-top-style:{st}"></i>{esc(s["label"])} <em>{esc(s["latest"] or "—")}</em></button>'
        for s, (c, st) in zip(
            series,
            (
                ("var(--accent)", "solid"),
                ("rgba(255,255,255,.88)", "dashed"),
                ("rgba(237,237,238,.62)", "dotted"),
                ("rgba(237,237,238,.40)", "dashed"),
            ),
        )
    )
    first = date_of(points[0]["generated_at_utc"]) if points else "—"
    body = panel(
        "Normalized series",
        f'<div class="toggles">{toggles}</div>{history_chart(points)}',
        aside="specs and commands in % of total; tests and LOC in % of their peak",
    )
    return section("history", f"{len(points)} daily history points.", f"Normalized since {first}; v1-era points carry the command series only.", body)


def render_footer(p: dict[str, Any]) -> str:
    errors = p["collector_errors"]
    errs = (
        '<ul class="errs">' + "".join(f'<li>{esc(e["collector"])}: {esc(e["message"])}</li>' for e in errors) + "</ul>"
        if errors
        else "None — every collector reported."
    )
    sources = (
        "docs/ledger.json (Architect) · specs/SPEC-*.md · git log · Cargo.toml, Cargo.lock, package-lock.json · "
        "source files under crates/, apps/, tools/ · docs/screenshots/ · GitHub API (optional, at most 28 calls per build)"
    )
    ci_state = "live" if p["ci"]["available"] else esc(p["ci"]["reason"] or "unavailable")
    live = p.get("github") or {}
    live_state = (
        f'live via {esc(live["source"])} · {esc(live.get("api_calls_total", live["api_calls"]))} API calls'
        if live.get("available")
        else esc(live.get("reason") or "unavailable")
    )
    return (
        f'<footer class="foot rv" id="footer" aria-labelledby="h-footer">{eyebrow("footer")}'
        '<h2 id="h-footer" class="sr">Sources and diagnostics</h2><dl>'
        f"<div><dt>Data sources</dt><dd>{esc(sources)}</dd></div>"
        f'<div><dt>Ledger</dt><dd>updated {esc(stamp(p["ledger"].get("updated_at")) or "—")}<br>'
        f'{"valid" if p["ledger"].get("valid") else "missing or invalid"} · schema v{esc(p["ledger"].get("schema_version") or "—")}</dd></div>'
        f'<div><dt>Generator</dt><dd>tools/sentinel_progress.py · v{esc(GENERATOR_VERSION)}<br>commit <code>{esc(p["git_sha"])}</code><br>CI telemetry: {ci_state}<br>PRs and branches: {live_state}</dd></div>'
        f"<div><dt>Collector errors</dt><dd>{errs}</dd></div></dl></footer>"
    )


def render_html(p: dict[str, Any], history: list[dict[str, Any]]) -> str:
    slim = {
        "generated_at": p["generated_at"],
        "git_sha": p["git_sha"],
        "summary": p["summary"],
        "history": [{k: e.get(k) for k in HTML_FIELDS} for e in daily_points(history)],
    }
    payload = script_json(slim, sort_keys=True)
    nav = "".join(
        f'<a href="#{sid}">{esc(NAV_LABEL.get(sid, dict(SECTIONS)[sid]))}</a>' for sid in NAV
    )
    parts = [
        render_hero(p),
        render_overview(p),
        render_gallery(p),
        render_roadmap(p),
        render_spec_board(p),
        render_review(p),
        render_benchmarks(p),
        render_code(p),
        render_activity(p),
        render_ci(p),
        render_commands(p),
        render_providers(p),
        render_debt(p),
        render_decisions(p),
        render_history(history),
    ]
    return (
        '<!DOCTYPE html>\n<html lang="en">\n<head>\n<meta charset="utf-8">\n'
        '<meta name="viewport" content="width=device-width, initial-scale=1">\n'
        '<meta http-equiv="refresh" content="300">\n'
        f'<meta name="generator" content="sentinel_progress {esc(GENERATOR_VERSION)}">\n'
        f'<title>Sentinel · Progress · {esc(p["git_sha"])}</title>\n<style>{CSS}</style>\n</head>\n<body>\n'
        f'<a class="sr" href="#overview">Skip to overview</a>'
        f'<div class="top"><div class="wrap"><a class="wordmark" href="#hero">SENTINEL</a><nav class="nav" aria-label="Sections">{nav}</nav>'
        f'<span class="tfresh"><i class="dot {esc(p["health"]["state"])}"></i>{freshness(p["generated_at"])}</span></div></div>\n'
        f'<main class="wrap">{"".join(parts)}</main>\n'
        f'<div class="wrap">{render_footer(p)}</div>\n'
        f'<script type="application/json" id="progress-data">{payload}</script>\n'
        f"<script>{JS}</script>\n</body>\n</html>\n"
    )
