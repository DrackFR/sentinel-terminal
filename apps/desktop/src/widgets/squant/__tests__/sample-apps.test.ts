// @vitest-environment jsdom
// SPEC-0016 §7 M1 sample-app tests: each of the seven codes generates every §4.13 output with the
// right kind; fixtures are byte-identical for the same (params, seed); selection params change the
// dependent outputs; end-to-end through the dot-app host on the demo client: `.FSCORE` row click
// fills Security detail, `.OSCBT` stock row click updates the equity curve, `.BONDRV` cell click
// updates both pair charts, `.ECODASH` country selection updates the series.
import { adaptShell } from "../shared/host";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { OutputKind, OutputRenderer } from "../apps/contracts";
import { mountDotApp } from "../apps/host";
import { initialValues } from "../shared/params";
import { findRenderer } from "../apps/renderers";
import { decodeArrow, renderOptions, strings } from "../shared/arrow";
import { entryText } from "../apps/renderers/timeseries";
import { ordinal } from "../demo/apps/calendar";
import { EQRV_Z_LEGEND } from "../demo/apps/eqrv";
import { BOLLINGER_LABEL } from "../demo/apps/techa";
import { DEMO_BASE_SEED, findDemoApp } from "../demo/apps/index";
import { demoBonds } from "../demo/apps/bondrv";
import { METRIC_COLUMNS, overflowNotes } from "../demo/apps/oscbt";
import { SAMPLE_SPECS } from "../demo/apps/specs";
import type { DemoAppDef, DemoRun } from "../demo/apps/types";
import { DEMO_AS_OF } from "../demo/universe";
import { DAY_MS } from "../shared/asof";
import { demoPicked, fakeHost, mountCtx, until } from "./helpers";

beforeEach(() => {
  // jsdom has no 2D context; the canvas renderers simply skip painting.
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

const app = (name: string): DemoAppDef => {
  const a = findDemoApp(name);
  if (a === undefined) throw new Error(name);
  return a;
};
function run(name: string, overrides: Record<string, unknown> = {}, asOf: string = DEMO_AS_OF): DemoRun {
  const a = app(name);
  return a.generate({ ...initialValues(a.spec), ...overrides }, { seed: DEMO_BASE_SEED + a.appIndex, asOf });
}
const effective = (r: DemoRun, id: string): Record<string, unknown> => JSON.parse(decodeArrow(out(r, id)).metadata.get("squant.effective_params") ?? "{}") as Record<string, unknown>;
const bytes = (b: ArrayBuffer): number[] => [...new Uint8Array(b)];
const out = (r: DemoRun, id: string): ArrayBuffer => {
  const o = r.outputs.find((x) => x.id === id);
  if (o === undefined) throw new Error(id);
  return o.arrow;
};
const labels = (buf: ArrayBuffer): string[] => {
  const s = renderOptions(decodeArrow(buf).metadata)["series"];
  return Array.isArray(s) ? s.map((x) => String((x as { label?: unknown }).label)) : [];
};

describe("sample-app generators (§4.13)", () => {
  it.each(SAMPLE_SPECS.map((s) => [s.name]))(".%s generates every OutputSpec with the right kind, demo-tagged, byte-identical per seed", (name) => {
    const a = app(name);
    const r1 = run(name);
    const r2 = run(name);
    expect(r1.outputs.map((o) => [o.id, o.kind])).toEqual(a.spec.outputs.map((o) => [o.id, o.kind]));
    r1.outputs.forEach((o, i) => {
      const t = decodeArrow(o.arrow);
      expect(t.rows).toBe(o.rows);
      expect(t.rows).toBeGreaterThan(0);
      expect(t.metadata.get("squant.demo")).toBe("true");
      expect(bytes(o.arrow)).toEqual(bytes(r2.outputs[i]?.arrow ?? new ArrayBuffer(0)));
    });
  });

  it("demo sizes: FSCORE 50 equities, OSCBT 40 × 6 sectors, BONDRV 12 bonds, EQRV 50, ECODASH 40 countries, TECHA 3y daily, EARNMON 60", () => {
    expect(decodeArrow(out(run("FSCORE"), "final")).rows).toBe(50);
    expect(decodeArrow(out(run("OSCBT"), "stock_metrics")).rows).toBe(40);
    expect(decodeArrow(out(run("OSCBT"), "sector_metrics")).rows).toBe(6);
    expect(decodeArrow(out(run("BONDRV"), "zmatrix")).rows).toBe(12);
    expect(decodeArrow(out(run("EQRV"), "members")).rows).toBe(50);
    expect(decodeArrow(out(run("ECODASH"), "map")).rows).toBe(40);
    expect(decodeArrow(out(run("TECHA"), "chart")).rows).toBeGreaterThan(750);
    expect(decodeArrow(out(run("EARNMON"), "reporters")).rows).toBe(60);
  });

  it(".OSCBT stock_metrics and sector_metrics carry the 11 metric columns; progress n/N over the securities", () => {
    const r = run("OSCBT");
    expect(METRIC_COLUMNS.length).toBe(11);
    for (const id of ["stock_metrics", "sector_metrics"]) {
      const names = decodeArrow(out(r, id)).columns.map((c) => c.name);
      for (const m of METRIC_COLUMNS) expect(names).toContain(m);
    }
    expect(r.progress?.total).toBe(40);
    expect(r.progress?.message(37, 40)).toBe("37/40 completed");
    const t = decodeArrow(out(r, "stock_metrics"));
    const init = t.columns.find((c) => c.name === "initial_value")?.values ?? [];
    expect(init.every((v) => v === 1000)).toBe(true);
  });

  it(".FSCORE security param changes the Security detail outputs (default = rank 1)", () => {
    const base = run("FSCORE");
    const final = decodeArrow(out(base, "final"));
    const figis = strings(final, "figi");
    const names = strings(final, "security");
    expect(decodeArrow(out(base, "kpi")).columns.find((c) => c.name === "sub")?.values[0]).toContain(names[0] ?? "?");
    const other = run("FSCORE", { security: figis[7] });
    expect(decodeArrow(out(other, "kpi")).columns.find((c) => c.name === "sub")?.values[0]).toContain(names[7] ?? "?");
    for (const id of ["kpi", "evolution", "peers", "radar", "dist"]) expect(bytes(out(other, id))).not.toEqual(bytes(out(base, id)));
    // The ranking itself does not depend on the selection (only its metadata reports the default).
    expect(decodeArrow(out(other, "final")).columns).toEqual(decodeArrow(out(base, "final")).columns);
    // The default run reports the security it picked on every output; an explicit pick reports none.
    for (const o of base.outputs) expect(JSON.parse(decodeArrow(o.arrow).metadata.get("squant.effective_params") ?? "{}")).toEqual({ security: figis[0] });
    for (const o of other.outputs) expect(decodeArrow(o.arrow).metadata.has("squant.effective_params")).toBe(false);
    // Score distribution: 20 bins with the security's bin highlighted.
    const dist = decodeArrow(out(other, "dist"));
    expect(dist.rows).toBe(20);
    expect(strings(dist, "category")).toContain(String(renderOptions(dist.metadata)["highlight"]));
  });

  it(".BONDRV pair param changes both pair charts (default = most extreme cell)", () => {
    const base = run("BONDRV");
    const m = decodeArrow(out(base, "zmatrix"));
    const sel = String(renderOptions(m.metadata)["selected"]);
    const [ra, cb] = sel.split("|");
    const row = strings(m, "bond").indexOf(ra ?? "");
    const extreme = Math.abs(Number(m.columns.find((c) => c.name === cb)?.values[row]));
    for (const c of m.columns.slice(1)) for (const v of c.values) if (typeof v === "number") expect(Math.abs(v)).toBeLessThanOrEqual(extreme);
    const bonds = strings(m, "bond");
    const pair = `${bonds[2]}|${bonds[5]}`;
    const other = run("BONDRV", { pair });
    expect(bytes(out(other, "pair_spread"))).not.toEqual(bytes(out(base, "pair_spread")));
    expect(bytes(out(other, "pair_z"))).not.toEqual(bytes(out(base, "pair_z")));
    expect(labels(out(other, "pair_spread"))[0]).toContain(bonds[2] ?? "?");
    expect(labels(out(other, "pair_spread"))[1]).toContain(bonds[5] ?? "?");
  });

  it(".ECODASH country param changes the series; .TECHA sma_fast = 0 drops the overlay", () => {
    const bra = run("ECODASH");
    const usa = run("ECODASH", { country: "USA" });
    expect(bytes(out(usa, "series"))).not.toEqual(bytes(out(bra, "series")));
    expect(labels(out(usa, "series"))[0]).toContain("United States");
    expect(labels(out(run("TECHA"), "chart"))).toContain("SMA 20");
    expect(labels(out(run("TECHA", { sma_fast: 0 }), "chart"))).not.toContain("SMA 20");
  });
});

describe("point in time (Rule D3)", () => {
  const AS_OFS = ["2020-03-15T21:00:00Z", "2024-06-28T21:00:00Z", "2026-11-30T23:59:59Z", "2026-12-01T00:00:00Z", DEMO_AS_OF];
  it.each([...SAMPLE_SPECS.map((s) => [s.name]), ["VOLARB"]])(".%s emits no row dated on a day that has not ended at as_of (midnight rule), no later max_known_at", (name) => {
    for (const asOf of AS_OFS) {
      const limit = Date.parse(asOf);
      const r = run(name, { as_of: asOf }, asOf);
      for (const o of r.outputs) {
        const t = decodeArrow(o.arrow);
        expect(t.metadata.get("squant.as_of")).toBe(asOf);
        for (const c of t.columns) {
          if (!c.temporal) continue;
          // A date (00:00 UTC) is visible only once its day has ended: date + 1 day ≤ as_of.
          for (const v of c.values) if (typeof v === "number") expect(v + DAY_MS, `${name}.${o.id}.${c.name} @ ${asOf}`).toBeLessThanOrEqual(limit);
        }
        const mk = t.metadata.get("squant.max_known_at");
        if (mk !== undefined) expect(Date.parse(mk), `${name}.${o.id} max_known_at @ ${asOf}`).toBeLessThanOrEqual(limit);
      }
    }
  });

  it("calendars end at the last date visible at as_of (month ends, release lags, windows, report dates)", () => {
    const iso = (ms: unknown): string => new Date(Number(ms)).toISOString().slice(0, 10);
    // FSCORE history: the last month end visible at 2026-12-07T21:00Z is 2026-11-30 (newest row first).
    expect(iso(decodeArrow(out(run("FSCORE"), "evolution")).columns[0]?.values[0])).toBe("2026-11-30");
    // …and at 2026-11-30T23:59:59Z it is still 2026-10-31 (the month's last day has not ended).
    expect(iso(decodeArrow(out(run("FSCORE", {}, "2026-11-30T23:59:59Z"), "evolution")).columns[0]?.values[0])).toBe("2026-10-31");
    // Daily histories at the demo as_of (Monday 21:00Z) end on the last ended weekday, Friday 2026-12-04.
    for (const [app, id] of [["TECHA", "chart"], ["BONDRV", "pair_spread"], ["VOLARB", "history"]] as const) expect(iso(decodeArrow(out(run(app), id)).columns[0]?.values.at(-1)), app).toBe("2026-12-04");
    // EQRV history ends at the same month end.
    expect(iso(decodeArrow(out(run("EQRV"), "history")).columns[0]?.values.at(-1))).toBe("2026-11-30");
    // ECODASH 2020-03-15: releases known by then, none from later vintages.
    const eco = decodeArrow(out(run("ECODASH", {}, "2020-03-15T21:00:00Z"), "table"));
    const known = (eco.columns.find((c) => c.name === "known_at")?.values ?? []).map(Number);
    expect(Math.max(...known)).toBeLessThanOrEqual(Date.parse("2020-03-15T21:00:00Z"));
    expect(Math.max(...known)).toBeGreaterThan(Date.parse("2020-02-01T00:00:00Z"));
    // Past values never change with a later as_of (fixed calendar, per-country streams).
    const early = decodeArrow(out(run("ECODASH", {}, "2024-06-28T21:00:00Z"), "series"));
    const late = decodeArrow(out(run("ECODASH"), "series"));
    const t0 = early.columns[0]?.values.at(-1);
    const li = late.columns[0]?.values.indexOf(t0 ?? null) ?? -1;
    expect(li).toBeGreaterThan(0);
    expect(late.columns[1]?.values[li]).toBe(early.columns[1]?.values.at(-1));
    // OSCBT: the window end is cut at as_of (Friday 2024-06-28 has not ended at 21:00Z, so the last
    // weekly bar is the Friday before); the window START stays where the params put it.
    const os = decodeArrow(out(run("OSCBT", {}, "2024-06-28T21:00:00Z"), "equity_curve")).columns[0]?.values ?? [];
    expect(iso(os.at(-1))).toBe("2024-06-21");
    expect(iso(os[0])).toBe("2021-12-10");
    // EARNMON before the requested season opens: the season reported by then is shown instead.
    const em = run("EARNMON", {}, "2026-10-01T21:00:00Z");
    expect(em.outputs.find((o) => o.id === "reporters")?.rows).toBe(60);
    expect(effective(em, "reporters")).toEqual({ season: "2026Q2" });
  });
});

describe("effective selection params, subtitles and labels", () => {
  it("apps that pick a default selection report it on every output (I7)", () => {
    const fs = run("FSCORE");
    expect(effective(fs, "kpi")["security"]).toBe(strings(decodeArrow(out(fs, "final")), "figi")[0]);
    const os = run("OSCBT");
    expect(effective(os, "equity_curve")["security_detail"]).toBe(strings(decodeArrow(out(os, "stock_metrics")), "figi")[0]);
    expect(effective(os, "kde")["security_detail"]).toBe(effective(os, "equity_curve")["security_detail"]);
    const bo = run("BONDRV");
    expect(effective(bo, "pair_z")["pair"]).toBe(renderOptions(decodeArrow(out(bo, "zmatrix")).metadata)["selected"]);
    expect(effective(run("EQRV"), "history")["security"]).toMatch(/^FIGI:/);
    expect(effective(run("ECODASH", { country: "" }), "series")).toEqual({ country: "BRA" });
    expect(effective(run("ECODASH"), "series")).toEqual({});
    // An explicit selection is not reported back.
    expect(effective(run("OSCBT", { security_detail: strings(decodeArrow(out(os, "stock_metrics")), "figi")[3] }), "equity_curve")).toEqual({});
  });

  it("every output carries a subtitle", () => {
    for (const spec of SAMPLE_SPECS) for (const o of run(spec.name).outputs) expect(decodeArrow(o.arrow).metadata.get("squant.subtitle") ?? "", `${spec.name}.${o.id}`).not.toBe("");
  });

  it("ordinals: 1st 2nd 3rd 4th 11th–13th 21st 22nd 92nd 100th 101st 111th (N1)", () => {
    const cases: [number, string][] = [
      [0, "0th"],
      [1, "1st"],
      [2, "2nd"],
      [3, "3rd"],
      [4, "4th"],
      [11, "11th"],
      [12, "12th"],
      [13, "13th"],
      [21, "21st"],
      [22, "22nd"],
      [23, "23rd"],
      [92, "92nd"],
      [100, "100th"],
      [101, "101st"],
      [111, "111th"],
      [112, "112th"],
    ];
    for (const [n, text] of cases) expect(ordinal(n)).toBe(text);
    // FSCORE percentiles use them (rank 5 of 50 → 92nd).
    const figis = strings(decodeArrow(out(run("FSCORE"), "final")), "figi");
    const kpi = decodeArrow(out(run("FSCORE", { security: figis[4] }), "kpi"));
    expect(strings(kpi, "display")[2]).toBe("92nd");
  });
});

// ---- review round 3: fixed calendars, as_of-independent history, query hash over as_of ----

describe("history never depends on the as_of or the window (review round 3, items 1–2)", () => {
  const LATE = DEMO_AS_OF;
  const BOND_PAIR = `${demoBonds()[0]?.name}|${demoBonds()[1]?.name}`;
  /** [app, output, key column, value columns, params, earlier as_of]. */
  const CASES: readonly [string, string, string, readonly string[], Record<string, unknown>, string][] = [
    ["FSCORE", "evolution", "month", ["final", "value", "quality", "momentum", "growth"], { security: "FIGI:DMG00DEMO055" }, "2026-09-15T12:00:00Z"],
    ["OSCBT", "equity_curve", "time", ["equity", "benchmark", "wr"], { security_detail: "FIGI:DMG00DEMO033" }, "2026-09-15T12:00:00Z"],
    ["BONDRV", "pair_spread", "time", ["a", "b"], { pair: BOND_PAIR }, "2026-09-15T12:00:00Z"],
    ["BONDRV", "pair_z", "time", ["z"], { pair: BOND_PAIR }, "2026-09-15T12:00:00Z"],
    ["EQRV", "history", "time", ["metric", "sector_median"], { security: "FIGI:DMG00DEMO077" }, "2026-09-15T12:00:00Z"],
    ["ECODASH", "series", "time", ["value", "median"], { country: "USA" }, "2026-09-15T12:00:00Z"],
    ["TECHA", "chart", "time", ["open", "high", "low", "close", "sma_fast", "sma_slow", "bb_upper", "bb_lower", "rsi", "macd", "macd_signal"], {}, "2026-09-15T12:00:00Z"],
    // EARNMON reactions appear once their window closes; the rest of a reporter's row is fixed.
    ["EARNMON", "reporters", "figi", ["report_date", "surprise", "value", "quality", "momentum"], {}, "2026-11-02T12:00:00Z"],
    ["VOLARB", "history", "time", ["spread"], {}, "2026-09-15T12:00:00Z"],
  ];
  const rowsBy = (buf: ArrayBuffer, key: string, cols: readonly string[]): Map<string, unknown[]> => {
    const t = decodeArrow(buf);
    const k = t.columns.find((c) => c.name === key)?.values ?? [];
    const m = new Map<string, unknown[]>();
    k.forEach((kv, i) => m.set(String(kv), cols.map((c) => t.columns.find((x) => x.name === c)?.values[i] ?? null)));
    return m;
  };

  it.each(CASES)(".%s %s: values at every common date are identical for two as_of values; the latest row differs", (app, id, key, cols, params, early) => {
    const a = rowsBy(out(run(app, params, early), id), key, cols);
    const b = rowsBy(out(run(app, params, LATE), id), key, cols);
    const common = [...a.keys()].filter((k) => b.has(k));
    expect(common.length, `${app}.${id} common rows`).toBeGreaterThan(app === "FSCORE" ? 5 : app === "EARNMON" ? 10 : 15);
    for (const k of common) expect(b.get(k), `${app}.${id} @ ${k}`).toEqual(a.get(k));
    // The later run sees rows the earlier one could not.
    expect([...b.keys()].some((k) => !a.has(k)), `${app}.${id} new rows`).toBe(true);
  });

  it(".EARNMON: a reaction known at the earlier as_of is unchanged later", () => {
    const a = rowsBy(out(run("EARNMON", {}, "2026-11-02T12:00:00Z"), "reporters"), "figi", ["reaction"]);
    const b = rowsBy(out(run("EARNMON"), "reporters"), "figi", ["reaction"]);
    const known = [...a.entries()].filter(([, v]) => v[0] !== null);
    expect(known.length).toBeGreaterThan(5);
    for (const [k, v] of known) expect(b.get(k)).toEqual(v);
    expect([...a.values()].some((v) => v[0] === null)).toBe(true);
  });

  it(".FSCORE: the latest score row moves with the as_of (Sep → Aug month end, Dec → Nov)", () => {
    const iso = (ms: unknown): string => new Date(Number(ms)).toISOString().slice(0, 10);
    const early = decodeArrow(out(run("FSCORE", { security: "FIGI:DMG00DEMO055" }, "2026-09-15T12:00:00Z"), "evolution"));
    const late = decodeArrow(out(run("FSCORE", { security: "FIGI:DMG00DEMO055" }), "evolution"));
    expect(iso(early.columns[0]?.values[0])).toBe("2026-08-31");
    expect(iso(late.columns[0]?.values[0])).toBe("2026-11-30");
    expect(late.columns.find((c) => c.name === "final")?.values[0]).not.toBe(early.columns.find((c) => c.name === "final")?.values[0]);
    // The KPI's final score is the newest history row (one scoring, not two).
    const kpi = decodeArrow(out(run("FSCORE", { security: "FIGI:DMG00DEMO055" }), "kpi"));
    expect(kpi.columns.find((c) => c.name === "value")?.values[0]).toBe(late.columns.find((c) => c.name === "final")?.values[0]);
  });

  it(".OSCBT and .TECHA: a bar's values do not depend on the window (start moved)", () => {
    const os = (start: string): Map<string, unknown[]> => rowsBy(out(run("OSCBT", { start, security_detail: "FIGI:DMG00DEMO033" }), "equity_curve"), "time", ["wr"]);
    const [a, b] = [os("2021-12-07"), os("2023-03-01")];
    const commonO = [...b.keys()].filter((k) => a.has(k));
    expect(commonO.length).toBeGreaterThan(80);
    for (const k of commonO) expect(b.get(k)).toEqual(a.get(k));
    const te = (start: string): Map<string, unknown[]> => rowsBy(out(run("TECHA", { start }), "chart"), "time", ["close", "sma_fast", "sma_slow", "bb_upper", "rsi", "macd", "macd_signal", "macd_hist"]);
    const [c, d] = [te("2023-12-07"), te("2025-06-02")];
    const commonT = [...d.keys()].filter((k) => c.has(k));
    expect(commonT.length).toBeGreaterThan(300);
    for (const k of commonT) expect(d.get(k)).toEqual(c.get(k));
  });

  it.each([...SAMPLE_SPECS.map((s) => [s.name]), ["VOLARB"]])(".%s: squant.query_hash covers the as_of", (name) => {
    const hashes = (asOf: string): Set<string> => new Set(run(name, {}, asOf).outputs.map((o) => decodeArrow(o.arrow).metadata.get("squant.query_hash") ?? ""));
    const a = hashes("2026-11-02T12:00:00Z");
    const b = hashes(DEMO_AS_OF);
    for (const h of b) expect(a.has(h), `${name} ${h}`).toBe(false);
    expect(hashes(DEMO_AS_OF)).toEqual(b);
  });
});

describe("sample-app review items (round 3)", () => {
  it(".FSCORE dist: the sector peers are a stacked segment, not whole bins coloured (nit 7)", () => {
    const r = run("FSCORE", { security: "FIGI:DMG00DEMO055" });
    const t = decodeArrow(out(r, "dist"));
    const o = renderOptions(t.metadata);
    expect(o["mode"]).toBe("stacked");
    expect(o["marked"]).toBeUndefined();
    expect((o["series"] as { column: string; label: string }[]).map((s) => s.column)).toEqual(["universe", "peers", "security"]);
    const final = decodeArrow(out(r, "final"));
    const sector = strings(final, "sector")[strings(final, "figi").indexOf("FIGI:DMG00DEMO055")] ?? "?";
    expect((o["series"] as { label: string }[])[1]?.label).toBe(`${sector} peers`);
    const col = (n: string): number[] => (t.columns.find((c) => c.name === n)?.values ?? []).map(Number);
    const [u, p, s] = [col("universe"), col("peers"), col("security")];
    // 50 securities in total; the other names of the sector are peers; the security itself is 1.
    expect([...u, ...p, ...s].reduce((a, b) => a + b, 0)).toBe(50);
    expect(p.reduce((a, b) => a + b, 0)).toBe(strings(final, "sector").filter((v) => v === sector).length - 1);
    expect(s.reduce((a, b) => a + b, 0)).toBe(1);
    expect(strings(t, "category")[s.indexOf(1)]).toBe(o["highlight"]);
    // A bin holding both universe and peer names keeps both (the peer count no longer recolours it).
    expect(u.some((v, i) => v > 0 && (p[i] ?? 0) > 0)).toBe(true);
  });

  it(".EARNMON: a past as_of shows the season reported by then; nothing visible → empty outputs, no fake rows (nit 8)", () => {
    // Before 2026Q3 opens, the 2026Q2 season (fully reported) is shown and reported as effective.
    const q2 = run("EARNMON", { season: "2026Q3" }, "2026-09-01T12:00:00Z");
    expect(out(q2, "reporters")).toBeDefined();
    expect(q2.outputs.find((o) => o.id === "reporters")?.rows).toBe(60);
    expect(decodeArrow(out(q2, "reporters")).metadata.get("squant.subtitle")).toContain("2026Q2");
    expect(effective(q2, "by_sector")).toEqual({ season: "2026Q2" });
    expect(decodeArrow(out(q2, "by_sector")).rows).toBe(8);
    // Before any season: every output is empty and says why; the bar chart has no rows (no axis).
    const none = run("EARNMON", { season: "2026Q3" }, "2026-04-13T12:00:00Z");
    for (const o of none.outputs) {
      expect(o.rows, o.id).toBe(0);
      expect(decodeArrow(o.arrow).metadata.get("squant.subtitle"), o.id).toContain("no company has reported by 2026-04-12");
    }
  });

  it(".EARNMON empty outputs render an empty-state Statement (bar: no axis, no draw call; table: no grid)", () => {
    const none = run("EARNMON", { season: "2026Q3" }, "2026-04-13T12:00:00Z");
    const box = document.createElement("div");
    document.body.append(box);
    const bar = findRenderer("Bar")?.render(box, out(none, "by_sector"), {});
    expect(box.querySelector(".sq-chart__empty")?.textContent).toMatch(/No data/);
    expect((box.querySelector("canvas") as HTMLCanvasElement).hidden).toBe(true);
    bar?.dispose();
    const table = findRenderer("Table")?.render(box, out(none, "reporters"), {});
    expect(box.querySelector(".sq-out-table__empty")?.textContent).toMatch(/No rows/);
    expect((box.querySelector(".sq-out-table__empty") as HTMLElement).hidden).toBe(false);
    expect((box.querySelector(".ui-table") as HTMLElement).hidden).toBe(true);
    table?.dispose();
  });

  it(".EQRV z-scores use a neutral (non-market) ramp with a cheap ← → rich legend (nit 13)", () => {
    const t = decodeArrow(out(run("EQRV"), "members"));
    const o = renderOptions(t.metadata) as { heat?: unknown; columns: Record<string, { bar?: { diverging?: boolean }; tone?: string }> };
    expect(o.heat).toBeUndefined();
    for (const c of ["z_own", "z_sector"]) {
      expect(o.columns[c]?.bar?.diverging).toBe(true);
      // No "signed" tone: the bar is neutral (cheap is not "down").
      expect(o.columns[c]?.tone).toBeUndefined();
    }
    expect(t.metadata.get("squant.subtitle")).toContain(EQRV_Z_LEGEND);
    expect(EQRV_Z_LEGEND).toBe("z: cheap ← → rich");
    const box = document.createElement("div");
    document.body.append(box);
    const h = findRenderer("Table")?.render(box, out(run("EQRV"), "members"), renderOptions(t.metadata));
    const zCells = [...box.querySelectorAll(".ui-table__row")].slice(0, 20).flatMap((r) => [...r.querySelectorAll(".ui-ibar")]);
    expect(zCells.length).toBeGreaterThan(0);
    for (const b of zCells) {
      expect(b.className).toContain("ui-ibar--neutral");
      expect(b.className).not.toMatch(/ui-ibar--(up|down)/);
    }
    expect(box.querySelector(".ui-heat--n3, .ui-heat--p3")).toBeNull();
    h?.dispose();
  });

  it(".OSCBT KDE overflow notes are per series with each series' own extreme (nit 15)", () => {
    expect(overflowNotes([{ label: "Total return", values: [0.1, 2.4, 1.9] }, { label: "Max return", values: [0.2, 3.1] }, { label: "Min return", values: [-0.9, 0] }], [-0.5, 1.5])).toEqual({
      left: "Min return 1 below, to −90.0%",
      right: "Total return 2 above, to +240.0% · Max return 1 above, to +310.0%",
    });
    const r = run("OSCBT");
    const k = decodeArrow(out(r, "kde"));
    const o = renderOptions(k.metadata) as { xRange: [number, number]; edges: { left?: string; right?: string } };
    const m = decodeArrow(out(r, "stock_metrics"));
    const vals = (c: string): number[] => (m.columns.find((x) => x.name === c)?.values ?? []).map(Number);
    const expected = overflowNotes(
      [
        { label: "Total return", values: vals("total_return") },
        { label: "Max return", values: vals("max_return") },
        { label: "Min return", values: vals("min_return") },
      ],
      o.xRange,
    );
    expect(o.edges).toEqual(expected);
    // The pooled "N above X%" form is gone: every note names its series.
    for (const part of `${o.edges.left ?? ""} · ${o.edges.right ?? ""}`.split(" · ").filter((x) => x.trim() !== "")) expect(part).toMatch(/^(Total|Max|Min) return \d+ (above|below), to [+−]?\d/);
    expect(o.edges.right ?? "").toContain("Max return");
  });

  it(".TECHA legend: one Bollinger entry covering both bands (nit 10)", () => {
    const o = renderOptions(decodeArrow(out(run("TECHA"), "chart")).metadata) as { series: { column: string; lower?: string; label: string; type?: string }[] };
    const bands = o.series.filter((s) => s.column === "bb_upper" || s.column === "bb_lower" || s.type === "band");
    expect(bands).toEqual([{ column: "bb_upper", lower: "bb_lower", label: BOLLINGER_LABEL, type: "band", color: "text-muted" }]);
    expect(BOLLINGER_LABEL).toMatch(/Bollinger band.*upper – lower/);
    // The legend value of a band reads "lower – upper" at a bar.
    expect(entryText({ at: new Map([[1, 104.5]]), lowerAt: new Map([[1, 96.25]]), fmt: "num2" }, 1)).toBe("96.25 – 104.50");
    expect(entryText({ at: new Map([[1, 104.5]]), lowerAt: undefined, fmt: "num2" }, 1)).toBe("104.50");
  });

  it(".ECODASH 'Known at' is wide enough for a full date and each cell's title is the full instant (nit 11)", () => {
    const t = decodeArrow(out(run("ECODASH"), "table"));
    const o = renderOptions(t.metadata) as { columns: Record<string, { width?: string }> };
    expect(Number.parseInt(o.columns["known_at"]?.width ?? "0", 10)).toBeGreaterThanOrEqual(96);
    const box = document.createElement("div");
    document.body.append(box);
    const h = findRenderer("Table")?.render(box, out(run("ECODASH"), "table"), renderOptions(t.metadata));
    const idx = t.columns.findIndex((c) => c.name === "known_at");
    const cell = box.querySelector(".ui-table__row")?.children[idx]?.querySelector("span") as HTMLElement;
    expect(cell.textContent).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(cell.title).toMatch(/^\d{4}-\d{2}-\d{2}T00:00:00Z$/);
    // Every text cell of the table carries its full text as a title (cells may truncate).
    for (const span of box.querySelectorAll<HTMLElement>(".ui-table__row span:not(.ui-ibar)")) if ((span.textContent ?? "") !== "" && span.children.length === 0) expect(span.title, span.textContent ?? "").not.toBe("");
    h?.dispose();
  });
});

// ---- end-to-end through the dot-app host ----

interface Rendered {
  readonly output: string;
  readonly arrow: ArrayBuffer;
}
function recording(): { renderers: (k: OutputKind) => OutputRenderer | undefined; calls: Rendered[] } {
  const calls: Rendered[] = [];
  const renderers = (kind: OutputKind): OutputRenderer | undefined => {
    const real = findRenderer(kind);
    if (real === undefined) return undefined;
    return {
      kind,
      render(c, a, o, s) {
        calls.push({ output: c.closest<HTMLElement>("[data-output]")?.dataset["output"] ?? "", arrow: a });
        return real.render(c, a, o, s);
      },
    };
  };
  return { renderers, calls };
}
const lastFor = (calls: readonly Rendered[], id: string): ArrayBuffer | undefined => calls.filter((c) => c.output === id).at(-1)?.arrow;

// Work-done bounds of the dot-app host (SPEC-0016 §5 "selection → re-run → repaint" and function-tab
// switch budgets, A1.1 P-6 method: no wall clock in the default suite).
/** Runs started by one row selection. */
const SELECTION_RUNS = 1;
/** Renderer `render()` calls per output for one selection re-run. */
const SELECTION_RENDERS_PER_OUTPUT = 1;
/** DOM elements created when switching back to an already mounted function tab. */
const TAB_SWITCH_NEW_NODES = 0;

describe("sample apps through the dot-app host (demo client)", () => {
  it("every sample renders all its outputs; .EARNMON bubble shows 'renderer unavailable · N rows'", async () => {
    for (const spec of SAMPLE_SPECS) {
      const box = document.createElement("div");
      document.body.append(box);
      const m = mountDotApp(box, adaptShell(box, mountCtx(`.${spec.name}`)), { client: demoPicked() });
      // Bodies start with a loading skeleton; an output has rendered once its rows meta is set.
      await until(() => spec.outputs.every((o) => /rows/.test(box.querySelector(`[data-output="${o.id}"] .sq-out__meta`)?.textContent ?? "")));
      if (spec.name === "EARNMON") expect(box.querySelector('[data-output="bubble"]')?.textContent).toMatch(/renderer unavailable\s*· 60 rows/);
      else expect(box.querySelector(".sq-out__unavailable")).toBeNull();
      m.unmount();
    }
  });

  it(".FSCORE row selection in Final score fills the Security detail tab with that security (work done: one run, one render per output)", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box);
    const rec = recording();
    const picked = demoPicked();
    const runs: unknown[] = [];
    const orig = picked.client.control.bind(picked.client);
    picked.client.control = (<T>(op: string, payload: unknown): Promise<T> => {
      if (op === "studio.app.run") runs.push(payload);
      return orig<T>(op, payload);
    }) as typeof picked.client.control;
    const m = mountDotApp(box, adaptShell(box, mountCtx(".FSCORE")), { client: picked, renderers: rec.renderers });
    await until(() => box.querySelectorAll('[data-output="final"] [data-key]').length === 50 && box.querySelector("[data-busy]") === null);
    const row = box.querySelectorAll<HTMLElement>('[data-output="final"] [data-key]')[9] as HTMLElement;
    const name = row.textContent?.match(/Demo Co \d\d/)?.[0] ?? "?";
    const [runs0, renders0] = [runs.length, rec.calls.length];
    row.click();
    await until(() => (box.querySelector('[data-output="kpi"]')?.textContent ?? "").includes(name) && box.querySelector("[data-busy]") === null);
    // Selection → re-run → repaint: exactly one run and one render per output, nothing more.
    expect(runs.length - runs0).toBe(SELECTION_RUNS);
    expect(rec.calls.length - renders0).toBe(SELECTION_RENDERS_PER_OUTPUT * (findDemoApp("FSCORE")?.spec.outputs.length ?? 0));
    const nodes = (): number => box.querySelectorAll("*").length;
    h.select("Security detail");
    expect((box.querySelector('[data-view="Security detail"]') as HTMLElement).hidden).toBe(false);
    expect(box.querySelector('[data-output="peers"]')?.textContent).toContain(name);
    // Switching between mounted tabs creates no DOM and renders nothing.
    const [n0, r0] = [nodes(), rec.calls.length];
    h.select("Final score");
    h.select("Security detail");
    expect(nodes() - n0).toBe(TAB_SWITCH_NEW_NODES);
    expect(rec.calls.length - r0).toBe(0);
    m.unmount();
    h.unregister();
  });

  it(".OSCBT stock_metrics row click sets security_detail and updates the equity curve", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const rec = recording();
    const m = mountDotApp(box, adaptShell(box, mountCtx(".OSCBT")), { client: demoPicked(), renderers: rec.renderers });
    await until(() => box.querySelectorAll('[data-output="stock_metrics"] [data-key]').length === 40 && lastFor(rec.calls, "equity_curve") !== undefined);
    expect(labels(lastFor(rec.calls, "equity_curve") as ArrayBuffer)[0]).toContain("Demo Co 01");
    const row = box.querySelectorAll<HTMLElement>('[data-output="stock_metrics"] [data-key]')[4] as HTMLElement;
    row.click();
    await until(() => labels(lastFor(rec.calls, "equity_curve") as ArrayBuffer)[0]?.includes("Demo Co 05") === true);
    m.unmount();
  });

  it(".BONDRV matrix cell click updates both pair charts", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const rec = recording();
    const m = mountDotApp(box, adaptShell(box, mountCtx(".BONDRV")), { client: demoPicked(), renderers: rec.renderers });
    await until(() => box.querySelector('[data-output="zmatrix"] [data-cell]') !== null && lastFor(rec.calls, "pair_z") !== undefined);
    const cells = [...box.querySelectorAll<HTMLElement>('[data-output="zmatrix"] [data-cell]')];
    const before = { s: lastFor(rec.calls, "pair_spread"), z: lastFor(rec.calls, "pair_z") };
    const target = cells.find((c) => !c.classList.contains("is-selected") && (c.dataset["cell"] ?? "").startsWith("Demo 2.75")) as HTMLElement;
    const [a, b] = (target.dataset["cell"] ?? "").split("|");
    target.click();
    await until(() => lastFor(rec.calls, "pair_spread") !== before.s && lastFor(rec.calls, "pair_z") !== before.z);
    const spread = labels(lastFor(rec.calls, "pair_spread") as ArrayBuffer);
    expect(spread[0]).toContain(a ?? "?");
    expect(spread[1]).toContain(b ?? "?");
    expect(box.querySelector('[data-output="zmatrix"] .is-selected')?.getAttribute("data-cell")).toBe(target.dataset["cell"]);
    m.unmount();
  });

  it(".ECODASH country selection on the map updates the series", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const rec = recording();
    const m = mountDotApp(box, adaptShell(box, mountCtx(".ECODASH")), { client: demoPicked(), renderers: rec.renderers });
    await until(() => box.querySelector('[data-output="map"] canvas') !== null && lastFor(rec.calls, "series") !== undefined);
    expect(labels(lastFor(rec.calls, "series") as ArrayBuffer)[0]).toContain("Brazil");
    const canvas = box.querySelector('[data-output="map"] canvas') as HTMLCanvasElement;
    // Keyboard selection: focus the map, step to the second country (Canada), Enter.
    canvas.dispatchEvent(new FocusEvent("focus"));
    canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight" }));
    canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await until(() => labels(lastFor(rec.calls, "series") as ArrayBuffer)[0]?.includes("Canada") === true);
    m.unmount();
  });

  it(".ECODASH mounted and unmounted 20 times leaves the DOM at its baseline (tooltip, legends, observers released)", async () => {
    const count = (): number => document.body.querySelectorAll("*").length;
    const cycle = async (): Promise<void> => {
      const box = document.createElement("div");
      document.body.append(box);
      const m = mountDotApp(box, adaptShell(box, mountCtx(".ECODASH")), { client: demoPicked() });
      await until(() => ["map", "series", "table"].every((id) => /rows/.test(box.querySelector(`[data-output="${id}"] .sq-out__meta`)?.textContent ?? "")));
      // Walk the map by keyboard so the tooltip anchor and the kit tooltip are exercised.
      const canvas = box.querySelector('[data-output="map"] canvas') as HTMLCanvasElement;
      canvas.dispatchEvent(new FocusEvent("focus"));
      canvas.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight" }));
      await new Promise((r) => setTimeout(r, 80));
      m.unmount();
      box.remove();
    };
    const before = count();
    await cycle();
    // The kit's shared top layer (one tooltip element) persists by design; nothing else may.
    const warm = count();
    const layer = document.body.querySelectorAll(".ui-layer, .ui-layer *").length;
    expect(warm - before).toBeLessThanOrEqual(layer);
    for (let i = 0; i < 20; i += 1) await cycle();
    expect(count()).toBe(warm);
  });
});

