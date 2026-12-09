// `Table` renderer (SPEC-0016 §4.5) behind the frozen `OutputRenderer` contract. The grid engine is
// isolated in this one file so it can be swapped for the shared SPEC-0020 M2 engine when that lands
// (Tech Lead, 2026-12-09); until then it composes the UI-kit `DataTable` (sample tables are small)
// with the Statement footer "Showing first 1,000 of N rows" above the 1,000-row cap (SPEC-0016 A1-r1).
//
// Options:
//   columns: { <name>: { label?, format?, hidden?, width?,
//              tone?: "signed"                      up/down text by sign (returns, changes)
//              tones?: { "<text>": "up" | "down" | "accent" | "warn" }   tone by cell text
//              bar?: true | { min?, max?, diverging? }   value + kit InlineBar (magnitude; a
//                    diverging bar is neutral unless the column also has tone "signed") } }
//   heat: { columns, scale: "diverging" | "sequential", range?, mid? }   7-step --heat ramp
//         (diverging around `mid`, default 0; matrices ≤ 50×50)
//   matrix: true    cell click selects "rowKey|colKey"; the selected row/column labels go accent
//   chart: { x, series: [{ column, label, color?, dash? }] }   a compact line chart of the rows
//         above the table (e.g. a score history); its value format is the first series' column
//         `format` when that is also a chart format
//   size: "xs"
// Options are read only through `sanitizeOptions("Table", …)` (§4.5 keys and types). Every text cell
// carries its full text as a title (cells may truncate); a date cell's title is the full instant.
// Row key: the `squant.key` column, else the first column.
import { type Column, DataTable, HeatCell, InlineBar, Statement, type Tone, fmtNumber, heatStep } from "../../../../ui";
import { type Cell, type DecodedColumn, type DecodedTable, decodeArrow } from "../../shared/arrow";
import { Disposer, el } from "../../shared/dom";
import { CHART_FORMATS, type OutputRenderer, type TableRenderOptions } from "../contracts";
import { renderMeta, rowKeyMeta } from "../../shared/wire";
import { type CanvasChart, mountCanvasChart } from "./canvas";
import { lineDataFrom, lineModel } from "./line-model";
import { mergedOptions } from "./options";

export const TABLE_ROW_CAP = 1000;

/** Footer shown above the cap, exactly "Showing first 1,000 of N rows". */
export function capText(rows: number): string {
  return `Showing first ${TABLE_ROW_CAP.toLocaleString("en-US")} of ${rows.toLocaleString("en-US")} rows`;
}

type Fmt = "num" | "num0" | "num1" | "num2" | "num3" | "pct" | "pct1" | "spct" | "spct1" | "signed" | "signed1" | "date" | "text";
interface BarOpt {
  readonly min?: number;
  readonly max?: number;
  readonly diverging?: boolean;
}
interface ColOpt {
  readonly label?: string;
  readonly format?: Fmt;
  readonly hidden?: boolean;
  readonly width?: string;
  readonly tone?: "signed";
  readonly tones?: Readonly<Record<string, string>>;
  readonly bar?: boolean | BarOpt;
}
interface HeatOpt {
  readonly columns: readonly string[];
  readonly scale: "diverging" | "sequential";
  readonly range?: number;
  readonly mid: number;
}
type Row = { readonly __i: number; readonly cells: readonly Cell[] };

const TONES: ReadonlySet<string> = new Set(["up", "down", "accent", "warn", "neutral"]);

export function humanize(name: string): string {
  return name.replace(/_/g, " ");
}

function isInt(c: DecodedColumn): boolean {
  return c.values.every((v) => v === null || (typeof v === "number" && Number.isInteger(v)));
}

const sign = (v: number, text: string): string => (v > 0 && !text.startsWith("0.0") ? `+${text}` : text);

export function formatCell(v: Cell, c: DecodedColumn, fmt?: Fmt): string {
  if (v === null) return "—";
  if (c.temporal && typeof v === "number") return new Date(v).toISOString().slice(0, 10);
  if (typeof v !== "number") return String(v);
  switch (fmt) {
    case "num0":
      return fmtNumber(v, { dp: 0 });
    case "num1":
      return fmtNumber(v, { dp: 1 });
    case "num3":
      return fmtNumber(v, { dp: 3 });
    case "pct":
      return `${fmtNumber(v * 100, { dp: 2 })}%`;
    case "pct1":
      return `${fmtNumber(v * 100, { dp: 1 })}%`;
    case "spct":
      return `${sign(v, fmtNumber(v * 100, { dp: 2 }))}%`;
    case "spct1":
      return `${sign(v, fmtNumber(v * 100, { dp: 1 }))}%`;
    case "signed":
      return `${v > 0 ? "+" : v < 0 ? "−" : ""}${fmtNumber(Math.abs(v), { dp: 2 })}`;
    case "signed1":
      return `${v > 0 ? "+" : v < 0 ? "−" : ""}${fmtNumber(Math.abs(v), { dp: 1 })}`;
    case "num2":
    case "num":
      return fmtNumber(v, { dp: 2 });
    default:
      return isInt(c) ? fmtNumber(v, { dp: 0 }) : fmtNumber(v, { dp: 2 });
  }
}

function heatScale(t: DecodedTable, heat: HeatOpt): number {
  if (heat.range !== undefined && heat.range > 0) return heat.range;
  let m = 0;
  for (const c of t.columns) {
    if (!heat.columns.includes(c.name)) continue;
    for (const v of c.values) if (typeof v === "number") m = Math.max(m, heat.scale === "diverging" ? Math.abs(v - heat.mid) : v);
  }
  return m > 0 ? m : 1;
}

function barRange(c: DecodedColumn, o: BarOpt): { min: number; max: number; diverging: boolean } {
  let lo = 0;
  let hi = 0;
  for (const v of c.values)
    if (typeof v === "number") {
      lo = Math.min(lo, v);
      hi = Math.max(hi, v);
    }
  const diverging = o.diverging ?? lo < 0;
  if (diverging) {
    const m = o.max ?? Math.max(Math.abs(lo), Math.abs(hi));
    return { min: -(m || 1), max: m || 1, diverging };
  }
  return { min: o.min ?? 0, max: o.max ?? (hi || 1), diverging };
}

/** Full UTC instant of a date cell (its title), e.g. "2026-11-17T00:00:00Z". */
function instantText(v: Cell): string {
  return typeof v === "number" && Number.isFinite(v) ? new Date(v).toISOString().replace(".000Z", "Z") : "";
}

/** A text cell that may truncate: its full text (or the full instant of a date) is its title. */
function textCell(className: string, text: string, title: string = text): HTMLElement {
  const span = el("span", className, text);
  if (title !== "") span.title = title;
  return span;
}

interface Parsed {
  readonly colOpts: Readonly<Record<string, ColOpt>>;
  readonly heat: HeatOpt | undefined;
  readonly matrix: boolean;
  readonly chart: TableRenderOptions["chart"];
  readonly size: "xs" | "md";
  readonly selected: string | undefined;
}

function parseOptions(base: Readonly<Record<string, unknown>>, t: DecodedTable): Parsed {
  const o = mergedOptions("Table", base, renderMeta(t.metadata));
  const h = o.heat;
  return {
    colOpts: (o.columns ?? {}) as Readonly<Record<string, ColOpt>>,
    heat: h !== undefined ? { columns: h.columns, scale: h.scale === "sequential" ? "sequential" : "diverging", mid: h.mid ?? 0, ...(h.range !== undefined ? { range: h.range } : {}) } : undefined,
    matrix: o.matrix === true,
    chart: o.chart,
    size: o.size === "xs" ? "xs" : "md",
    selected: o.selected,
  };
}

export const TABLE_RENDERER: OutputRenderer = {
  kind: "Table",
  render(container, arrow, options, onSelect) {
    const d = new Disposer();
    const root = el("div", "sq-out-table");
    // Statement re-renders its own class list, so the footer box carries the pack class.
    const notice = Statement({ lead: "", size: "sm" });
    const foot = el("div", "sq-out-table__notice");
    foot.hidden = true;
    foot.append(notice.el);
    const empty = Statement({ lead: "No rows.", rest: "This output is empty for this run.", size: "sm" });
    empty.el.classList.add("sq-out-table__empty");
    empty.el.hidden = true;
    root.append(empty.el);
    container.append(root);
    let matrix = false;
    let selected: string | undefined;
    let pickedByUser = false;
    let table: ReturnType<typeof DataTable<Row>> | undefined;
    let chart: CanvasChart | undefined;
    let chartHost: HTMLElement | undefined;
    // Inline bars hold no listeners; they are released with their rows (tracked for dispose).
    let bars: { destroy(): void }[] = [];

    const paintChart = (t: DecodedTable, p: Parsed): void => {
      const spec = p.chart;
      if (spec === undefined) return;
      // The chart's value format folds into the first series' column format (no separate key).
      const colFmt = p.colOpts[spec.series[0]?.column ?? ""]?.format;
      const format = colFmt !== undefined && (CHART_FORMATS as readonly string[]).includes(colFmt) ? colFmt : undefined;
      const data = lineDataFrom(t, { lastTags: true, series: spec.series, ...(format !== undefined ? { format } : {}) }, spec.x);
      // Rows usually come newest first; the chart reads left to right in time.
      const asc = data.x.length > 1 && (data.x[0] ?? 0) > (data.x[data.x.length - 1] ?? 0);
      const shown = asc ? { ...data, x: [...data.x].reverse(), series: data.series.map((s) => ({ ...s, values: [...s.values].reverse() })) } : data;
      const m = lineModel(shown, { compact: true });
      if (chart === undefined) {
        chartHost = el("div", "sq-out-table__chart");
        root.prepend(chartHost);
        root.classList.add("sq-out-table--charted");
        chart = mountCanvasChart(chartHost, { kind: "line", label: "Line chart" }, m.model, m.legend);
      } else chart.setModel(m.model, m.legend);
    };

    const build = (buf: ArrayBuffer): void => {
      const t = decodeArrow(buf);
      const p = parseOptions(options, t);
      const { colOpts, heat } = p;
      matrix = p.matrix;
      if (!pickedByUser) selected = p.selected;
      const keyName = rowKeyMeta(t.metadata) ?? t.columns[0]?.name ?? "";
      const keyIdx = Math.max(0, t.columns.findIndex((c) => c.name === keyName));
      const rows: Row[] = Array.from({ length: t.rows }, (_, i) => ({ __i: i, cells: t.columns.map((c) => c.values[i] ?? null) }));
      const scale = heat !== undefined ? heatScale(t, heat) : 1;
      const keyOf = (r: Row): string => String(r.cells[keyIdx] ?? r.__i);
      const [selRow, selCol] = matrix && selected !== undefined ? selected.split("|") : [undefined, undefined];
      for (const b of bars) b.destroy();
      bars = [];
      const columns: Column<Row>[] = [];
      t.columns.forEach((c, ci) => {
        const o = colOpts[c.name] ?? {};
        if (o.hidden === true) return;
        const right = c.numeric || c.temporal;
        const heated = heat?.columns.includes(c.name) === true;
        const col: Column<Row> = {
          id: c.name,
          header: o.label ?? humanize(c.name),
          align: heated ? "center" : right ? "right" : "left",
          value: (r) => {
            const v = r.cells[ci] ?? null;
            return typeof v === "boolean" ? String(v) : v;
          },
          ...(o.width !== undefined ? { width: o.width } : {}),
        };
        const titleOf = (v: Cell, text: string): string => (c.temporal ? instantText(v) : text);
        if (heated) {
          col.render = (r) => {
            const v = r.cells[ci];
            const num = typeof v === "number" ? v : Number.NaN;
            const step = heat?.scale === "sequential" ? (Number.isFinite(num) ? Math.max(0, Math.min(3, Math.round((num / scale) * 3))) : 0) : heatStep(num - (heat?.mid ?? 0), scale);
            // HeatCell holds no listeners; its element is released with the row.
            const text = formatCell(v ?? null, c, o.format);
            const hc = HeatCell({ value: step, scale: 3, text });
            hc.el.title = text;
            if (matrix) {
              hc.el.dataset["cell"] = `${keyOf(r)}|${c.name}`;
              hc.el.classList.add("sq-out-table__cell");
              hc.el.setAttribute("role", "button");
              const k = `${keyOf(r)}|${c.name}`;
              if (k === selected) hc.el.classList.add("is-selected");
            }
            return hc.el;
          };
        } else {
          col.value = (r) => {
            const v = r.cells[ci] ?? null;
            return typeof v === "number" && !c.temporal ? v : v === null ? null : formatCell(v, c, o.format);
          };
          const bar = o.bar === true ? {} : typeof o.bar === "object" && o.bar !== null ? o.bar : undefined;
          if (bar !== undefined && c.numeric) {
            const rg = barRange(c, bar);
            // A diverging bar shows sign with up/down fills only when the column is "signed";
            // otherwise it is a neutral (accent) magnitude around zero.
            const signedBar = rg.diverging && o.tone === "signed";
            col.render = (r) => {
              const v = r.cells[ci] ?? null;
              const box = el("span", "sq-out-table__bar");
              const num = typeof v === "number" ? v : Number.NaN;
              const ib = InlineBar({ value: Number.isFinite(num) ? Math.max(rg.min, Math.min(rg.max, num)) : 0, min: rg.min, max: rg.max, diverging: rg.diverging, ...(signedBar ? {} : { tone: "neutral" as const }) });
              bars.push(ib);
              box.append(ib.el, textCell("sq-out-table__num", formatCell(v, c, o.format)));
              return box;
            };
          } else if (matrix && ci === keyIdx) {
            col.render = (r) => {
              const text = formatCell(r.cells[ci] ?? null, c, o.format);
              return textCell(keyOf(r) === selRow ? "sq-out-table__key-sel" : "", text);
            };
          } else
            col.render = (r) => {
              const v = r.cells[ci] ?? null;
              const text = formatCell(v, c, o.format);
              return textCell("", text, titleOf(v, text));
            };
          if (o.tone === "signed" && c.numeric) {
            col.tone = (r): Tone => {
              const v = r.cells[ci];
              return typeof v === "number" && Math.abs(v) > 1e-12 ? (v > 0 ? "up" : "down") : "neutral";
            };
          } else if (o.tones !== undefined) {
            const map = o.tones;
            col.tone = (r): Tone => {
              const tone = map[String(r.cells[ci] ?? "")];
              return tone !== undefined && TONES.has(tone) ? (tone as Tone) : "neutral";
            };
          }
        }
        columns.push(col);
      });
      // An empty output says so (no header-only grid).
      empty.el.hidden = t.rows > 0;
      foot.hidden = t.rows <= TABLE_ROW_CAP;
      notice.update({ lead: t.rows > TABLE_ROW_CAP ? capText(t.rows) : "" });
      const props = {
        columns,
        rows,
        rowKey: keyOf,
        maxRows: TABLE_ROW_CAP,
        size: p.size,
        ...(selected !== undefined && !matrix ? { selectedKey: selected } : {}),
        ...(onSelect !== undefined && !matrix
          ? {
              onSelect: (key: string) => {
                selected = key;
                pickedByUser = true;
                onSelect({ key });
              },
            }
          : {}),
      };
      if (table === undefined) {
        table = DataTable<Row>(props);
        root.append(table.el, foot);
      } else table.update(props);
      table.el.hidden = t.rows === 0;
      if (matrix && selCol !== undefined) {
        for (const th of root.querySelectorAll<HTMLElement>(".ui-table__th[data-col]")) th.classList.toggle("sq-out-table__key-sel", th.dataset["col"] === selCol);
      }
      paintChart(t, p);
    };
    if (onSelect !== undefined) {
      d.on<MouseEvent>(root, "click", (ev) => {
        if (!matrix) return;
        const cell = (ev.target as HTMLElement).closest<HTMLElement>("[data-cell]");
        const key = cell?.dataset["cell"];
        if (key === undefined) return;
        selected = key;
        pickedByUser = true;
        root.querySelectorAll(".sq-out-table__cell.is-selected").forEach((n) => n.classList.remove("is-selected"));
        cell?.classList.add("is-selected");
        onSelect({ key });
      });
    }
    build(arrow);
    return {
      update: build,
      setVisible(visible) {
        root.hidden = !visible;
        chart?.setVisible(visible);
      },
      dispose() {
        d.dispose();
        chart?.dispose();
        chart = undefined;
        chartHost?.remove();
        for (const b of bars) b.destroy();
        bars = [];
        table?.destroy();
        table = undefined;
        notice.destroy();
        empty.destroy();
        root.remove();
      },
    };
  },
};
