// QM grid: one Perspective table, view and <perspective-viewer> on the leased client of the shared
// SPEC-0020 M2 engine (SPEC-0008 §4.5, A3.2). The table is indexed on "figi". Quote Arrow buffers go
// to table.update(buffer) exactly as received: nothing is decoded on the main thread. List,
// reference, freshness and exchange-clock columns (<= 500 rows) are applied as columnar objects.
// SPEC-0020 A6 (M2.1): the viewer sits in flow inside the grid host; it is loaded and restored only through
// the engine's A6.1 helper, reached lazily via `restoreViewer` (qm/engine.ts); the pack
// never calls the viewer's load / restore / flush / resize itself and adds no style, listener or node
// inside the Datagrid's shadow root. Every value the grid shows comes from the view config
// (`grid-columns.ts`); interaction uses only events of the viewer element itself.
import { getLogger } from "../../../telemetry/logger";
import type { PerspectiveLease } from "../../../ui/engines/perspective";
import { encodeColumns, QUOTE_COLUMNS as ARROW_QUOTE_COLUMNS, type ColumnInput } from "../data/arrow";
import { LIST_INDEX_COLUMN } from "./lists/sort";
import {
  buildViewConfig,
  FRESH_COLUMN_NAME,
  gridColumnByName,
  sortableColumnByName,
  TABLE_LIST_COLUMNS,
  TABLE_REFERENCE_COLUMNS,
  TABLE_TEXT_COLUMNS,
  UPDATED_UTC_COLUMN,
  type ViewConfigInput,
} from "./grid-columns";
import { restoreViewer } from "./engine";

const log = getLogger("widgets.core");

export const VIEWER_TAG = "perspective-viewer";

export interface PspViewLike {
  to_csv(window?: unknown): Promise<string>;
  to_columns(window?: { start_row?: number; end_row?: number }): Promise<object>;
  delete(): Promise<void>;
}

export interface PspTableLike {
  update(data: ArrayBuffer | Record<string, unknown[]>): Promise<void>;
  remove(keys: unknown[]): Promise<void>;
  view(config?: Record<string, unknown>): Promise<PspViewLike>;
  delete(): Promise<void>;
}

export interface PspClientLike {
  table(data: ArrayBuffer, options: { index: string; name: string }): Promise<PspTableLike>;
}

/** The <perspective-viewer> API the grid itself calls; loading and restoring go through the engine (A6.1). */
export interface PerspectiveViewerLike extends HTMLElement {
  getView(): Promise<PspViewLike>;
  delete(): Promise<void>;
}

/** A Datagrid header click, as the pack's §4.5.1 sort reads it (see `sortGesture`). */
export type SortGesture = { readonly kind: "column"; readonly key: string } | { readonly kind: "clear" } | { readonly kind: "revert" };

export interface QmGridOptions {
  readonly host: HTMLElement;
  readonly lease: PerspectiveLease;
  readonly tableName: string;
  readonly onRowClick: (figi: string) => void;
  readonly onRowDoubleClick: () => void;
  readonly onHeaderSort: (gesture: SortGesture) => void;
  /** The grid host's width changed (debounced): the owner re-runs `configure` so the columns refill it. */
  readonly onWidthChange?: () => void;
}

/** Trailing debounce of host resizes before the columns are re-fitted (one restore per drag pause). */
export const RESIZE_DEBOUNCE_MS = 120;

type SortTerm = readonly [string, string];

function sortTerms(raw: unknown): SortTerm[] | null {
  if (!Array.isArray(raw)) return null;
  const out: SortTerm[] = [];
  for (const t of raw) {
    if (!Array.isArray(t) || typeof t[0] !== "string" || typeof t[1] !== "string") return null;
    out.push([t[0], t[1]]);
  }
  return out;
}

const HIDDEN_SORT_COLUMNS: ReadonlySet<string> = new Set([LIST_INDEX_COLUMN, UPDATED_UTC_COLUMN]);

const isHiddenSortTerm = (name: string): boolean => name.startsWith("__missing_") || HIDDEN_SORT_COLUMNS.has(name);

/**
 * Reads a sort the Datagrid applied by itself after a header click. Its rotation (another header →
 * desc, desc → asc, asc → none) is the §4.5.1 rotation, so the clicked header is all the pack needs:
 * a sortable column → that column; an empty sort → the active column rotated to list order; the
 * freshness column or anything else → the pack's own sort is restored unchanged.
 *
 * QM-GRID-1: a Ctrl/Meta/Alt+click makes the Datagrid keep the existing terms and append (or rotate
 * in place) the clicked column's term, so the first visible term is still the active column. The
 * clicked column is therefore the first visible term that is not in `applied` (the sort the pack
 * last restored) with the same direction; a visible applied term that disappeared is the active
 * column rotated past ascending (→ list order).
 */
export function sortGesture(terms: readonly SortTerm[], applied: readonly SortTerm[] = []): SortGesture {
  if (terms.length === 0) return { kind: "clear" };
  const before = new Set(applied.map(([n, d]) => `${n} ${d}`));
  for (const [name, dir] of terms) {
    if (isHiddenSortTerm(name) || before.has(`${name} ${dir}`)) continue;
    const col = sortableColumnByName(name);
    return col === undefined ? { kind: "revert" } : { kind: "column", key: col.key };
  }
  const now = new Set(terms.map(([n]) => n));
  if (applied.some(([n]) => !isHiddenSortTerm(n) && !now.has(n) && sortableColumnByName(n) !== undefined)) return { kind: "clear" };
  return { kind: "revert" };
}

/** Empty Arrow stream with every table column, so the table's types equal the quote stream's (i64 time). */
export function emptyTableBuffer(): ArrayBuffer {
  const cols: ColumnInput[] = [];
  for (const c of ARROW_QUOTE_COLUMNS) {
    if (c.type === "utf8") cols.push({ name: c.name, nullable: true, col: { type: "utf8", values: [] } });
    else if (c.type === "i64") cols.push({ name: c.name, nullable: true, col: { type: "i64", values: [] } });
    else cols.push({ name: c.name, nullable: true, col: { type: "f64", values: [] } });
  }
  for (const name of TABLE_REFERENCE_COLUMNS) cols.push({ name, nullable: true, col: { type: "f64", values: [] } });
  for (const name of TABLE_LIST_COLUMNS) {
    if (TABLE_TEXT_COLUMNS.has(name)) cols.push({ name, nullable: true, col: { type: "utf8", values: [] } });
    else cols.push({ name, nullable: true, col: { type: "f64", values: [] } });
  }
  return encodeColumns(cols, 0);
}

export interface QmGrid {
  readonly viewer: PerspectiveViewerLike;
  /** Quote Arrow buffer, passed to table.update unchanged. */
  updateQuotes(buffer: ArrayBuffer): Promise<void>;
  /** Columnar upsert of list / reference / freshness / clock columns (<= 500 rows). */
  upsert(columns: Record<string, unknown[]>): Promise<void>;
  remove(figis: readonly string[]): Promise<void>;
  configure(input: Omit<ViewConfigInput, "table">): Promise<void>;
  /** FIGIs of the view's rows in view order (sort and filter applied). */
  figisInViewOrder(): Promise<string[]>;
  /** The display label the grid shows for `figi`. */
  labelOf(figi: string): string | undefined;
  exportCsv(): Promise<string>;
  /** A6.4: removes the viewer at once and stops listening; calls nothing on the viewer or the client. */
  abandon(): void;
  /** Removes the viewer, then deletes the viewer's view and the table. */
  dispose(): Promise<void>;
}

/** Creates the table and the viewer. Rejects if the engine refuses; the viewer is removed first. */
export async function createQmGrid(opts: QmGridOptions, initial: Omit<ViewConfigInput, "table">): Promise<QmGrid> {
  const client = opts.lease.client as unknown as PspClientLike;
  const table = await client.table(emptyTableBuffer(), { index: "figi", name: opts.tableName });
  // A6.1: created only after the lease resolved, in flow inside the sized grid host, never fixed.
  const viewer = document.createElement(VIEWER_TAG) as unknown as PerspectiveViewerLike;
  viewer.className = "qm__viewer";
  opts.host.append(viewer);

  let config: Omit<ViewConfigInput, "table"> = initial;
  let appliedSort = "";
  let appliedTerms: SortTerm[] = [];
  let appliedWidth = 0;
  let disposed = false;
  let resizeTimer: ReturnType<typeof setTimeout> | undefined;
  /** The host's laid-out width (0 before layout, and under jsdom). */
  const hostWidth = (): number => Math.max(0, Math.floor(opts.host.clientWidth));
  const figiByLabel = new Map<string, string>();
  const labelByFigi = new Map<string, string>();

  const figiOfLabel = (v: unknown): string | undefined => (typeof v === "string" ? figiByLabel.get(v) : undefined);

  const onClick = (ev: Event): void => {
    if (disposed) return;
    const detail = (ev as CustomEvent<{ row?: Record<string, unknown> } | null>).detail;
    const figi = figiOfLabel(detail?.row?.["Symbol"]);
    if (figi !== undefined) opts.onRowClick(figi);
  };
  const onDblClick = (): void => {
    if (!disposed) opts.onRowDoubleClick();
  };
  const onConfigUpdate = (ev: Event): void => {
    if (disposed) return;
    const detail = (ev as CustomEvent<{ getConfig?: () => unknown } | null>).detail;
    let cfg: unknown;
    try {
      cfg = detail?.getConfig?.(); // valid only synchronously inside the event (5.12.0)
    } catch {
      return;
    }
    const terms = sortTerms((cfg as { sort?: unknown } | null | undefined)?.sort);
    if (terms === null || JSON.stringify(terms) === appliedSort) return;
    opts.onHeaderSort(sortGesture(terms, appliedTerms));
  };
  viewer.addEventListener("perspective-click", onClick);
  viewer.addEventListener("dblclick", onDblClick);
  viewer.addEventListener("perspective-config-update", onConfigUpdate);
  // Owner capture note: the columns fill the host, so a host resize re-fits them (debounced, through the owner).
  const resizeObserver =
    typeof ResizeObserver === "function" && opts.onWidthChange !== undefined
      ? new ResizeObserver(() => {
          if (disposed || hostWidth() === appliedWidth) return;
          if (resizeTimer !== undefined) clearTimeout(resizeTimer);
          resizeTimer = setTimeout(() => {
            resizeTimer = undefined;
            if (!disposed && hostWidth() !== appliedWidth) opts.onWidthChange?.();
          }, RESIZE_DEBOUNCE_MS);
        })
      : undefined;
  resizeObserver?.observe(opts.host);
  const detach = (): void => {
    viewer.removeEventListener("perspective-click", onClick);
    viewer.removeEventListener("dblclick", onDblClick);
    viewer.removeEventListener("perspective-config-update", onConfigUpdate);
    resizeObserver?.disconnect();
    if (resizeTimer !== undefined) clearTimeout(resizeTimer);
    resizeTimer = undefined;
  };

  const apply = async (): Promise<void> => {
    const width = hostWidth();
    const cfg = buildViewConfig({ ...config, table: opts.tableName, ...(width > 0 ? { width } : {}) });
    appliedSort = JSON.stringify(cfg.sort);
    appliedTerms = cfg.sort.map(([n, d]): SortTerm => [n, d]);
    appliedWidth = width;
    await restoreViewer(viewer, opts.lease, cfg);
  };

  try {
    await apply();
  } catch (err) {
    disposed = true;
    detach();
    viewer.remove();
    await viewer.delete().catch(() => undefined);
    await table.delete().catch(() => undefined);
    throw err;
  }

  return {
    viewer,
    updateQuotes(buffer) {
      return table.update(buffer);
    },
    upsert(columns) {
      const figis = columns["figi"];
      const labels = columns["symbol"];
      if (Array.isArray(figis) && Array.isArray(labels)) {
        figis.forEach((f, i) => {
          const label = labels[i];
          if (typeof f !== "string" || typeof label !== "string") return;
          const old = labelByFigi.get(f);
          if (old !== undefined && figiByLabel.get(old) === f) figiByLabel.delete(old);
          labelByFigi.set(f, label);
          figiByLabel.set(label, f);
        });
      }
      return table.update(columns);
    },
    async remove(figis) {
      if (figis.length === 0) return;
      for (const f of figis) {
        const old = labelByFigi.get(f);
        if (old !== undefined && figiByLabel.get(old) === f) figiByLabel.delete(old);
        labelByFigi.delete(f);
      }
      await table.remove([...figis]);
    },
    async configure(next) {
      config = next;
      await apply();
    },
    async figisInViewOrder() {
      const view = await viewer.getView();
      const cols = (await view.to_columns()) as Record<string, unknown[] | undefined>;
      const out: string[] = [];
      for (const v of cols["Symbol"] ?? []) {
        const figi = figiOfLabel(v);
        if (figi !== undefined) out.push(figi);
      }
      return out;
    },
    labelOf(figi) {
      return labelByFigi.get(figi);
    },
    async exportCsv() {
      const cfg = buildViewConfig({ ...config, table: opts.tableName });
      const columns = ["figi", "symbol", ...cfg.columns.filter((c) => c !== "Symbol" && c !== FRESH_COLUMN_NAME && gridColumnByName(c) !== undefined)];
      const view = await table.view({ columns, expressions: cfg.expressions, sort: cfg.sort, filter: cfg.filter });
      try {
        return await view.to_csv();
      } finally {
        await view.delete();
      }
    },
    abandon() {
      if (disposed) return;
      disposed = true;
      detach();
      viewer.remove();
    },
    async dispose() {
      if (disposed) return;
      disposed = true;
      detach();
      viewer.remove();
      try {
        await viewer.delete();
      } catch {
        log.warn("qm viewer delete failed");
      }
      try {
        await table.delete();
      } catch {
        log.warn("qm table delete failed");
      }
    },
  };
}
