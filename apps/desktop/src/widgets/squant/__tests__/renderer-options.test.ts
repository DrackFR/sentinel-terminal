// @vitest-environment jsdom
// SPEC-0016 §4.5 (A1.1, P-1) render options: every renderer reads its options only through
// `sanitizeOptions(kind, raw)`, whose key set per kind is exactly the frozen §4.5 table
// (`RENDER_OPTION_KEYS`); unknown keys, wrong types and colours/tones that are not token names of
// the closed lists are dropped. The Table renderer no longer reads keys outside the table.
import { afterEach, describe, expect, it } from "vitest";
import { COLOR_TOKENS, RENDER_OPTION_KEYS, type RenderOptionsByKind, TONE_TOKENS } from "../apps/contracts";
import { OPTION_SCHEMAS, mergedOptions, sanitizeOptions } from "../apps/renderers/options";
import { TABLE_RENDERER } from "../apps/renderers/table";
import { buildArrow, f64, utf8 } from "../demo/arrow";

afterEach(() => document.body.replaceChildren());

const KINDS = Object.keys(RENDER_OPTION_KEYS) as (keyof RenderOptionsByKind)[];

describe("render option sanitizer (§4.5 key table)", () => {
  it("checks exactly the §4.5 keys of every kind", () => {
    expect(KINDS.sort()).toEqual(["Bar", "Choropleth", "Kpi", "Line", "Radar", "Table", "Text", "TimeSeries"]);
    for (const kind of KINDS) expect(Object.keys(OPTION_SCHEMAS[kind]).sort(), kind).toEqual([...(RENDER_OPTION_KEYS[kind] as readonly string[])].sort());
  });

  it("drops unknown keys and values of the wrong type, keeps valid ones", () => {
    const o = sanitizeOptions("Bar", { bogus: 1, horizontal: "yes", format: "pct", yLabel: 42, mode: "grouped", labels: true, range: [5, 1], highlight: "Sector A" });
    expect(o).toEqual({ format: "pct", labels: true, highlight: "Sector A" });
    expect(sanitizeOptions("Line", { xRange: [0, 1], edges: { right: "3 above", left: 7, extra: "x" }, yMin: "0" })).toEqual({ xRange: [0, 1], edges: { right: "3 above" } });
    expect(sanitizeOptions("Kpi", { size: "h2", tiles: false })).toEqual({ tiles: false });
    expect(sanitizeOptions("Text", { anything: true })).toEqual({});
    for (const bad of [null, 1, "x", [1, 2], undefined]) expect(sanitizeOptions("Table", bad)).toEqual({});
  });

  it("accepts colours and tones only as token names of the closed lists", () => {
    const series = sanitizeOptions("TimeSeries", {
      series: [
        { column: "a", color: "series-2" },
        { column: "b", color: "#ff0000" },
        { column: "c", color: ["rgba", "(1, 2, 3, 1)"].join("") },
        { column: "d", color: "red" },
        { column: "e", color: "var(--up)" },
        { label: "no column" },
      ],
      guides: [{ value: 1, tone: "accent" }, { value: 2, tone: "crimson" }, { tone: "up" }],
    });
    expect(series.series).toEqual([{ column: "a", color: "series-2" }, { column: "b" }, { column: "c" }, { column: "d" }, { column: "e" }]);
    expect(series.guides).toEqual([{ value: 1, tone: "accent" }, { value: 2 }]);
    for (const c of COLOR_TOKENS) expect(sanitizeOptions("Radar", { series: [{ column: "x", color: c }] }).series).toEqual([{ column: "x", color: c }]);
    for (const t of TONE_TOKENS) expect(sanitizeOptions("Table", { columns: { s: { tones: { A: t } } } }).columns).toEqual({ s: { tones: { A: t } } });
    expect(sanitizeOptions("Table", { columns: { s: { tones: { A: "#0f0", B: "down" } } } }).columns).toEqual({ s: { tones: { B: "down" } } });
  });

  it("Table: column widths are grid tracks only, nested keys are checked, chart is { x, series }", () => {
    const o = sanitizeOptions("Table", {
      columns: {
        a: { width: "88px", label: "A", format: "pct", hidden: false, tone: "signed", bar: { diverging: true, max: 1, colour: "red" } },
        b: { width: "1px; background: url(x)", format: "percent", tone: "up" },
        c: { width: "minmax(0, 1.3fr)", bar: "yes" },
      },
      heat: { columns: ["a"], scale: "rainbow", range: 2 },
      chart: { x: "month", series: [{ column: "final" }], format: "num0", yMin: 0, yMax: 100, yLabel: "Score" },
      size: "md",
    });
    expect(o).toEqual({
      columns: { a: { width: "88px", label: "A", format: "pct", hidden: false, tone: "signed", bar: { diverging: true, max: 1 } }, b: {}, c: { width: "minmax(0, 1.3fr)" } },
      heat: { columns: ["a"], range: 2 },
      chart: { x: "month", series: [{ column: "final" }] },
    });
  });

  it("the host's selected wins over the output's own; metadata options merge over the spec options", () => {
    expect(mergedOptions("Choropleth", { selected: "BRA", unit: "%" }, { selected: "USA", unit: "pp", legendTitle: "CPI" })).toEqual({ selected: "BRA", unit: "pp", legendTitle: "CPI" });
  });

  it("the Table renderer ignores unknown keys and wrong types (header and format from the valid part only)", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const arrow = buildArrow({ id: utf8(["a", "b"]), v: f64([0.12, -0.3]) }, { asOf: "2026-12-07T21:00:00Z", queryHash: "q", key: "id" });
    const h = TABLE_RENDERER.render(box, arrow, { columns: { v: { label: 7, format: "pct" } }, bogus: true, size: 3 });
    expect([...box.querySelectorAll(".ui-table__th")].map((n) => n.textContent)).toEqual(["id", "v"]);
    expect([...box.querySelectorAll(".ui-table__row")].map((r) => r.children[1]?.textContent)).toEqual(["12.00%", "−30.00%"]);
    h.dispose();
  });
});
