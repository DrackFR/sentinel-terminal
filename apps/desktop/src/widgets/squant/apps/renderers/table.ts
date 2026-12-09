// `Table` renderer (SPEC-0016 §4.5) behind the frozen `OutputRenderer` contract. The grid engine is
// isolated in this one file so it can be swapped for the shared SPEC-0020 M2 engine when that lands
// (Tech Lead, 2026-12-09); until then it composes the UI-kit `DataTable` (sample tables are small)
// with the Statement footer "Showing first 1,000 of N rows" above the 1,000-row cap (SPEC-0016 A1-r1).
//
// Options:
//   columns: { <name>: { label?, format?, hidden?, width?,
//              tone?: "signed"                      up/down text by sign (returns, changes)
//              tones?: { "<text>": "up" | "down" | "accent" | "warn" }   tone by cell text
//              bar?: true | { min?, max?, diverging? }   value + kit InlineBar (magnitude) } }
//   heat: { columns, scale: "diverging" | "sequential", range?, mid? }   7-step --heat ramp
//         (diverging around `mid`, default 0; matrices ≤ 50×50)
//   matrix: true    cell click selects "rowKey|colKey"; the selected row/column labels go accent
//   chart: { x, series: [{ column, label, color?, dash? }], format?, yMin?, yMax?, yLabel? }
//         a compact line chart of the rows above the table (e.g. a score history)
//   size: "md" | "xs"
// Row key: the `squant.key` column, else the first column.
import { type Column, DataTable, HeatCell, InlineBar, Statement, type Tone, fmtNumber, heatStep } from "../../../../ui";
import { type Cell, type DecodedColumn, type DecodedTable, decodeArrow } from "../../shared/arrow";
import { Disposer, el } from "../../shared/dom";
import type { OutputRenderer } from "../contracts";
import { rowKeyMeta } from "../../shared/wire";
import { type CanvasChart, mountCanvasChart, obj } from "./canvas";
import { lineDataFrom, lineModel } from "./line";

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
    container.append(root);
    const colOpts = obj(options["columns"]) as Record<string, ColOpt>;
    const heatRaw = obj(options["heat"]);
    const heat: HeatOpt | undefined = Array.isArray(heatRaw["columns"])
      ? {
          columns: heatRaw["columns"] as string[],
          scale: heatRaw["scale"] === "sequential" ? "sequential" : "diverging",
          mid: typeof heatRaw["mid"] === "number" ? heatRaw["mid"] : 0,
          ...(typeof heatRaw["range"] === "number" ? { range: heatRaw["range"] } : {}),
        }
      : undefined;
    const matrix = options["matrix"] === true;
    const chartOpt = obj(options["chart"]);
    let selected = typeof options["selected"] === "string" ? options["selected"] : undefined;
    let table: ReturnType<typeof DataTable<Row>> | undefined;
    let chart: CanvasChart | undefined;
    let chartHost: HTMLElement | undefined;
    // Inline bars hold no listeners; they are released with their rows (tracked for dispose).
    let bars: { destroy(): void }[] = [];

    const paintChart = (t: DecodedTable): void => {
      if (typeof chartOpt["x"] !== "string" || !Array.isArray(chartOpt["series"])) return;
      const data = lineDataFrom(t, { lastTags: true, ...chartOpt }, chartOpt["x"]);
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
        if (heated) {
          col.render = (r) => {
            const v = r.cells[ci];
            const num = typeof v === "number" ? v : Number.NaN;
            const step = heat?.scale === "sequential" ? (Number.isFinite(num) ? Math.max(0, Math.min(3, Math.round((num / scale) * 3))) : 0) : heatStep(num - (heat?.mid ?? 0), scale);
            // HeatCell holds no listeners; its element is released with the row.
            const hc = HeatCell({ value: step, scale: 3, text: formatCell(v ?? null, c, o.format) });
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
            col.render = (r) => {
              const v = r.cells[ci] ?? null;
              const box = el("span", "sq-out-table__bar");
              const num = typeof v === "number" ? v : Number.NaN;
              const ib = InlineBar({ value: Number.isFinite(num) ? Math.max(rg.min, Math.min(rg.max, num)) : 0, min: rg.min, max: rg.max, diverging: rg.diverging, ...(rg.diverging ? {} : { tone: "neutral" as const }) });
              bars.push(ib);
              box.append(ib.el, el("span", "sq-out-table__num", formatCell(v, c, o.format)));
              return box;
            };
          } else if (matrix && ci === keyIdx) {
            col.render = (r) => el("span", keyOf(r) === selRow ? "sq-out-table__key-sel" : "", formatCell(r.cells[ci] ?? null, c, o.format));
          } else col.render = (r) => el("span", "", formatCell(r.cells[ci] ?? null, c, o.format));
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
      foot.hidden = t.rows <= TABLE_ROW_CAP;
      notice.update({ lead: t.rows > TABLE_ROW_CAP ? capText(t.rows) : "" });
      const props = {
        columns,
        rows,
        rowKey: keyOf,
        maxRows: TABLE_ROW_CAP,
        size: options["size"] === "xs" ? ("xs" as const) : ("md" as const),
        ...(selected !== undefined && !matrix ? { selectedKey: selected } : {}),
        ...(onSelect !== undefined && !matrix
          ? {
              onSelect: (key: string) => {
                selected = key;
                onSelect({ key });
              },
            }
          : {}),
      };
      if (table === undefined) {
        table = DataTable<Row>(props);
        root.append(table.el, foot);
      } else table.update(props);
      if (matrix && selCol !== undefined) {
        for (const th of root.querySelectorAll<HTMLElement>(".ui-table__th[data-col]")) th.classList.toggle("sq-out-table__key-sel", th.dataset["col"] === selCol);
      }
      paintChart(t);
    };
    if (matrix && onSelect !== undefined) {
      d.on<MouseEvent>(root, "click", (ev) => {
        const cell = (ev.target as HTMLElement).closest<HTMLElement>("[data-cell]");
        const key = cell?.dataset["cell"];
        if (key === undefined) return;
        selected = key;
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
        root.remove();
      },
    };
  },
};
