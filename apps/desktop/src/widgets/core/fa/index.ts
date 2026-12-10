// FA — Financial statements (vertical slice 2, brief §1): toolbar `Income | Balance | Cash flow` ×
// `Annual | Quarterly`, one `DataTable` (static reference data, ≤ ~40 rows × 9 columns; brief §7.3)
// with line items as rows and periods as columns, newest on the right. Data: the C1 dataset
// `fa.statements` read through `fetch_dataset_arrow` (latest-known values at `asOfUtc = now`, D3),
// after asking the composition host to sync the issuer's filings once per mount (a symbol change
// remounts), re-read on `completed` / `fresh`. No demo fixture: FA shows live filings or a statement.
import { missingSecurityText } from "../data/identity-status";
import "./fa.css";
import { csvText } from "../chart/core/csv";
import type { WidgetMountContext } from "../../../registry/contracts";
import { DataTable, EmptyState, PanelToolbar, Segmented, Statement, attachTooltip, getPanelHost } from "../../../ui";
import type { Column, ExportFormat, ExportResult, PanelHelp } from "../../../ui";
import { h } from "../../../ui/types";
import { getLogger } from "../../../telemetry/logger";
import { DATASET_FA_STATEMENTS, datasetQuery } from "../data/datasets";
import { isDemoFrozen } from "../data/demo-hub";
import { type HostSyncResult, syncFundamentals } from "../data/host-sync";
import type { FreshnessMeta } from "../data/types";
import {
  FA_FREQS,
  FA_STATEMENTS,
  type FaFreq,
  type FaSpan,
  type FaLine,
  type FaStatement,
  type FaTable,
  cellTooltip,
  decodeStatement,
  formatFaValue,
  spanItems,
  spanPeriods,
  statementCsv,
  unitCaption,
} from "./model";

export * from "./model";

const log = getLogger("widgets.core");

export const FA_HELP: PanelHelp = {
  summary: "Financial statements from the issuer's filings: income statement, balance sheet and cash flow, annual or quarterly.",
  sections: [
    {
      title: "Values",
      body: "Amounts are in millions of the reporting currency; per-share values have 2 decimals. Each value is the latest known (as restated). Hover a value for its filing, vintage and known-at time.",
    },
    { title: "Derived values", body: "Italic values are computed, e.g. a fourth quarter as the fiscal year minus nine months; the tooltip gives the formula." },
  ],
};

export const NO_SECURITY_LEAD = "No security selected.";
export const NO_SECURITY_REST = "Type a ticker in the panel's security selector.";
export const UNSUPPORTED_LEAD = "Statement layout not supported for this issuer.";
export const UNSUPPORTED_REST = "Banks, insurers, IFRS filers and non-USD US filers are not covered yet.";
export const SYNCING_LEAD = "Fetching filings.";
export const SYNCING_REST = "The data host is syncing this issuer's statements.";
export const NOT_SYNCED_LEAD = "Not synced yet.";
export const NOT_SYNCED_REST = "Statements appear after the first filings sync.";
export const UNAVAILABLE_LEAD = "Financials unavailable.";
export const UNAVAILABLE_REST = "The data source did not return statements.";
export const NO_DATA_LEAD = "No statement data.";
export const NO_DATA_REST = "No stored filing has values for this statement.";

export interface FaHandle {
  unmount(): void;
  setVisible(visible: boolean): void;
  /** Resolves after the first read and the host sync (and its re-read) have settled. */
  readonly ready: Promise<void>;
}

function errorOf(err: unknown): { kind: string; component: string; field: string; reason: string } {
  if (typeof err !== "object" || err === null) return { kind: "unknown", component: "", field: "", reason: "" };
  const e = err as { kind?: unknown; detail?: { component?: unknown; field?: unknown; reason?: unknown } };
  const s = (v: unknown): string => (typeof v === "string" ? v : "");
  return { kind: s(e.kind) || "unknown", component: s(e.detail?.component), field: s(e.detail?.field), reason: s(e.detail?.reason) };
}

/** `invalid_argument { field: "issuer", reason: "UNSUPPORTED_LAYOUT" }`: banks, insurers, IFRS filers. */
export function isUnsupportedLayout(err: unknown): boolean {
  const e = errorOf(err);
  return e.kind === "invalid_argument" && e.field === "issuer" && e.reason === "UNSUPPORTED_LAYOUT";
}

/** `not_ready` before the listing's first fundamentals sync (or while storage opens). */
export function isNotSynced(err: unknown): boolean {
  const e = errorOf(err);
  return e.kind === "not_ready" && (e.component === "fundamentals" || e.component === "storage");
}

/** The filing source of a table, from its forms (D5 `sourceProvider`). */
function sourceOf(table: FaTable): string {
  for (const l of table.lines) {
    for (const cell of l.cells) {
      const form = cell?.form;
      if (form === null || form === undefined) continue;
      if (/^(DFP|ITR)/i.test(form)) return "cvm_dados_abertos";
      return "sec_edgar";
    }
  }
  return "filings";
}

export function mountFa(container: HTMLElement, ctx: WidgetMountContext): FaHandle {
  const host = getPanelHost(container);
  const root = h("div", "fa");
  container.append(root);
  host?.setHelp(FA_HELP);

  const figi = ctx.canonicalFigi;
  if (figi === undefined || figi === "") {
    const empty = EmptyState(missingSecurityText(ctx) ?? { lead: NO_SECURITY_LEAD, rest: NO_SECURITY_REST });
    root.append(empty.el);
    return {
      ready: Promise.resolve(),
      setVisible() {
        /* nothing runs */
      },
      unmount() {
        empty.destroy();
        root.remove();
        host?.setHelp(undefined);
      },
    };
  }

  const frozen = isDemoFrozen();
  let disposed = false;
  let statement: FaStatement = "income";
  let freq: FaFreq = "annual";
  let span: FaSpan = "default";
  let table: FaTable | null = null;
  let readErr: unknown = null;
  let syncing = false;
  let syncFail: Extract<HostSyncResult, { kind: "error" }> | null = null;
  let seq = 0;
  let reportedKey = "";

  const segStatement = Segmented({
    items: FA_STATEMENTS.map((s) => ({ id: s.id, label: s.label })),
    activeId: statement,
    size: "sm",
    onSelect: (id) => {
      statement = id as FaStatement;
      void read();
    },
  });
  segStatement.el.dataset["role"] = "statement";
  const segFreq = Segmented({
    items: FA_FREQS.map((f) => ({ id: f.id, label: f.label })),
    activeId: freq,
    size: "sm",
    onSelect: (id) => {
      freq = id as FaFreq;
      segSpan.update({ items: spanItems(freq), activeId: span });
      void read();
    },
  });
  segFreq.el.dataset["role"] = "freq";
  // History window (5Y | 10Y | All, or 8Q | 16Q | All): the data stays one static table.
  const segSpan = Segmented({
    items: spanItems(freq),
    activeId: span,
    size: "sm",
    onSelect: (id) => {
      span = id as FaSpan;
      void read();
    },
  });
  segSpan.el.dataset["role"] = "span";
  const toolbar = PanelToolbar({ left: [segStatement.el, segFreq.el, segSpan.el] });
  const caption = h("div", "fa__cap");
  caption.hidden = true;
  const note = h("div", "fa__note");
  note.hidden = true;
  const body = h("div", "fa__body");
  root.append(toolbar.el, caption, note, body);

  let grid: ReturnType<typeof DataTable<FaLine>> | null = null;
  let empty: { destroy(): void } | null = null;
  let noteSt: { destroy(): void } | null = null;

  // Cell tooltips: one kit tooltip per rendered value. DataTable re-creates row elements on every
  // render (and on row selection), so tooltips of detached cells are released after each render.
  const tips = new Map<HTMLElement, () => void>();
  let sweepQueued = false;
  const sweep = (): void => {
    sweepQueued = false;
    for (const [el, off] of tips) {
      if (!el.isConnected) {
        off();
        tips.delete(el);
      }
    }
  };
  const tip = (el: HTMLElement, text: string): void => {
    el.dataset["provenance"] = text;
    tips.set(el, attachTooltip(el, text));
    if (!sweepQueued) {
      sweepQueued = true;
      queueMicrotask(sweep);
    }
  };
  const releaseTips = (): void => {
    for (const off of tips.values()) off();
    tips.clear();
  };

  const columnsFor = (t: FaTable): Column<FaLine>[] => [
    {
      id: "line",
      header: "",
      width: "minmax(150px, 1.6fr)",
      value: (l) => l.label,
      render: (l) => h("span", "fa__line", l.label),
    },
    ...t.periods.map((p, i): Column<FaLine> => ({
      id: `p${i}`,
      header: p.label,
      align: "right",
      width: "minmax(76px, 1fr)",
      value: (l) => l.cells[i]?.value ?? null,
      render: (l) => {
        const cell = l.cells[i] ?? null;
        if (cell === null) {
          const v = h("span", "fa__v is-missing", "—");
          return v;
        }
        const v = h("span", `fa__v${cell.derived ? " is-derived" : ""}`, formatFaValue(cell));
        tip(v, cellTooltip(l, p, cell));
        return v;
      },
    })),
  ];

  const clearBody = (): void => {
    releaseTips();
    grid?.destroy();
    grid = null;
    empty?.destroy();
    empty = null;
  };

  const showEmpty = (lead: string, rest: string): void => {
    clearBody();
    caption.hidden = true;
    const st = EmptyState({ lead, rest });
    empty = st;
    body.replaceChildren(st.el);
  };

  const setNote = (lead: string | null, rest = ""): void => {
    noteSt?.destroy();
    noteSt = null;
    note.hidden = lead === null;
    if (lead === null) return;
    const st = Statement({ lead, rest, size: "sm" });
    noteSt = st;
    note.replaceChildren(st.el);
  };

  const reportFreshness = (t: FaTable): void => {
    if (t.latestKnownAtUtc === null) return;
    const meta: FreshnessMeta = { code: "*", sourceProvider: sourceOf(t), updatedAtUtc: t.latestKnownAtUtc };
    const key = `${meta.sourceProvider}|${meta.updatedAtUtc}`;
    if (key === reportedKey) return;
    reportedKey = key;
    ctx.onFreshnessChange(meta);
  };

  /** One place decides what the body shows, from the last read and the sync state. */
  function render(): void {
    if (disposed) return;
    root.dataset["statement"] = statement;
    root.dataset["freq"] = freq;
    if (table !== null && table.lines.length > 0 && table.periods.length > 0) {
      const t = table;
      caption.textContent = unitCaption(t);
      caption.hidden = false;
      empty?.destroy();
      empty = null;
      releaseTips();
      const cols = columnsFor(t);
      if (grid !== null) grid.el.style.minWidth = `${150 + t.periods.length * 76}px`;
      if (grid === null) {
        grid = DataTable<FaLine>({ columns: cols, rows: t.lines, rowKey: (l) => l.id });
        // Statements keep the filing's line order: header clicks never sort.
        grid.el.addEventListener("click", (ev) => {
          if ((ev.target as HTMLElement).closest(".ui-table__head") !== null) ev.stopPropagation();
        }, true);
        grid.el.style.minWidth = `${150 + t.periods.length * 76}px`;
        body.replaceChildren(grid.el);
      } else {
        grid.update({ columns: cols, rows: t.lines });
      }
      setNote(syncFail === null ? null : syncFail.lead, syncFail === null ? "" : syncFail.rest);
      reportFreshness(t);
      root.dataset["state"] = "table";
      return;
    }
    setNote(null);
    let state: string;
    if (isUnsupportedLayout(readErr)) {
      state = "unsupported";
      showEmpty(UNSUPPORTED_LEAD, UNSUPPORTED_REST);
    } else if (syncFail !== null) {
      state = "sync-error";
      showEmpty(syncFail.lead, syncFail.rest);
    } else if (syncing) {
      state = "syncing";
      showEmpty(SYNCING_LEAD, SYNCING_REST);
    } else if (readErr !== null && isNotSynced(readErr)) {
      state = "not-synced";
      showEmpty(NOT_SYNCED_LEAD, NOT_SYNCED_REST);
    } else if (readErr !== null) {
      state = "unavailable";
      showEmpty(UNAVAILABLE_LEAD, UNAVAILABLE_REST);
    } else {
      state = "no-data";
      showEmpty(NO_DATA_LEAD, NO_DATA_REST);
    }
    root.dataset["state"] = state;
  }

  let busy = 0;
  const setBusy = (delta: number): void => {
    busy += delta;
    host?.setBusy(busy > 0);
  };

  /** Reads the selected statement as of now (D3: values known at or before `asOfUtc`). */
  async function read(): Promise<void> {
    const my = ++seq;
    setBusy(1);
    try {
      const asOfUtc = new Date().toISOString();
      const buf = await ctx.dataHub.queryArrowBatch(datasetQuery(DATASET_FA_STATEMENTS, figi as string, { statement, freq, periods: spanPeriods(freq, span) }, asOfUtc));
      if (disposed || my !== seq) return;
      table = buf.byteLength === 0 ? null : decodeStatement(buf);
      readErr = null;
    } catch (err) {
      if (disposed || my !== seq) return;
      table = null;
      readErr = err;
      if (!isNotSynced(err) && !isUnsupportedLayout(err)) log.warn("fa statement read failed", { kind: errorOf(err).kind });
    } finally {
      setBusy(-1);
    }
    render();
  }

  /** Once per mount, outside the frozen demo workspace: ask the host to sync the issuer's filings. */
  async function sync(): Promise<void> {
    if (frozen || disposed) return;
    syncing = true;
    render();
    setBusy(1);
    let res: HostSyncResult;
    try {
      res = await syncFundamentals(ctx.dataHub, figi as string, ctx.symbolDisplay ?? "", () => !disposed);
    } finally {
      setBusy(-1);
    }
    if (disposed) return;
    syncing = false;
    if (res.kind === "reload") {
      syncFail = null;
      await read();
      return;
    }
    if (res.kind === "error") {
      log.info("fa host sync unavailable", { code: res.code });
      syncFail = res;
    }
    render();
  }

  const ready = Promise.allSettled([read(), sync()]).then(() => undefined);

  const fileName = (): string => `FA-${(ctx.symbolDisplay?.trim().split(/\s+/)[0] ?? "security").replace(/[^A-Za-z0-9_-]/g, "_")}-${statement}-${freq}.csv`;
  host?.setExportHandler(async (format: ExportFormat): Promise<ExportResult> => {
    if (format !== "csv" || table === null) throw new Error("nothing to export");
    return { filename: fileName(), mime: "text/csv", data: statementCsv(table, csvText) };
  }, ["csv"]);

  return {
    ready,
    setVisible() {
      /* no timers: a static reference table */
    },
    unmount() {
      if (disposed) return;
      disposed = true;
      clearBody();
      noteSt?.destroy();
      segStatement.destroy();
      segFreq.destroy();
      segSpan.destroy();
      toolbar.destroy();
      root.remove();
      if (host !== undefined) {
        host.setExportHandler(undefined);
        host.setHelp(undefined);
        host.setBusy(false);
      }
    },
  };
}
