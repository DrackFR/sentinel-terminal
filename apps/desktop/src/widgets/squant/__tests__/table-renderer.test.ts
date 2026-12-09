// @vitest-environment jsdom
// SPEC-0016 §7 M1 (A1-r1): `Table` renders through the kit DataTable; 300 rows → 300 rows; 1,500
// rows → exactly 1,000 rows and the footer "Showing first 1,000 of 1,500 rows"; heat cells; row and
// matrix-cell selection keys; dispose leaves nothing behind.
import { afterEach, describe, expect, it } from "vitest";
import { TABLE_RENDERER } from "../apps/renderers/table";
import { buildArrow, f64, utf8 } from "../demo/arrow";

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
