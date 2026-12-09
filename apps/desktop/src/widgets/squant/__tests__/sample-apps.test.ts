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
import { ordinal } from "../demo/apps/calendar";
import { DEMO_BASE_SEED, findDemoApp } from "../demo/apps/index";
import { METRIC_COLUMNS } from "../demo/apps/oscbt";
import { SAMPLE_SPECS } from "../demo/apps/specs";
import type { DemoAppDef, DemoRun } from "../demo/apps/types";
import { DEMO_AS_OF } from "../demo/universe";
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
  const AS_OFS = ["2020-03-15T21:00:00Z", "2024-06-28T21:00:00Z", DEMO_AS_OF];
  it.each(SAMPLE_SPECS.map((s) => [s.name]))(".%s emits no date, known_at or max_known_at after as_of", (name) => {
    for (const asOf of AS_OFS) {
      const limit = Date.parse(asOf);
      const r = run(name, { as_of: asOf }, asOf);
      for (const o of r.outputs) {
        const t = decodeArrow(o.arrow);
        expect(t.metadata.get("squant.as_of")).toBe(asOf);
        for (const c of t.columns) {
          if (!c.temporal) continue;
          for (const v of c.values) if (typeof v === "number") expect(v, `${name}.${o.id}.${c.name} @ ${asOf}`).toBeLessThanOrEqual(limit);
        }
        const mk = t.metadata.get("squant.max_known_at");
        if (mk !== undefined) expect(Date.parse(mk), `${name}.${o.id} max_known_at @ ${asOf}`).toBeLessThanOrEqual(limit);
      }
    }
  });

  it("calendars end at the last observation ≤ as_of (month ends, release lags, windows, report dates)", () => {
    const iso = (ms: unknown): string => new Date(Number(ms)).toISOString().slice(0, 10);
    // FSCORE history: the last month end ≤ 2026-12-07 is 2026-11-30 (newest row first).
    expect(iso(decodeArrow(out(run("FSCORE"), "evolution")).columns[0]?.values[0])).toBe("2026-11-30");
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
    // OSCBT windows clamp to as_of and keep their length.
    const os = decodeArrow(out(run("OSCBT", {}, "2024-06-28T21:00:00Z"), "equity_curve")).columns[0]?.values ?? [];
    expect(iso(os.at(-1))).toBe("2024-06-28");
    expect(Number(os.at(-1)) - Number(os[0])).toBeGreaterThan(4.9 * 365 * 86_400_000);
    // EARNMON before the season opens: nobody has reported yet.
    expect(run("EARNMON", {}, "2026-10-01T21:00:00Z").outputs.find((o) => o.id === "reporters")?.rows).toBe(0);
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

  it(".FSCORE row selection in Final score fills the Security detail tab with that security", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box);
    const m = mountDotApp(box, adaptShell(box, mountCtx(".FSCORE")), { client: demoPicked() });
    await until(() => box.querySelectorAll('[data-output="final"] [data-key]').length === 50);
    const row = box.querySelectorAll<HTMLElement>('[data-output="final"] [data-key]')[9] as HTMLElement;
    const name = row.textContent?.match(/Demo Co \d\d/)?.[0] ?? "?";
    const t0 = performance.now();
    row.click();
    await until(() => (box.querySelector('[data-output="kpi"]')?.textContent ?? "").includes(name));
    const ms = performance.now() - t0;
    expect(ms, `selection → re-run → repaint ${ms.toFixed(1)} ms`).toBeLessThan(300);
    h.select("Security detail");
    expect((box.querySelector('[data-view="Security detail"]') as HTMLElement).hidden).toBe(false);
    expect(box.querySelector('[data-output="peers"]')?.textContent).toContain(name);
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

