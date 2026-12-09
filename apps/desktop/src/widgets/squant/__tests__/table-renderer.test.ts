// @vitest-environment jsdom
// SPEC-0016 §7 M1 (A1-r1): `Table` renders through the kit DataTable; 300 rows → 300 rows; 1,500
// rows → exactly 1,000 rows and the footer "Showing first 1,000 of 1,500 rows"; heat cells; row and
// matrix-cell selection keys; dispose leaves nothing behind.
import { afterEach, describe, expect, it } from "vitest";
import { TABLE_RENDERER } from "../apps/renderers/table";
import { buildArrow, date, f64, utf8 } from "../demo/arrow";

afterEach(() => document.body.replaceChildren());

const rowsArrow = (n: number): ArrayBuffer =>
  buildArrow({ id: utf8(Array.from({ length: n }, (_, i) => `r${i}`)), v: f64(Array.from({ length: n }, (_, i) => i / 10)) }, { asOf: "2026-12-07T21:00:00Z", queryHash: "t", key: "id" });

/** Rendered row count across windowing: DataTable windows above 100 rows, so count via its spacer. */
function renderedRows(box: HTMLElement): number {
  const spacer = box.querySelector<HTMLElement>(".ui-table__spacer");
  const h = Number.parseFloat(spacer?.style.getPropertyValue("height") ?? "0");
  return h > 0 ? Math.round(h / 20) : box.querySelectorAll(".ui-table__row").length;
}

describe("Table renderer (kit DataTable)", () => {
  it("300-row fixture renders 300 rows and no footer", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = TABLE_RENDERER.render(box, rowsArrow(300), {});
    expect(renderedRows(box)).toBe(300);
    expect((box.querySelector(".sq-out-table__notice") as HTMLElement).hidden).toBe(true);
    h.dispose();
    expect(box.childElementCount).toBe(0);
  });

  it("1,500-row fixture renders exactly 1,000 rows and the cap footer", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = TABLE_RENDERER.render(box, rowsArrow(1500), {});
    expect(renderedRows(box)).toBe(1000);
    const foot = box.querySelector(".sq-out-table__notice") as HTMLElement;
    expect(foot.hidden).toBe(false);
    expect(foot.textContent?.trim()).toBe("Showing first 1,000 of 1,500 rows");
    h.dispose();
  });

  it("row selection reports the key column; heat matrix cells report rowKey|colKey", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const keys: string[] = [];
    const h = TABLE_RENDERER.render(box, rowsArrow(5), {}, (s) => keys.push(s.key));
    (box.querySelectorAll<HTMLElement>(".ui-table__row")[2] as HTMLElement).click();
    expect(keys).toEqual(["r2"]);
    h.dispose();
    const m = buildArrow({ bond: utf8(["A", "B"]), A: f64([0, 2.5]), B: f64([-2.5, 0]) }, { asOf: "x", queryHash: "q", key: "bond" });
    const h2 = TABLE_RENDERER.render(box, m, { matrix: true, heat: { columns: ["A", "B"], scale: "diverging" } }, (s) => keys.push(s.key));
    const cells = box.querySelectorAll<HTMLElement>("[data-cell]");
    expect([...cells].map((c) => c.className).some((c) => /ui-heat--p3/.test(c))).toBe(true);
    (box.querySelector('[data-cell="B|A"]') as HTMLElement).click();
    expect(keys.at(-1)).toBe("B|A");
    h2.dispose();
  });
});

describe("Table renderer column treatments (visual pass)", () => {
  const meta = { asOf: "2026-12-07T21:00:00Z", queryHash: "t" };

  it("signed tone, inline bars, text tones and heat around a mid value", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const arrow = buildArrow(
      { id: utf8(["a", "b", "c"]), ret: f64([0.12, -0.3, 0]), score: f64([90, 50, 10]), side: utf8(["Bullish", "Bearish", "—"]) },
      { ...meta, key: "id" },
    );
    const h = TABLE_RENDERER.render(box, arrow, {
      columns: { ret: { format: "spct", tone: "signed", bar: { diverging: true, max: 0.5 } }, side: { tones: { Bullish: "up", Bearish: "down" } } },
      heat: { columns: ["score"], scale: "diverging", mid: 50, range: 40 },
    });
    const col = (id: string): HTMLElement[] => [...box.querySelectorAll<HTMLElement>(".ui-table__row")].map((r) => r.children[["id", "ret", "score", "side"].indexOf(id)] as HTMLElement);
    expect(col("ret").map((c) => c.className.match(/ui-tone--\w+/)?.[0])).toEqual(["ui-tone--up", "ui-tone--down", "ui-tone--neutral"]);
    expect(col("ret").map((c) => c.querySelector(".sq-out-table__num")?.textContent)).toEqual(["+12.00%", "−30.00%", "0.00%"]);
    expect(box.querySelectorAll(".ui-ibar.ui-ibar--div").length).toBe(3);
    expect(col("score").map((c) => c.querySelector(".ui-heat")?.className)).toEqual(["ui-heat ui-heat--p3", "ui-heat ui-heat--0", "ui-heat ui-heat--n3"]);
    expect(col("side").map((c) => c.className.match(/ui-tone--\w+/)?.[0])).toEqual(["ui-tone--up", "ui-tone--down", "ui-tone--neutral"]);
    h.dispose();
    expect(box.childElementCount).toBe(0);
  });

  it("chart option draws a compact line chart above the rows and releases it on dispose", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const months = [Date.UTC(2026, 10, 30), Date.UTC(2026, 9, 31), Date.UTC(2026, 8, 30)];
    const arrow = buildArrow({ month: date(months), final: f64([84, 71, 76]), value: f64([77, 67, 70]) }, { ...meta, key: "month" });
    const h = TABLE_RENDERER.render(box, arrow, { chart: { x: "month", series: [{ column: "final", label: "Final" }, { column: "value", label: "Value", color: "series-3" }], yMin: 0, yMax: 100 } });
    const chart = box.querySelector(".sq-out-table__chart");
    expect(chart?.querySelector("canvas")).not.toBeNull();
    expect([...box.querySelectorAll(".sq-chart__legend-label")].map((n) => n.textContent)).toEqual(["Final", "Value"]);
    // Resting legend values are the latest points (the newest row).
    expect([...box.querySelectorAll(".sq-chart__legend-value")].map((n) => n.textContent)).toEqual(["84.00", "77.00"]);
    expect(box.querySelectorAll(".ui-table__row").length).toBe(3);
    h.setVisible(false);
    expect((box.querySelector(".sq-chart") as HTMLElement).hidden).toBe(true);
    h.dispose();
    expect(box.childElementCount).toBe(0);
  });

  it("matrix: the selected cell's row label and column header are marked", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const m = buildArrow({ bond: utf8(["A", "B"]), A: f64([0, 2.5]), B: f64([-2.5, 0]) }, { asOf: "x", queryHash: "q", key: "bond" });
    const h = TABLE_RENDERER.render(box, m, { matrix: true, selected: "B|A", heat: { columns: ["A", "B"], scale: "diverging" } }, () => undefined);
    expect(box.querySelector('[data-cell="B|A"]')?.classList.contains("is-selected")).toBe(true);
    expect([...box.querySelectorAll(".sq-out-table__key-sel")].map((n) => n.textContent)).toEqual(["A", "B"]);
    h.dispose();
  });
});
