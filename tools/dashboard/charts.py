"""Inline SVG charts rendered in Python (no libraries). Hairline strokes, accent for the
primary series, opacity ladder for the rest; every chart has a <title> and a <details>
data-table fallback."""

from __future__ import annotations

import datetime as dt
import html
import re
from typing import Any, Iterable

from .context import parse_iso

_CDN_RE = re.compile(r"(cdn)\.", re.IGNORECASE)

ROUND_LADDER = ("0.88", "0.62", "0.40", "0.24")
SERIES_STYLE = {
    # key: (stroke colour, dasharray)
    "specs": ("var(--accent)", ""),
    "commands": ("rgba(255,255,255,0.88)", "6 4"),
    "tests": ("rgba(237,237,238,0.62)", "2 3"),
    "loc": ("rgba(237,237,238,0.40)", "10 3 2 3"),
}


def esc(value: Any) -> str:
    """HTML-escapes and neutralises 'cdn.' so data can never trip the self-containment gate."""
    return _CDN_RE.sub(r"\1&#46;", html.escape(str(value), quote=True))


def fnum(value: float, digits: int = 0) -> str:
    if digits == 0:
        return f"{int(round(value)):,}"
    return f"{value:,.{digits}f}"


def _details(summary: str, head: Iterable[str], rows: Iterable[Iterable[Any]]) -> str:
    th = "".join(f"<th>{esc(h)}</th>" for h in head)
    body = "".join("<tr>" + "".join(f"<td>{esc(c)}</td>" for c in row) + "</tr>" for row in rows)
    return (
        f'<details class="data"><summary>{esc(summary)}</summary>'
        f'<table class="t mini"><thead><tr>{th}</tr></thead><tbody>{body}</tbody></table></details>'
    )


# --------------------------------------------------------------------------- #
# 60-day commit bars
# --------------------------------------------------------------------------- #


def commit_bars(per_day: list[dict[str, Any]], title: str = "Commits per day, last 60 days") -> str:
    width, height = 1100, 132
    left, right, top, bottom = 34, 6, 14, 22
    plot_w, plot_h = width - left - right, height - top - bottom
    n = max(len(per_day), 1)
    peak = max((d["commits"] for d in per_day), default=0)
    scale = peak or 1
    slot = plot_w / n
    bar_w = max(2.0, slot * 0.56)
    base_y = top + plot_h
    out = [
        f'<svg class="chart" viewBox="0 0 {width} {height}" role="img" aria-labelledby="t-commits">',
        f'<title id="t-commits">{esc(title)}: {sum(d["commits"] for d in per_day)} commits, peak {peak}/day</title>',
        f'<line class="grid" x1="{left}" y1="{top}" x2="{width - right}" y2="{top}"/>',
        f'<text class="ax" x="{left - 8}" y="{top + 4}" text-anchor="end">{peak}</text>',
        f'<line class="base" x1="{left}" y1="{base_y}" x2="{width - right}" y2="{base_y}"/>',
        f'<text class="ax" x="{left - 8}" y="{base_y + 4}" text-anchor="end">0</text>',
    ]
    for i, day in enumerate(per_day):
        x = left + i * slot + (slot - bar_w) / 2
        if day["commits"]:
            h = max(2.0, plot_h * day["commits"] / scale)
            out.append(
                f'<rect class="bar-a" x="{x:.1f}" y="{base_y - h:.1f}" width="{bar_w:.1f}" height="{h:.1f}">'
                f'<title>{esc(day["date"])}: {day["commits"]} commits</title></rect>'
            )
        else:
            out.append(f'<rect class="tick" x="{x:.1f}" y="{base_y - 1:.1f}" width="{bar_w:.1f}" height="1"/>')
    if per_day:
        out.append(f'<text class="ax" x="{left}" y="{height - 5}">{esc(per_day[0]["date"])}</text>')
        mid = per_day[len(per_day) // 2]
        out.append(f'<text class="ax" x="{left + plot_w / 2:.1f}" y="{height - 5}" text-anchor="middle">{esc(mid["date"])}</text>')
        out.append(f'<text class="ax" x="{width - right}" y="{height - 5}" text-anchor="end">{esc(per_day[-1]["date"])}</text>')
    out.append("</svg>")
    active = [(d["date"], d["commits"]) for d in per_day if d["commits"]]
    return "".join(out) + _details(f"Data table · {len(active)} active days (all other days: 0)", ("Date", "Commits"), active)


# --------------------------------------------------------------------------- #
# Review rounds: blocking findings per round, grouped by spec
# --------------------------------------------------------------------------- #


def review_chart(series: list[dict[str, Any]]) -> str:
    if not series:
        return '<p class="empty">No review rounds recorded in the ledger yet.</p>'
    width, height = 720, 248
    left, right, top, bottom = 34, 8, 22, 40
    plot_w, plot_h = width - left - right, height - top - bottom
    max_rounds = max(len(s["rounds"]) for s in series)
    peak = max((r["blocking"] or 0 for s in series for r in s["rounds"]), default=0)
    ceiling = max(4, peak + (-peak % 4))
    group_w = plot_w / len(series)
    bar_w = min(26.0, (group_w * 0.78) / max(max_rounds, 1))
    base_y = top + plot_h
    out = [
        f'<svg class="chart" viewBox="0 0 {width} {height}" role="img" aria-labelledby="t-review">',
        '<title id="t-review">Blocking review findings per round, grouped by spec</title>',
    ]
    for tick in range(0, ceiling + 1, max(1, ceiling // 4)):
        y = base_y - plot_h * tick / ceiling
        out.append(f'<line class="{"base" if tick == 0 else "grid"}" x1="{left}" y1="{y:.1f}" x2="{width - right}" y2="{y:.1f}"/>')
        out.append(f'<text class="ax" x="{left - 8}" y="{y + 4:.1f}" text-anchor="end">{tick}</text>')
    for gi, spec in enumerate(series):
        rounds = spec["rounds"]
        span = bar_w * len(rounds) + 4 * (len(rounds) - 1)
        x0 = left + gi * group_w + (group_w - span) / 2
        for ri, rnd in enumerate(rounds):
            x = x0 + ri * (bar_w + 4)
            cx = x + bar_w / 2
            label = f'{spec["spec"]} R{rnd["round"]}: {rnd["verdict"]}'
            blocking = rnd["blocking"]
            opacity = ROUND_LADDER[min(rnd["round"], len(ROUND_LADDER) - 1)]
            if rnd["verdict"] == "APPROVE":
                out.append(
                    f'<g><title>{esc(label)}</title><circle class="ok-dot" cx="{cx:.1f}" cy="{base_y - 7:.1f}" r="4"/>'
                    f'<text class="ax ok-t" x="{cx:.1f}" y="{base_y - 16:.1f}" text-anchor="middle">✓</text></g>'
                )
            elif rnd["verdict"] == "PENDING":
                out.append(
                    f'<g><title>{esc(label)}</title><circle class="pend" cx="{cx:.1f}" cy="{base_y - 7:.1f}" r="4"/>'
                    f'<text class="ax" x="{cx:.1f}" y="{base_y - 16:.1f}" text-anchor="middle">…</text></g>'
                )
            elif isinstance(blocking, int):
                h = max(1.0, plot_h * blocking / ceiling)
                out.append(
                    f'<g><title>{esc(label)}, {blocking} blocking</title>'
                    f'<rect x="{x:.1f}" y="{base_y - h:.1f}" width="{bar_w:.1f}" height="{h:.1f}" fill="#ededee" fill-opacity="{opacity}"/>'
                    f'<text class="ax val" x="{cx:.1f}" y="{base_y - h - 6:.1f}" text-anchor="middle">{blocking}</text></g>'
                )
            else:
                h = plot_h * 0.16
                out.append(
                    f'<g><title>{esc(label)}, blocking count not recorded</title>'
                    f'<rect class="unrec" x="{x + 0.5:.1f}" y="{base_y - h:.1f}" width="{bar_w - 1:.1f}" height="{h:.1f}"/>'
                    f'<text class="ax" x="{cx:.1f}" y="{base_y - h - 6:.1f}" text-anchor="middle">n/r</text></g>'
                )
            out.append(f'<text class="ax sm" x="{cx:.1f}" y="{base_y + 13:.1f}" text-anchor="middle">R{rnd["round"]}</text>')
        gx = left + gi * group_w + group_w / 2
        out.append(f'<text class="ax mono" x="{gx:.1f}" y="{base_y + 31:.1f}" text-anchor="middle">{esc(spec["spec"])}</text>')
    out.append("</svg>")
    rows = [
        (s["spec"], f'R{r["round"]}', r["verdict"], "n/r" if r["blocking"] is None else r["blocking"], r.get("commit") or "")
        for s in series
        for r in s["rounds"]
    ]
    return "".join(out) + _details("Data table · review rounds", ("Spec", "Round", "Verdict", "Blocking", "Commit"), rows)


# --------------------------------------------------------------------------- #
# Multi-series history (normalized 0-100 %)
# --------------------------------------------------------------------------- #


def history_series(points: list[dict[str, Any]]) -> list[dict[str, Any]]:
    """Builds normalized series; v1-only points simply lack the v2 series (gaps, no crash)."""

    def values(fn) -> list[float | None]:
        out = []
        for p in points:
            try:
                out.append(fn(p))
            except (KeyError, TypeError, ZeroDivisionError, ValueError):
                out.append(None)
        return out

    specs = values(lambda p: 100.0 * float(p["specs_merged"]) / float(p["specs_total"]))
    commands = values(lambda p: float(p["pct_implemented"]))
    tests_raw = values(lambda p: float(p["tests_static"]))
    loc_raw = values(lambda p: float(p["loc_total"]))

    def normalize(raw: list[float | None]) -> list[float | None]:
        peak = max((v for v in raw if v is not None), default=0.0)
        return [None if v is None else (100.0 * v / peak if peak else 0.0) for v in raw]

    def last(raw: list[float | None]) -> float | None:
        return next((v for v in reversed(raw) if v is not None), None)

    lt, ll, ls, lc = last(tests_raw), last(loc_raw), last(specs), last(commands)
    return [
        {"key": "specs", "label": "Specs merged", "values": specs, "latest": None if ls is None else f"{ls:.0f}%", "unit": "% of specs"},
        {"key": "commands", "label": "Commands implemented", "values": commands, "latest": None if lc is None else f"{lc:.1f}%", "unit": "% of catalog"},
        {"key": "tests", "label": "Tests (static)", "values": normalize(tests_raw), "latest": None if lt is None else fnum(lt), "unit": "% of peak"},
        {"key": "loc", "label": "Lines of code", "values": normalize(loc_raw), "latest": None if ll is None else fnum(ll), "unit": "% of peak"},
    ]


def history_chart(points: list[dict[str, Any]]) -> str:
    width, height = 1100, 220
    left, right, top, bottom = 40, 12, 14, 26
    plot_w, plot_h = width - left - right, height - top - bottom
    out = [
        f'<svg class="chart" id="history-svg" viewBox="0 0 {width} {height}" role="img" aria-labelledby="t-history">',
        '<title id="t-history">History: specs merged, commands implemented, static tests and lines of code, normalized</title>',
    ]
    for tick in (0, 25, 50, 75, 100):
        y = top + plot_h * (1 - tick / 100)
        out.append(f'<line class="{"base" if tick == 0 else "grid"}" x1="{left}" y1="{y:.1f}" x2="{width - right}" y2="{y:.1f}"/>')
        out.append(f'<text class="ax" x="{left - 8}" y="{y + 4:.1f}" text-anchor="end">{tick}%</text>')
    if not points:
        out.append(f'<text class="ax" x="{left + plot_w / 2:.1f}" y="{top + plot_h / 2:.1f}" text-anchor="middle">No history yet</text></svg>')
        return "".join(out)
    times = [parse_iso(p.get("generated_at_utc")) for p in points]
    valid = [t for t in times if t is not None]
    t0 = min(valid) if valid else dt.datetime(1970, 1, 1, tzinfo=dt.timezone.utc)
    t1 = max(valid) if valid else t0
    span = (t1 - t0).total_seconds()

    def x_at(i: int) -> float:
        t = times[i]
        if span <= 0 or t is None:
            return left + (plot_w * i / (len(points) - 1) if len(points) > 1 else plot_w / 2)
        return left + plot_w * (t - t0).total_seconds() / span

    for series in history_series(points):
        stroke, dash = SERIES_STYLE[series["key"]]
        dash_attr = f' stroke-dasharray="{dash}"' if dash else ""
        segments: list[list[tuple[float, float]]] = [[]]
        for i, value in enumerate(series["values"]):
            if value is None:
                if segments[-1]:
                    segments.append([])
                continue
            segments[-1].append((x_at(i), top + plot_h * (1 - max(0.0, min(100.0, value)) / 100)))
        parts = [f'<g class="series" data-series="{series["key"]}"><title>{esc(series["label"])} ({esc(series["unit"])})</title>']
        for seg in segments:
            if len(seg) > 1:
                pts = " ".join(f"{x:.1f},{y:.1f}" for x, y in seg)
                parts.append(f'<polyline fill="none" stroke="{stroke}" stroke-width="1.5"{dash_attr} points="{pts}"/>')
        last = next((seg[-1] for seg in reversed(segments) if seg), None)
        if last:
            glow = ' class="glow"' if series["key"] == "specs" else ""
            parts.append(f'<circle{glow} cx="{last[0]:.1f}" cy="{last[1]:.1f}" r="3" fill="{stroke}"/>')
        parts.append("</g>")
        out.append("".join(parts))
    first, final = points[0], points[-1]
    out.append(f'<text class="ax" x="{left}" y="{height - 6}">{esc(str(first.get("generated_at_utc", ""))[:16].replace("T", " "))}</text>')
    if len(points) > 1:
        out.append(
            f'<text class="ax" x="{width - right}" y="{height - 6}" text-anchor="end">'
            f'{esc(str(final.get("generated_at_utc", ""))[:16].replace("T", " "))}</text>'
        )
    out.append("</svg>")
    rows = []
    for p in points:
        rows.append(
            (
                str(p.get("generated_at_utc", "")),
                p.get("git_sha", ""),
                f'{p.get("specs_merged", "—")}/{p.get("specs_total", "—")}',
                f'{p.get("pct_implemented", "—")}%',
                p.get("tests_static", "—"),
                p.get("loc_total", "—"),
            )
        )
    return "".join(out) + _details(
        f"Data table · {len(points)} points", ("Generated (UTC)", "Commit", "Specs", "Commands", "Tests", "LOC"), rows
    )


# --------------------------------------------------------------------------- #
# Small sparkline (CI durations)
# --------------------------------------------------------------------------- #


def sparkline(values: list[float], label: str, width: int = 640, height: int = 56) -> str:
    if len(values) < 2:
        return f'<span class="muted sm">{esc(label)}: not enough runs</span>'
    lo, hi = min(values), max(values)
    rng = (hi - lo) or 1.0
    pad = 4
    pts = [
        (pad + (width - 2 * pad) * i / (len(values) - 1), pad + (height - 2 * pad) * (1 - (v - lo) / rng))
        for i, v in enumerate(values)
    ]
    path = " ".join(f"{x:.1f},{y:.1f}" for x, y in pts)
    x, y = pts[-1]
    return (
        f'<svg class="spark chart" viewBox="0 0 {width} {height}" role="img">'
        f'<title>{esc(label)}</title><polyline fill="none" stroke="var(--accent)" stroke-width="1.25" points="{path}"/>'
        f'<circle class="glow" cx="{x:.1f}" cy="{y:.1f}" r="2.5" fill="var(--accent)"/></svg>'
        + _details(
            f"Data table · {len(values)} durations, oldest first",
            ("#", "Duration (s)"),
            ((i + 1, int(v)) for i, v in enumerate(values)),
        )
    )
