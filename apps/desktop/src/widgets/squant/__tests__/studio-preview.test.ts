// @vitest-environment jsdom
// SPEC-0016 §4.3.2 notebook preview (review round 3, item 14 and the as_of finding):
// - every number printed in a notebook's text output equals the value of the demo generator run that
//   the neighbouring chart draws (same app, same params, same as_of), and chart captions state no
//   window of their own: the chart head shows the generator's subtitle (its real window);
// - the preview runs at the active project's as_of ("now" → the demo as-of, a fixed instant as is)
//   and re-renders its text, charts and app cards when the toolbar as_of changes.
// Expected values are computed here straight from the generators, never from the preview's code.
import { afterEach, describe, expect, it } from "vitest";
import { DEMO_BASE_SEED, type DemoOutput, findDemoApp } from "../demo/apps";
import { DEMO_PROJECTS } from "../demo/projects";
import { DEMO_AS_OF } from "../demo/universe";
import { type DecodedTable, arrowInfo, decodeArrow, numbers, strings } from "../shared/arrow";
import type { SquantTabEnv } from "../shared/env";
import { initialValues } from "../shared/params";
import { subtitleMeta } from "../shared/wire";
import { mountStudio } from "../studio/studio";
import { demoPicked, loadAppServices, testShell, until } from "./helpers";

afterEach(() => document.body.replaceChildren());

const EQUITY = "01JF8Z6N4QDEM0PR0JECT00001";
const MACRO = "01JF8Z6N4QDEM0PR0JECT00002"; // as_of_default 2026-12-05T21:00:00Z
const CREDIT = "01JF8Z6N4QDEM0PR0JECT00003";

function run(app: string, asOf: string): readonly DemoOutput[] {
  const def = findDemoApp(app);
  if (def === undefined) throw new Error(app);
  return def.generate(initialValues(def.spec), { seed: DEMO_BASE_SEED + def.appIndex, asOf }).outputs;
}
function table(app: string, output: string, asOf: string): DecodedTable {
  const o = run(app, asOf).find((x) => x.id === output);
  if (o === undefined) throw new Error(`${app}.${output}`);
  return decodeArrow(o.arrow);
}
const day = (ms: number): string => new Date(ms).toISOString().slice(0, 10);

function studioEnv(): SquantTabEnv {
  return { client: demoPicked().client, demo: true, shell: testShell(), loadApps: loadAppServices, panelId: "p1", showTab: () => undefined, openInStudio: () => undefined, openSqqBuilder: () => undefined, openHelp: () => undefined, openCommand: () => undefined };
}

/** Rows of the text-table output of a cell (the preview renders aligned text as a kit table). */
function outputRows(box: HTMLElement, cellId: string): string[][] {
  const cell = box.querySelector(`[data-cell-id="${cellId}"]`) as HTMLElement;
  const rows = [...cell.querySelectorAll<HTMLElement>(".sq-nb__outs .ui-table__row")];
  return rows.map((r) => [...r.querySelectorAll(".ui-table__td")].map((c) => (c.textContent ?? "").trim()));
}
function outputText(box: HTMLElement, cellId: string): string {
  return (box.querySelector(`[data-cell-id="${cellId}"] .sq-nb__outs`)?.textContent ?? "").trim();
}

async function open(projectId: string, path?: string): Promise<{ box: HTMLElement; s: ReturnType<typeof mountStudio> }> {
  const box = document.createElement("div");
  document.body.append(box);
  const s = mountStudio(box, studioEnv());
  await until(() => box.querySelector(".sq-nb__cell") !== null);
  s.openProject(projectId, path);
  const name = DEMO_PROJECTS.find((p) => p.summary.id === projectId)?.summary.name;
  await until(() => box.querySelector(".sq-tb__project")?.textContent === name);
  const nb = path ?? DEMO_PROJECTS.find((p) => p.summary.id === projectId)?.notebooks[0]?.path ?? "";
  const last = DEMO_PROJECTS.find((p) => p.summary.id === projectId)?.notebooks.find((n) => n.path === nb)?.cells.at(-1)?.id ?? "";
  await until(() => box.querySelector(`[data-cell-id="${last}"]`) !== null);
  return { box, s };
}

/** Commits a fixed as_of through the toolbar's instant field (as a user would). */
function setFixedAsOf(box: HTMLElement, v: string): void {
  const asof = box.querySelector("[data-sq-asof]") as HTMLElement;
  const fixedSeg = [...asof.querySelectorAll<HTMLElement>(".ui-seg__item")].find((x) => x.textContent === "Fixed") as HTMLElement;
  if (fixedSeg.getAttribute("aria-checked") !== "true") fixedSeg.click();
  const input = asof.querySelector("input") as HTMLInputElement;
  input.value = v;
  input.dispatchEvent(new Event("input", { bubbles: true }));
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
}

function expectCpiTail(box: HTMLElement, asOf: string): void {
  const series = table("ECODASH", "series", asOf);
  const time = numbers(series, "time");
  const value = numbers(series, "value");
  const want = [time.length - 3, time.length - 2, time.length - 1].map((i) => ({ date: day(time[i] ?? 0), value: value[i] ?? Number.NaN }));
  const rows = outputRows(box, "m2");
  expect(rows.length).toBe(3);
  rows.forEach((r, i) => {
    expect(r[0]).toBe(want[i]?.date);
    expect(Number(r[1])).toBe(want[i]?.value);
    // Each print was known after its month and no later than the as_of (Rule D3).
    expect(r[2] ?? "").toMatch(/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/);
    expect((r[2] ?? "") > `${want[i]?.date}T23:59:59Z`).toBe(true);
    expect((r[2] ?? "") <= asOf).toBe(true);
  });
}

describe("notebook preview: text outputs come from the generator runs the charts draw", () => {
  it("Macro monitor: the Brazil CPI tail equals the ECODASH series at the project's as_of", async () => {
    const { box, s } = await open(MACRO);
    expectCpiTail(box, "2026-12-05T21:00:00Z");
    // The chart next to it draws the same run (same app, output and as_of).
    const chart = box.querySelector('[data-sq-chart="ECODASH:series"]') as HTMLElement;
    expect(chart.dataset["asOf"]).toBe("2026-12-05T21:00:00Z");
    s.unmount();
  });

  it("Equity factor research: z-scores, the top-5 ranking and the value screen equal the FSCORE run", async () => {
    const { box, s } = await open(EQUITY);
    const quant = table("FSCORE", "quant", DEMO_AS_OF);
    const qFigi = strings(quant, "figi");
    const zs = ["z_value", "z_quality", "z_momentum"].map((c) => numbers(quant, c));
    const zRows = outputRows(box, "c3-query");
    expect(zRows.length).toBe(3);
    zRows.forEach((r, i) => {
      expect(r[0]).toBe(DEMO_AS_OF.slice(0, 10));
      expect(r[1]).toBe(qFigi[i]);
      zs.forEach((col, k) => expect(Number(r[2 + k])).toBeCloseTo(col[i] ?? Number.NaN, 2));
      expect(r[5]).toBe(strings(quant, "sector")[i]);
    });
    expect(outputText(box, "c3-query")).toContain(`${quant.rows - 3} more rows (${quant.rows} × 6)`);
    const fin = table("FSCORE", "final", DEMO_AS_OF);
    const top = outputRows(box, "c5-score");
    expect(top.length).toBe(5);
    top.forEach((r, i) => {
      expect(r[1]).toBe(strings(fin, "figi")[i]);
      expect(r[2]).toBe(strings(fin, "sector")[i]);
      expect(Number(r[3])).toBeCloseTo(numbers(fin, "final")[i] ?? Number.NaN, 2);
    });
    // The distribution chart and the app card run at the same as_of.
    expect((box.querySelector('[data-sq-chart="FSCORE:dist"]') as HTMLElement).dataset["asOf"]).toBe(DEMO_AS_OF);
    expect((box.querySelector('[data-sq-app-card="FSCORE"]') as HTMLElement).dataset["asOf"]).toBe(DEMO_AS_OF);
    s.unmount();

    // Value screen notebook: P/E below 15 and ROE above 12 % (as its markdown states) over the same members.
    const v = await open(EQUITY, "notebooks/value_screen.ipynb");
    const md = v.box.querySelector('[data-cell-id="s1"]')?.textContent ?? "";
    expect(md).toContain("P/E below 15 and ROE above 12 %");
    const pe = numbers(quant, "pe");
    const roe = numbers(quant, "roe");
    const pass = qFigi.map((f, i) => ({ f, pe: pe[i] ?? Number.NaN, roe: roe[i] ?? Number.NaN })).filter((r) => r.pe < 15 && r.roe > 0.12);
    expect(outputText(v.box, "s2")).toBe(`(${pass.length}, 5)`);
    const head = [...pass].sort((a, b) => a.pe - b.pe || (a.f < b.f ? -1 : 1)).slice(0, 3);
    const rows = outputRows(v.box, "s3");
    expect(rows.map((r) => r[1])).toEqual(head.map((h) => h.f));
    rows.forEach((r, i) => {
      expect(Number(r[2])).toBeCloseTo(head[i]?.pe ?? Number.NaN, 2);
      expect(Number(r[3])).toBeCloseTo(head[i]?.roe ?? Number.NaN, 4);
    });
    v.s.unmount();
  });

  it("chart captions state no window of their own; the head shows the generator's subtitle (Credit: 3-year daily spreads)", async () => {
    for (const p of DEMO_PROJECTS)
      for (const nb of p.notebooks)
        for (const c of nb.cells)
          for (const m of (c.output ?? "").matchAll(/^\[chart: \.[A-Z]+ [\w-]+\] (.*)$/gm)) {
            // A caption that quotes a lookback or a count would drift from the chart it labels.
            expect(m[1] ?? "", `${nb.path} ${c.id}`).not.toMatch(/\d|lookback/i);
          }
    const { box, s } = await open(CREDIT);
    const chart = box.querySelector('[data-sq-chart="BONDRV:pair_spread"]') as HTMLElement;
    const out = run("BONDRV", DEMO_AS_OF).find((o) => o.id === "pair_spread") as DemoOutput;
    const sub = subtitleMeta(arrowInfo(out.arrow).metadata) ?? "";
    expect(chart.querySelector(".sq-nb__chart-sub")?.textContent).toBe(sub);
    // The chart window is the generator's (≈ 3 years of weekdays to the as_of), not 90 days.
    const t = numbers(decodeArrow(out.arrow), "time");
    expect((t[t.length - 1] ?? 0) - (t[0] ?? 0)).toBeGreaterThan(2.5 * 365 * 86_400_000);
    expect(chart.querySelector(".sq-nb__chart-title")?.textContent).not.toMatch(/\d|lookback/i);
    s.unmount();
  });
});

describe("notebook preview: the project's as_of", () => {
  it("a fixed as_of from the toolbar re-renders the text output and the chart at that instant", async () => {
    const { box, s } = await open(MACRO);
    expectCpiTail(box, "2026-12-05T21:00:00Z");
    setFixedAsOf(box, "2026-06-30T21:00:00Z");
    await until(() => (box.querySelector('[data-sq-chart="ECODASH:series"]') as HTMLElement | null)?.dataset["asOf"] === "2026-06-30T21:00:00Z");
    expectCpiTail(box, "2026-06-30T21:00:00Z");
    expect(box.querySelector('.sq-studio__status [data-seg="asof"] .sq-status__value')?.textContent).toBe("2026-06-30T21:00:00Z");
    // "Now" goes back to the demo as-of on the demo client.
    const now = [...box.querySelectorAll<HTMLElement>("[data-sq-asof] .ui-seg__item")].find((x) => x.textContent === "Now") as HTMLElement;
    now.click();
    await until(() => (box.querySelector('[data-sq-chart="ECODASH:series"]') as HTMLElement | null)?.dataset["asOf"] === DEMO_AS_OF);
    expectCpiTail(box, DEMO_AS_OF);
    s.unmount();
  });

  it("the app card's figures follow the project's as_of", async () => {
    const { box, s } = await open(EQUITY);
    const card = (): HTMLElement => box.querySelector('[data-sq-app-card="FSCORE"]') as HTMLElement;
    expect(card().dataset["asOf"]).toBe(DEMO_AS_OF);
    setFixedAsOf(box, "2025-12-31T21:00:00Z");
    await until(() => card()?.dataset["asOf"] === "2025-12-31T21:00:00Z");
    expect((box.querySelector('[data-sq-chart="FSCORE:dist"]') as HTMLElement).dataset["asOf"]).toBe("2025-12-31T21:00:00Z");
    s.unmount();
  });
});
