// @vitest-environment jsdom
// Review round 3, items 3 and 4 (SPEC-0016 §4.5 renderers): every chart (Bar, Line, Radar,
// Choropleth, TimeSeries) is ONE focus stop named by the output title and subtitle, arrow keys move
// a focused point announced in a polite live region, "Open as table" (T or the button) shows the
// same Arrow data as a kit DataTable and back; a keyboard tooltip yields to the pointer and blur.
import { afterAll, afterEach, describe, expect, it } from "vitest";
import type { OutputRenderer, OutputRendererHandle } from "../apps/contracts";
import { accessibleName } from "../apps/renderers/a11y";
import { BAR_RENDERER } from "../apps/renderers/bar";
import { CHOROPLETH_RENDERER } from "../apps/renderers/choropleth";
import { LINE_RENDERER } from "../apps/renderers/line";
import { RADAR_RENDERER } from "../apps/renderers/radar";
import { TIMESERIES_RENDERER } from "../apps/renderers/timeseries";
import { visibleTooltip } from "../../../ui/Tooltip";
import { buildArrow, date, f64, utf8 } from "../demo/arrow";
import { installRendererEnv } from "./renderer-env";

const restoreEnv = installRendererEnv();
afterAll(() => restoreEnv());
afterEach(() => document.body.replaceChildren());

const meta = { asOf: "2026-12-07T21:00:00Z", queryHash: "a11y" };
const DAY = 86_400_000;
const days = (n: number): number[] => Array.from({ length: n }, (_, i) => Date.UTC(2026, 10, 2) + i * DAY);

const FIXTURES: readonly [string, OutputRenderer, () => ArrayBuffer, number, string][] = [
  [
    "Bar",
    BAR_RENDERER,
    () => buildArrow({ category: utf8(["Sector A", "Sector B", "Sector C"]), total: f64([0.12, -0.05, 0.3]) }, { ...meta, render: { format: "pct", series: [{ column: "total", label: "Total" }] } }),
    3,
    "Sector B · −5.0% total",
  ],
  [
    "Line",
    LINE_RENDERER,
    () => buildArrow({ x: f64([0, 1, 2, 3]), a: f64([1, 2, 3, 4]), b: f64([4, 3, 2, 1]) }, { ...meta, render: { series: [{ column: "a", label: "Alpha" }, { column: "b", label: "Beta" }] } }),
    4,
    "1.00 · Alpha 2.00 · Beta 3.00",
  ],
  [
    "Radar",
    RADAR_RENDERER,
    () => buildArrow({ axis: utf8(["Value", "Quality", "Momentum"]), security: f64([80, 55, 62]) }, { ...meta, render: { min: 0, max: 100 } }),
    3,
    "Quality · security 55.00",
  ],
  [
    "Choropleth",
    CHOROPLETH_RENDERER,
    () => buildArrow({ iso3: utf8(["BRA", "USA"]), value: f64([4.6, 2.9]), label: utf8(["Brazil", "United States"]) }, { ...meta, render: { scale: "sequential", unit: "%" } }),
    2,
    "United States · 2.9%",
  ],
];

/** Mounts a renderer inside an output frame shaped like the dot-app host's (title + subtitle ids). */
function inFrame(r: OutputRenderer, arrow: ArrayBuffer, title: string, subtitle: string): { frame: HTMLElement; h: OutputRendererHandle } {
  const frame = document.createElement("section");
  const t = document.createElement("span");
  t.id = `t-${Math.random().toString(36).slice(2)}`;
  t.textContent = title;
  const s = document.createElement("span");
  s.id = `${t.id}-sub`;
  s.textContent = subtitle;
  const body = document.createElement("div");
  body.dataset["sqLabelledby"] = `${t.id} ${s.id}`;
  frame.append(t, s, body);
  document.body.append(frame);
  return { frame, h: r.render(body, arrow, {}) };
}
const tabbable = (root: HTMLElement): HTMLElement[] => [...root.querySelectorAll<HTMLElement>("*")].filter((n) => n.tabIndex >= 0 && !n.closest("[hidden]"));
const key = (target: HTMLElement, k: string): void => {
  target.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
};
const live = (root: HTMLElement): string => root.querySelector('[aria-live="polite"]')?.textContent ?? "";

describe.each(FIXTURES)("%s chart accessibility", (name, renderer, fixture, rows, secondPoint) => {
  it("is one focus stop named by the output title and subtitle", () => {
    const { frame, h } = inFrame(renderer, fixture(), "Sector returns", "mean per sector · % return");
    const stops = tabbable(frame);
    expect(stops.length, `${name} focus stops`).toBe(1);
    const focus = stops[0] as HTMLElement;
    expect(focus.tagName).toBe("CANVAS");
    expect(focus.getAttribute("role")).toBe("application");
    const accName = accessibleName(focus);
    expect(accName).toContain("Sector returns");
    expect(accName).toContain("mean per sector · % return");
    expect(accName).toMatch(/chart|map/i);
    h.dispose();
  });

  it("arrow keys move the focused point and a polite live region announces it", () => {
    const { frame, h } = inFrame(renderer, fixture(), "T", "S");
    const canvas = frame.querySelector("canvas") as HTMLCanvasElement;
    expect(frame.querySelectorAll('[aria-live="polite"]').length).toBe(1);
    canvas.dispatchEvent(new FocusEvent("focus"));
    expect(live(frame)).not.toBe("");
    key(canvas, "ArrowRight");
    expect(live(frame)).toContain(secondPoint);
    h.dispose();
  });

  it("Open as table (T) shows the same Arrow rows in a kit DataTable, and back", () => {
    const { frame, h } = inFrame(renderer, fixture(), "T", "S");
    const canvas = frame.querySelector("canvas") as HTMLCanvasElement;
    const button = frame.querySelector<HTMLButtonElement>('[data-sq-action="chart-table"]') as HTMLButtonElement;
    expect(button.textContent).toBe("Open as table");
    expect(button.tabIndex).toBe(-1);
    key(canvas, "t");
    const table = frame.querySelector(".sq-chart__table [role='table']");
    expect(table).not.toBeNull();
    expect(frame.querySelectorAll(".sq-chart__table .ui-table__row").length).toBe(rows);
    expect((frame.querySelector(".sq-chart__plot") as HTMLElement).hidden).toBe(true);
    expect(button.textContent).toBe("Back to chart");
    expect(document.activeElement).toBe(button);
    button.click();
    expect(frame.querySelector(".sq-chart__table")).toBeNull();
    expect((frame.querySelector(".sq-chart__plot") as HTMLElement).hidden).toBe(false);
    expect(button.textContent).toBe("Open as table");
    h.dispose();
    expect(frame.querySelector(".sq-chart")).toBeNull();
  });
});

describe("TimeSeries chart accessibility", () => {
  const tsArrow = (): ArrayBuffer =>
    buildArrow(
      { time: date(days(5)), close: f64([100, 101.5, 99.25, 102, 103]), upper: f64([104, 105, 104, 106, 107]), lower: f64([96, 97, 95, 98, 99]) },
      { ...meta, render: { series: [{ column: "close", label: "Price", type: "line" }, { column: "upper", lower: "lower", label: "Band", type: "band" }] } },
    );

  it("the plot is one focus stop named by title and subtitle; arrow keys announce date, series and values", () => {
    const { frame, h } = inFrame(TIMESERIES_RENDERER, tsArrow(), "Price and indicators", "daily OHLC");
    const plot = frame.querySelector(".sq-chart__plot") as HTMLElement;
    const stops = tabbable(frame);
    expect(stops).toEqual([plot]);
    expect(plot.getAttribute("role")).toBe("application");
    const accName = accessibleName(plot);
    expect(accName).toContain("Price and indicators");
    expect(accName).toContain("daily OHLC");
    plot.dispatchEvent(new FocusEvent("focus"));
    // Focus starts on the latest bar; the band reads "lower – upper".
    expect(live(frame)).toBe("2026-11-06 · Price 103.00 · Band 99.00 – 107.00");
    key(plot, "ArrowLeft");
    expect(live(frame)).toBe("2026-11-05 · Price 102.00 · Band 98.00 – 106.00");
    key(plot, "Home");
    expect(live(frame)).toContain("2026-11-02 · Price 100.00");
    h.dispose();
  });

  it("T opens the same rows as a table and back", () => {
    const { frame, h } = inFrame(TIMESERIES_RENDERER, tsArrow(), "T", "S");
    const plot = frame.querySelector(".sq-chart__plot") as HTMLElement;
    key(plot, "T");
    expect(frame.querySelectorAll(".sq-chart__table .ui-table__row").length).toBe(5);
    expect(plot.hidden).toBe(true);
    (frame.querySelector('[data-sq-action="chart-table"]') as HTMLButtonElement).click();
    expect(frame.querySelector(".sq-chart__table")).toBeNull();
    expect(plot.hidden).toBe(false);
    h.dispose();
  });
});

describe("keyboard tooltip yields to the pointer (nit 16)", () => {
  const wait = (ms: number): Promise<void> => new Promise((r) => setTimeout(r, ms));
  const [, renderer, fixture] = FIXTURES[0] as (typeof FIXTURES)[number];

  it("pointer movement elsewhere hides the keyboard tooltip; blur hides it", async () => {
    const { frame, h } = inFrame(renderer, fixture(), "T", "S");
    const canvas = frame.querySelector("canvas") as HTMLCanvasElement;
    canvas.dispatchEvent(new FocusEvent("focus"));
    await wait(90);
    expect(visibleTooltip()).toBe("Sector A · 12.0% total");
    // The pointer moves over another part of the page: the keyboard tooltip goes away.
    document.body.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, clientX: 5, clientY: 5 }));
    expect(visibleTooltip()).toBeUndefined();
    await wait(90);
    expect(visibleTooltip()).toBeUndefined();
    // Keyboard again, then blur.
    key(canvas, "ArrowRight");
    await wait(90);
    expect(visibleTooltip()).toBe("Sector B · −5.0% total");
    canvas.dispatchEvent(new FocusEvent("blur"));
    expect(visibleTooltip()).toBeUndefined();
    h.dispose();
  });

  it("a pointer hover inside the chart takes over from the keyboard tooltip", async () => {
    const { frame, h } = inFrame(renderer, fixture(), "T", "S");
    const canvas = frame.querySelector("canvas") as HTMLCanvasElement;
    canvas.dispatchEvent(new FocusEvent("focus"));
    await wait(90);
    expect(visibleTooltip()).toBe("Sector A · 12.0% total");
    // Hover the last band (right edge of the plot).
    canvas.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, clientX: 700, clientY: 140 }));
    await wait(90);
    expect(visibleTooltip()).toBe("Sector C · 30.0% total");
    // Hover empty space (outside every band): no tooltip, keyboard one does not come back.
    canvas.dispatchEvent(new MouseEvent("mousemove", { bubbles: true, clientX: 2, clientY: 2 }));
    await wait(90);
    expect(visibleTooltip()).toBeUndefined();
    h.dispose();
  });
});
