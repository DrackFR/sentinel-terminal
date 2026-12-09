// `Table` renderer (SPEC-0016 §4.5) behind the frozen `OutputRenderer` contract. The grid engine is
// isolated in this one file so it can be swapped for the shared SPEC-0020 M2 engine when that lands
// (Tech Lead, 2026-12-09); until then it composes the UI-kit `DataTable` (sample tables are small)
// with the Statement footer "Showing first 1,000 of N rows" above the 1,000-row cap (SPEC-0016 A1-r1).
//
// Options: `columns: { <name>: { label?, format?, hidden?, width? } }`, `heat: { columns, scale,
// range? }` (7-step --heat ramp, matrices ≤ 50×50), `matrix: true` (cell click selects
// "rowKey|colKey"), `size: "md" | "xs"`. Row key: the `squant.key` column, else the first column.
import { type Column, DataTable, HeatCell, Statement, fmtNumber, heatStep } from "../../../../ui";
import { type Cell, type DecodedColumn, type DecodedTable, decodeArrow } from "../../shared/arrow";
import { Disposer, el } from "../../shared/dom";
import { META, type OutputRenderer } from "../contracts";

export const TABLE_ROW_CAP = 1000;

/** Footer shown above the cap, exactly "Showing first 1,000 of N rows". */
export function capText(rows: number): string {
  return `Showing first ${TABLE_ROW_CAP.toLocaleString("en-US")} of ${rows.toLocaleString("en-US")} rows`;
}

type Fmt = "num" | "num0" | "num1" | "num2" | "num3" | "pct" | "pct1" | "signed" | "date" | "text";
interface ColOpt {
  readonly label?: string;
  readonly format?: Fmt;
  readonly hidden?: boolean;
  readonly width?: string;
}
interface HeatOpt {
  readonly columns: readonly string[];
  readonly scale: "diverging" | "sequential";
  readonly range?: number;
}
type Row = { readonly __i: number; readonly cells: readonly Cell[] };

export function humanize(name: string): string {
  return name.replace(/_/g, " ");
}

function isInt(c: DecodedColumn): boolean {
  return c.values.every((v) => v === null || (typeof v === "number" && Number.isInteger(v)));
}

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
    case "signed":
      return `${v > 0 ? "+" : v < 0 ? "−" : ""}${fmtNumber(Math.abs(v), { dp: 2 })}`;
    case "num2":
    case "num":
      return fmtNumber(v, { dp: 2 });
    default:
      return isInt(c) ? fmtNumber(v, { dp: 0 }) : fmtNumber(v, { dp: 2 });
  }
}

function obj(v: unknown): Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v) ? (v as Record<string, unknown>) : {};
}

function heatScale(t: DecodedTable, heat: HeatOpt): number {
  if (heat.range !== undefined && heat.range > 0) return heat.range;
  let m = 0;
  for (const c of t.columns) {
    if (!heat.columns.includes(c.name)) continue;
    for (const v of c.values) if (typeof v === "number") m = Math.max(m, heat.scale === "diverging" ? Math.abs(v) : v);
  }
  return m > 0 ? m : 1;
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
      ? { columns: heatRaw["columns"] as string[], scale: heatRaw["scale"] === "sequential" ? "sequential" : "diverging", ...(typeof heatRaw["range"] === "number" ? { range: heatRaw["range"] } : {}) }
      : undefined;
    const matrix = options["matrix"] === true;
    let selected = typeof options["selected"] === "string" ? options["selected"] : undefined;
    let table: ReturnType<typeof DataTable<Row>> | undefined;

    const build = (buf: ArrayBuffer): void => {
      const t = decodeArrow(buf);
      const keyName = t.metadata.get(META.key) ?? t.columns[0]?.name ?? "";
      const keyIdx = Math.max(0, t.columns.findIndex((c) => c.name === keyName));
      const rows: Row[] = Array.from({ length: t.rows }, (_, i) => ({ __i: i, cells: t.columns.map((c) => c.values[i] ?? null) }));
      const scale = heat !== undefined ? heatScale(t, heat) : 1;
      const keyOf = (r: Row): string => String(r.cells[keyIdx] ?? r.__i);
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
            const step = heat?.scale === "sequential" ? (Number.isFinite(num) ? Math.max(0, Math.min(3, Math.round((num / scale) * 3))) : 0) : heatStep(num, scale);
            // HeatCell holds no listeners; its element is released with the row.
            const hc = HeatCell({ value: heat?.scale === "sequential" ? step : num, scale: heat?.scale === "sequential" ? 3 : scale, text: formatCell(v ?? null, c, o.format) });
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
          col.render = (r) => el("span", "", formatCell(r.cells[ci] ?? null, c, o.format));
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
      },
      dispose() {
        d.dispose();
        table?.destroy();
        table = undefined;
        notice.destroy();
        root.remove();
      },
    };
  },
};
