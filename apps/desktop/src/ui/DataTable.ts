// DataTable (SPEC-0020 §4.12): div grid with ARIA table roles, sticky header, 20px rows (18px for the
// compact size "xs"), collapsible groups, windowed above 100 rows, hard cap of 1,000 rows (S3). Static
// or reference data only.
import { getLogger } from "../telemetry/logger";
import { icon } from "./icons";
import { Listeners, type Tone, type UiComponent, h } from "./types";

const log = getLogger("ui");

export const TABLE_ROW_CAP = 1000;
export const TABLE_WINDOW_THRESHOLD = 100;
export const TABLE_ROW_PX = 20;
/** Row height of the compact `size: "xs"` variant (base.css `.tbl.xs`). */
export const TABLE_ROW_PX_XS = 18;
const OVERSCAN = 10;

export interface Column<R> {
  id: string;
  header: string;
  align?: "left" | "right" | "center";
  width?: string;
  value: (r: R) => string | number | null;
  render?: (r: R) => HTMLElement;
  tone?: (r: R) => Tone;
  /** Extra class name on every cell of the column (e.g. `ui-table__td--prose` for reading text). */
  className?: string;
}

/** A table's full content as text (every row, not only the windowed ones): SNAP and XL (batch I). */
export interface TableText {
  readonly columns: readonly string[];
  readonly rows: readonly (readonly (string | null)[])[];
}

const tableText = new WeakMap<HTMLElement, () => TableText>();

/** The content of a mounted DataTable element (`.ui-table`), or undefined for any other element. */
export function readTableText(el: HTMLElement): TableText | undefined {
  return tableText.get(el)?.();
}

export interface DataTableProps<R> {
  columns: Column<R>[];
  rows: readonly R[];
  rowKey: (r: R) => string;
  groupBy?: (r: R) => string;
  collapsedGroups?: string[];
  sort?: { columnId: string; dir: "asc" | "desc" };
  selectedKey?: string;
  onSort?: (sort: { columnId: string; dir: "asc" | "desc" }) => void;
  onSelect?: (key: string) => void;
  onActivate?: (key: string) => void;
  maxRows?: number;
  /** Density: `md` (default, 20px rows, 12px) or the compact `xs` (18px rows, 11px). */
  size?: "md" | "xs";
  /** Extra class names for a row (e.g. a highlighted story); tokens styling only. */
  rowClass?: (r: R) => string | undefined;
}

type Line<R> = { kind: "group"; name: string; count: number } | { kind: "row"; row: R };

function compare(a: string | number | null, b: string | number | null): number {
  if (a === null && b === null) return 0;
  if (a === null) return 1;
  if (b === null) return -1;
  if (typeof a === "number" && typeof b === "number") return a - b;
  return String(a).localeCompare(String(b));
}

export function DataTable<R>(props: DataTableProps<R>): UiComponent<DataTableProps<R>> {
  let p = { ...props };
  let collapsed = new Set(p.collapsedGroups ?? []);
  const el = h("div", "ui-table");
  el.setAttribute("role", "table");
  el.tabIndex = 0;
  const head = h("div", "ui-table__head");
  head.setAttribute("role", "row");
  const body = h("div", "ui-table__body");
  body.setAttribute("role", "rowgroup");
  const spacer = h("div", "ui-table__spacer");
  const rowsHost = h("div", "ui-table__rows");
  body.append(spacer, rowsHost);
  const foot = h("div", "ui-table__foot");
  el.append(head, body, foot);
  const ls = new Listeners();
  let lines: Line<R>[] = [];
  let lastCapped = -1;

  const template = (): string => p.columns.map((c) => c.width ?? "minmax(0, 1fr)").join(" ");
  const buildLines = (): void => {
    const cap = Math.min(p.maxRows ?? TABLE_ROW_CAP, TABLE_ROW_CAP);
    let rows = [...p.rows];
    if (p.sort !== undefined) {
      const col = p.columns.find((c) => c.id === p.sort?.columnId);
      if (col !== undefined) {
        const dir = p.sort.dir === "asc" ? 1 : -1;
        rows.sort((a, b) => dir * compare(col.value(a), col.value(b)));
      }
    }
    const total = rows.length;
    rows = rows.slice(0, cap);
    foot.hidden = total <= cap;
    foot.textContent = total > cap ? `Showing the first ${cap.toLocaleString("en-US")} of ${total.toLocaleString("en-US")} rows` : "";
    if (total > cap && lastCapped !== total) {
      lastCapped = total;
      log.warn("table row cap", { rows: total, cap });
    }
    lines = [];
    if (p.groupBy === undefined) {
      lines = rows.map((row) => ({ kind: "row", row }));
      return;
    }
    const groups = new Map<string, R[]>();
    for (const r of rows) {
      const g = p.groupBy(r);
      const list = groups.get(g);
      if (list === undefined) groups.set(g, [r]);
      else list.push(r);
    }
    for (const [name, list] of groups) {
      lines.push({ kind: "group", name, count: list.length });
      if (!collapsed.has(name)) for (const row of list) lines.push({ kind: "row", row });
    }
  };

  const renderHead = (): void => {
    head.style.setProperty("grid-template-columns", template());
    head.replaceChildren(
      ...p.columns.map((c) => {
        const th = h("div", `ui-table__th ui-align--${c.align ?? "left"}`);
        th.setAttribute("role", "columnheader");
        th.dataset["col"] = c.id;
        th.append(h("span", "", c.header));
        const sorted = p.sort?.columnId === c.id;
        th.setAttribute("aria-sort", sorted ? (p.sort?.dir === "asc" ? "ascending" : "descending") : "none");
        if (sorted) {
          th.classList.add("is-sorted");
          th.append(icon(p.sort?.dir === "asc" ? "sort-asc" : "sort-desc", 10));
        }
        return th;
      }),
    );
  };

  const lineEl = (line: Line<R>): HTMLElement => {
    if (line.kind === "group") {
      const g = h("div", "ui-table__group");
      g.setAttribute("role", "row");
      g.dataset["group"] = line.name;
      g.setAttribute("aria-expanded", String(!collapsed.has(line.name)));
      g.append(icon(collapsed.has(line.name) ? "chevron-right" : "chevron-down", 10), h("span", "", line.name), h("span", "ui-table__group-n", String(line.count)));
      return g;
    }
    const key = p.rowKey(line.row);
    const extra = p.rowClass?.(line.row);
    const r = h("div", `ui-table__row${key === p.selectedKey ? " is-selected" : ""}${extra !== undefined && extra !== "" ? ` ${extra}` : ""}`);
    r.setAttribute("role", "row");
    r.dataset["key"] = key;
    r.style.setProperty("grid-template-columns", template());
    r.setAttribute("aria-selected", String(key === p.selectedKey));
    for (const c of p.columns) {
      const td = h("div", `ui-table__td ui-align--${c.align ?? "left"} ui-tone--${c.tone?.(line.row) ?? "neutral"}${c.className !== undefined ? ` ${c.className}` : ""}`);
      td.setAttribute("role", "cell");
      if (c.render !== undefined) td.append(c.render(line.row));
      else {
        const v = c.value(line.row);
        td.textContent = v === null ? "\u2014" : String(v);
      }
      r.append(td);
    }
    return r;
  };

  const renderRows = (): void => {
    const windowed = lines.length > TABLE_WINDOW_THRESHOLD;
    el.classList.toggle("is-windowed", windowed);
    const rowPx = p.size === "xs" ? TABLE_ROW_PX_XS : TABLE_ROW_PX;
    if (!windowed) {
      spacer.style.setProperty("height", "0px");
      rowsHost.style.setProperty("transform", "none");
      rowsHost.replaceChildren(...lines.map(lineEl));
      return;
    }
    const visible = Math.max(30, Math.ceil(body.clientHeight / rowPx));
    const start = Math.max(0, Math.floor(body.scrollTop / rowPx) - OVERSCAN);
    const end = Math.min(lines.length, start + visible + 2 * OVERSCAN);
    spacer.style.setProperty("height", `${lines.length * rowPx}px`);
    rowsHost.style.setProperty("transform", `translateY(${start * rowPx}px)`);
    rowsHost.replaceChildren(...lines.slice(start, end).map(lineEl));
  };

  const render = (): void => {
    el.classList.toggle("ui-table--xs", p.size === "xs");
    buildLines();
    renderHead();
    renderRows();
  };

  ls.on<MouseEvent>(head, "click", (ev) => {
    const th = (ev.target as HTMLElement).closest<HTMLElement>("[data-col]");
    const id = th?.dataset["col"];
    if (id === undefined) return;
    const dir: "asc" | "desc" = p.sort?.columnId === id && p.sort.dir === "asc" ? "desc" : "asc";
    p.sort = { columnId: id, dir };
    render();
    p.onSort?.(p.sort);
  });
  ls.on<MouseEvent>(rowsHost, "click", (ev) => {
    const t = ev.target as HTMLElement;
    const g = t.closest<HTMLElement>("[data-group]");
    if (g !== null) {
      const name = g.dataset["group"] as string;
      if (collapsed.has(name)) collapsed.delete(name);
      else collapsed.add(name);
      render();
      return;
    }
    const key = t.closest<HTMLElement>("[data-key]")?.dataset["key"];
    if (key !== undefined) {
      p.selectedKey = key;
      renderRows();
      p.onSelect?.(key);
    }
  });
  ls.on<MouseEvent>(rowsHost, "dblclick", (ev) => {
    const key = (ev.target as HTMLElement).closest<HTMLElement>("[data-key]")?.dataset["key"];
    if (key !== undefined) p.onActivate?.(key);
  });
  ls.on<KeyboardEvent>(el, "keydown", (ev) => {
    const keys = lines.filter((l): l is { kind: "row"; row: R } => l.kind === "row").map((l) => p.rowKey(l.row));
    if (keys.length === 0) return;
    const idx = p.selectedKey === undefined ? -1 : keys.indexOf(p.selectedKey);
    if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
      ev.preventDefault();
      const next = keys[Math.min(keys.length - 1, Math.max(0, idx + (ev.key === "ArrowDown" ? 1 : -1)))] as string;
      p.selectedKey = next;
      renderRows();
      p.onSelect?.(next);
    } else if (ev.key === "Enter" && p.selectedKey !== undefined) {
      ev.preventDefault();
      p.onActivate?.(p.selectedKey);
    }
  });
  ls.on(body, "scroll", () => {
    if (lines.length > TABLE_WINDOW_THRESHOLD) renderRows();
  });

  render();
  tableText.set(el, () => {
    const cols = p.columns;
    const rows = p.rows.slice(0, TABLE_ROW_CAP).map((r) =>
      cols.map((c) => {
        const v = c.value(r);
        return v === null ? null : String(v);
      }),
    );
    return { columns: cols.map((c) => c.header), rows };
  });
  return {
    el,
    update(next) {
      p = { ...p, ...next };
      if (next.collapsedGroups !== undefined) collapsed = new Set(next.collapsedGroups);
      render();
    },
    destroy() {
      ls.clear();
      el.remove();
    },
  };
}
