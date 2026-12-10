// Table capture for SNAP and XL (batch I): the open panels of the workspace and the table each one
// shows. In order: the panel's own CSV exporter (Options › Export as CSV), the full content of a
// DataTable it mounted, a native <table>, or an ARIA grid. Text only; the host hashes and writes.
import { readTableText } from "../../ui/DataTable";
import { getPanelCsvExporter } from "../../ui/panel-host";
import type { TableData } from "./api";

export interface OpenPanel {
  readonly id: string;
  /** Header chip + title, e.g. "QM · Quote monitor". */
  readonly label: string;
  readonly element: HTMLElement;
}

/** The open panels of the document (the shell's `section.panel[data-panel-id]`), minus `exclude`. */
export function openPanels(exclude?: string, root: ParentNode = document): OpenPanel[] {
  const out: OpenPanel[] = [];
  for (const el of Array.from(root.querySelectorAll<HTMLElement>("section.panel[data-panel-id]"))) {
    const id = el.dataset["panelId"] ?? "";
    if (id === "" || id === exclude) continue;
    const chip = el.querySelector(".panel__chip")?.textContent?.trim() ?? "";
    const title = el.querySelector(".panel__title-text")?.textContent?.trim() ?? "";
    out.push({ id, label: [chip, title].filter((x) => x !== "").join(" · ") || id, element: el });
  }
  return out;
}

/** RFC 4180 CSV to rows (quotes, doubled quotes, CRLF or LF; a leading BOM is dropped). */
export function parseCsv(text: string): string[][] {
  const src = text.startsWith("﻿") ? text.slice(1) : text;
  const rows: string[][] = [];
  let row: string[] = [];
  let cell = "";
  let quoted = false;
  for (let i = 0; i < src.length; i++) {
    const c = src[i];
    if (quoted) {
      if (c === '"') {
        if (src[i + 1] === '"') {
          cell += '"';
          i++;
        } else quoted = false;
      } else cell += c;
    } else if (c === '"') quoted = true;
    else if (c === ",") {
      row.push(cell);
      cell = "";
    } else if (c === "\n" || c === "\r") {
      if (c === "\r" && src[i + 1] === "\n") i++;
      row.push(cell);
      rows.push(row);
      row = [];
      cell = "";
    } else cell += c;
  }
  if (cell !== "" || row.length > 0) {
    row.push(cell);
    rows.push(row);
  }
  return rows.filter((r) => !(r.length === 1 && r[0] === ""));
}

function fromRows(rows: string[][]): TableData | undefined {
  const [head, ...body] = rows.filter((r) => !(r[0] ?? "").startsWith("#"));
  if (head === undefined || head.length === 0) return undefined;
  return { columns: head, rows: body.map((r) => head.map((_, i) => (r[i] === undefined || r[i] === "" ? null : (r[i] ?? null)))) };
}

function nativeTable(t: HTMLTableElement): TableData | undefined {
  const lines = Array.from(t.rows).map((r) => Array.from(r.cells).map((c) => c.textContent?.trim() ?? ""));
  return fromRows(lines);
}

function ariaTable(t: HTMLElement): TableData | undefined {
  const head = Array.from(t.querySelectorAll('[role="columnheader"]')).map((c) => c.textContent?.trim() ?? "");
  if (head.length === 0) return undefined;
  const rows = Array.from(t.querySelectorAll('[role="row"]'))
    .map((r) => Array.from(r.querySelectorAll('[role="cell"], [role="gridcell"]')).map((c) => c.textContent?.trim() ?? ""))
    .filter((r) => r.length > 0);
  return fromRows([head, ...rows]);
}

/** The table a panel shows, with where it came from; undefined when it shows none. */
export async function captureTable(panel: OpenPanel): Promise<{ table: TableData; via: string } | undefined> {
  const exporter = getPanelCsvExporter(panel.id);
  if (exporter !== undefined) {
    try {
      const r = await exporter();
      const text = typeof r.data === "string" ? r.data : await r.data.text();
      const table = fromRows(parseCsv(text));
      if (table !== undefined) return { table, via: "panel export" };
    } catch {
      // fall through to the DOM
    }
  }
  const body = panel.element.querySelector<HTMLElement>(".panel__body") ?? panel.element;
  const grid = body.querySelector<HTMLElement>(".ui-table");
  if (grid !== null) {
    const t = readTableText(grid);
    if (t !== undefined && t.columns.length > 0) {
      return { table: { columns: [...t.columns], rows: t.rows.map((r) => [...r]) }, via: "table" };
    }
  }
  const native = body.querySelector("table");
  if (native !== null) {
    const t = nativeTable(native);
    if (t !== undefined) return { table: t, via: "table" };
  }
  const aria = body.querySelector<HTMLElement>('[role="table"], [role="grid"]');
  if (aria !== null) {
    const t = ariaTable(aria);
    if (t !== undefined) return { table: t, via: "table" };
  }
  return undefined;
}

/** The panel's command line as the header shows it (`PETR4 B3 · FA` → best effort). */
export function panelCommand(panel: OpenPanel): string {
  return panel.label.replace(/\s*·\s*/g, " ").trim();
}

/** Tab-separated text for pasting into spreadsheet cells. */
export function toTsv(t: TableData): string {
  const esc = (s: string | null): string => (s ?? "").replace(/[\t\r\n]+/g, " ");
  return [t.columns.map(esc).join("\t"), ...t.rows.map((r) => t.columns.map((_, i) => esc(r[i] ?? null)).join("\t"))].join("\r\n");
}
