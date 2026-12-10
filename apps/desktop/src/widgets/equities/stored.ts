// Storage-backed equity panels of batch H: CF (company filings and the cash-flow view), RA (ratio
// analysis over time), KPI (key metrics summary) and STAT (return statistics). Like FA, each reads a
// C1 dataset through `fetch_dataset_arrow` as of now (D3), and asks the composition host once per mount
// to sync what it reads: the issuer's filings (CF, RA, KPI) and/or the listing's daily bars (RA, KPI,
// STAT), re-reading when a sync brings data. The UI never fetches (S4); no demo fixture.
import { missingSecurityText } from "../core/data/identity-status";
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { DASH, fmtDate, fmtNumber, fmtSigned, toneOf } from "../../ui/format";
import { KeyValue } from "../../ui/KeyValue";
import { Segmented } from "../../ui/Segmented";
import { attachTooltip } from "../../ui";
import { datasetQuery } from "../core/data/datasets";
import { isDemoFrozen } from "../core/data/demo-hub";
import { syncDailyBars, syncFundamentals, type HostSyncResult } from "../core/data/host-sync";
import { isNotSynced, isUnsupportedLayout } from "../core/fa";
import { decodeStatement, type FaLine, type FaTable } from "../core/fa/model";
import { createMonitorFrame, PERSONAL_USE_LABEL } from "../monitors/shared/panel";
import { block, DEMO_STATEMENT, NO_SECURITY } from "./shared";
import {
  DATASET_CF_FILINGS,
  DATASET_CF_VIEW,
  DATASET_KPI_SUMMARY,
  DATASET_RA_RATIOS,
  DATASET_STAT_RETURNS,
  decodeFilings,
  decodeKpis,
  decodeStats,
  formatKpi,
  formatMetric,
  KPI_GROUPS,
  metricTooltip,
  personalUseOf,
  sourceName,
  splitText,
  type Filing,
  type WindowStat,
} from "./stored-model";

type Mounted = { unmount(): void; setVisible(visible: boolean): void };

const span = (s: string, className = ""): HTMLElement => {
  const el = document.createElement("span");
  el.textContent = s;
  if (className !== "") el.className = className;
  return el;
};
const note = (s: string): HTMLElement => {
  const el = document.createElement("div");
  el.className = "eq-note";
  el.textContent = s;
  return el;
};

/** What one read drew: its teardown, footer detail and provenance. */
interface Drawn {
  readonly teardown: () => void;
  readonly detail: string;
  readonly knownAtMs: number | null;
  readonly personalUse: boolean;
}

interface StoredSpec {
  readonly className: string;
  readonly noun: string;
  readonly fundamentals: boolean;
  readonly bars: boolean;
  /** The dataset and params of the current view. */
  query(): { dataset: string; params: Record<string, string> };
  /** Draws an answer into `el`, or returns null when it has nothing to show. */
  draw(buffer: ArrayBuffer, el: HTMLElement): Drawn | null;
  readonly emptyRest: string;
  toolbar?: (reread: () => void) => { els: HTMLElement[]; destroy(): void };
}

/** Plain words for a failed read: unsupported layout, not synced yet, or unavailable. */
export function readStatement(noun: string, err: unknown, syncing: boolean): { lead: string; rest: string } {
  if (isUnsupportedLayout(err)) return { lead: `${noun}: statement layout not supported for this issuer.`, rest: "Banks, insurers, IFRS filers and non-USD US filers are not covered yet." };
  if (isNotSynced(err) || (typeof err === "object" && err !== null && (err as { kind?: unknown }).kind === "not_ready")) {
    return syncing ? { lead: `Fetching data for ${noun.toLowerCase()}.`, rest: "The data host is syncing this listing." } : { lead: "Not synced yet.", rest: `${noun} appears after the first sync of this listing.` };
  }
  return { lead: `${noun} is unavailable.`, rest: "Storage did not answer. The panel reads again after the next sync." };
}

function mountStored(container: HTMLElement, ctx: WidgetMountContext, spec: StoredSpec): Mounted {
  const frame = createMonitorFrame(container, ctx, { className: `eq ${spec.className}`, label: spec.noun });
  const view = document.createElement("div");
  view.className = "eq-view";
  frame.content.append(view);
  const figi = ctx.canonicalFigi;
  if (figi === undefined || figi === "") {
    frame.showEmpty(missingSecurityText(ctx) ?? NO_SECURITY(spec.noun, ctx.commandCode));
    return { unmount: () => frame.destroy(), setVisible: () => undefined };
  }
  const frozen = isDemoFrozen();
  let disposed = false;
  let teardown: (() => void) | null = null;
  let syncing = 0;
  let syncFail: Extract<HostSyncResult, { kind: "error" }> | null = null;
  let seq = 0;
  let drawn = false;

  const clear = (): void => {
    teardown?.();
    teardown = null;
    view.replaceChildren();
  };

  async function read(): Promise<void> {
    const my = ++seq;
    const q = spec.query();
    let buf: ArrayBuffer;
    try {
      buf = await ctx.dataHub.queryArrowBatch(datasetQuery(q.dataset, figi as string, q.params, new Date().toISOString()));
    } catch (err) {
      if (disposed || my !== seq) return;
      clear();
      drawn = false;
      frame.showEmpty(syncFail !== null && !isUnsupportedLayout(err) ? { lead: syncFail.lead, rest: syncFail.rest } : readStatement(spec.noun, err, syncing > 0));
      frame.setProvenance({ demo: false, personalUse: false, knownAtMs: null, refreshing: syncing > 0 });
      return;
    }
    if (disposed || my !== seq) return;
    clear();
    const d = buf.byteLength === 0 ? null : spec.draw(buf, view);
    if (d === null) {
      drawn = false;
      frame.showEmpty(syncing > 0 ? { lead: `Fetching data for ${spec.noun.toLowerCase()}.`, rest: "The data host is syncing this listing." } : { lead: `${spec.noun}: nothing to show.`, rest: spec.emptyRest });
      frame.setProvenance({ demo: false, personalUse: false, knownAtMs: null, refreshing: syncing > 0 });
      return;
    }
    drawn = true;
    teardown = d.teardown;
    frame.showEmpty(null);
    frame.setDetail(syncFail === null ? d.detail : `${d.detail} · ${syncFail.lead}`);
    frame.setProvenance({ demo: false, personalUse: d.personalUse, knownAtMs: d.knownAtMs, refreshing: syncing > 0 });
  }

  async function sync(run: () => Promise<HostSyncResult>): Promise<void> {
    if (frozen || disposed) return;
    syncing += 1;
    let res: HostSyncResult;
    try {
      res = await run();
    } finally {
      syncing -= 1;
    }
    if (disposed) return;
    if (res.kind === "error") syncFail = res;
    if (res.kind === "reload" || res.kind === "error" || !drawn) await read();
  }

  const tb = spec.toolbar?.(() => void read());
  if (tb !== undefined) frame.setToolbar(tb.els);
  frame.showEmpty({ lead: `Loading ${ctx.symbolDisplay ?? ""}…`, rest: `Reading ${spec.noun.toLowerCase()} from storage.` });
  if (frozen) {
    frame.showEmpty(DEMO_STATEMENT(spec.noun));
  } else {
    const alive = (): boolean => !disposed;
    const display = ctx.symbolDisplay ?? "";
    void read();
    if (spec.fundamentals) void sync(() => syncFundamentals(ctx.dataHub, figi, display, alive));
    if (spec.bars) void sync(() => syncDailyBars(ctx.dataHub, figi, display, alive));
  }
  return {
    setVisible() {
      /* static reference data: no timers */
    },
    unmount() {
      disposed = true;
      clear();
      tb?.destroy();
      frame.destroy();
    },
  };
}

// ---- metric tables (CF cash flow, RA) --------------------------------------------------------------------

/** A periods-as-columns table of an `fa_statement`-shaped answer, with D5 tooltips. */
function metricTable(t: FaTable): { el: HTMLElement; destroy(): void } {
  const offs: (() => void)[] = [];
  const columns: Column<FaLine>[] = [
    { id: "line", header: "", width: "minmax(170px, 1.6fr)", value: (l) => l.label },
    ...t.periods.map((p, i): Column<FaLine> => ({
      id: `p${i}`,
      header: p.label,
      align: "right",
      width: "minmax(72px, 1fr)",
      value: (l) => l.cells[i]?.value ?? null,
      render: (l) => {
        const cell = l.cells[i] ?? null;
        if (cell === null) return span(DASH, "is-missing");
        const v = span(formatMetric(cell), cell.derived ? "is-derived" : "");
        v.dataset["provenance"] = metricTooltip(l, p, cell);
        offs.push(attachTooltip(v, v.dataset["provenance"]));
        return v;
      },
    })),
  ];
  const grid = DataTable<FaLine>({ columns, rows: t.lines, rowKey: (l) => l.id, size: "xs" });
  grid.el.addEventListener("click", (ev) => {
    if ((ev.target as HTMLElement).closest(".ui-table__head") !== null) ev.stopPropagation();
  }, true);
  return {
    el: grid.el,
    destroy() {
      for (const off of offs) off();
      grid.destroy();
    },
  };
}

const latestMs = (t: FaTable): number | null => (t.latestKnownAtUtc === null ? null : Date.parse(t.latestKnownAtUtc));

type Freq = "annual" | "quarterly";
const FREQS = [
  { id: "annual", label: "Annual" },
  { id: "quarterly", label: "Quarterly" },
];

// ---- CF --------------------------------------------------------------------------------------------------

export type CfView = "filings" | "cash_flow";

export function mountCf(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let view: CfView = "filings";
  let freq: Freq = "annual";
  return mountStored(container, ctx, {
    className: "eq-cf",
    noun: "Company filings",
    fundamentals: true,
    bars: false,
    emptyRest: "No filing of this issuer is stored yet.",
    query: () => (view === "filings" ? { dataset: DATASET_CF_FILINGS, params: {} } : { dataset: DATASET_CF_VIEW, params: { freq, periods: freq === "annual" ? "10" : "12" } }),
    toolbar(reread) {
      const segView = Segmented({
        items: [
          { id: "filings", label: "Filings" },
          { id: "cash_flow", label: "Cash flow" },
        ],
        activeId: view,
        size: "sm",
        onSelect: (id) => {
          view = id as CfView;
          reread();
        },
      });
      const segFreq = Segmented({ items: FREQS, activeId: freq, size: "sm", onSelect: (id) => ((freq = id as Freq), reread()) });
      return {
        els: [segView.el, segFreq.el],
        destroy() {
          segView.destroy();
          segFreq.destroy();
        },
      };
    },
    draw(buf, el) {
      if (view === "filings") {
        const filings = decodeFilings(buf);
        if (filings.length === 0) return null;
        const columns: Column<Filing>[] = [
          { id: "published", header: "Published (UTC)", width: "136px", value: (f) => f.publishedUtc, render: (f) => span(fmtDate(f.publishedUtc, "datetime")) },
          { id: "known", header: "Stored (UTC)", width: "136px", value: (f) => f.knownAtUtc, render: (f) => span(f.knownAtUtc === f.publishedUtc ? "" : fmtDate(f.knownAtUtc, "datetime")) },
          { id: "form", header: "Form", width: "72px", value: (f) => f.form, render: (f) => span(f.amendment ? `${f.form} ✱` : f.form) },
          { id: "period", header: "Period", width: "72px", value: (f) => f.periodLabel ?? "" },
          { id: "end", header: "Period end", width: "92px", value: (f) => f.periodEnd ?? "", render: (f) => span(fmtDate(f.periodEnd, "date")) },
          { id: "facts", header: "Facts", align: "right", width: "64px", value: (f) => f.facts },
          { id: "source", header: "Source", width: "92px", value: (f) => sourceName(f.source) },
          { id: "vintage", header: "Publication", value: (f) => f.vintageId },
        ];
        const t = DataTable<Filing>({ columns, rows: filings, rowKey: (f) => f.vintageId, size: "xs" });
        el.append(block(`Filings (${filings.length})`, t.el), note("Every stored filing of the issuer, newest first. Published: when the source made it public; Stored: when this app captured it, shown when later (point-in-time reads use it). ✱ amends an earlier filing."));
        const newest = Date.parse(filings[0]?.knownAtUtc ?? "");
        return { teardown: () => t.destroy(), detail: `${filings.length} filings · ${sourceName(filings[0]?.source ?? "")}`, knownAtMs: Number.isFinite(newest) ? newest : null, personalUse: false };
      }
      const table = decodeStatement(buf);
      if (table.lines.length === 0 || table.periods.length === 0) return null;
      const t = metricTable(table);
      el.append(
        block(`Cash flow · ${table.currency ?? "reporting currency"} millions`, t.el),
        note("Latest known values (as restated). Free cash flow = operating cash flow − capex. Hover a value for its formula and filing."),
      );
      return { teardown: () => t.destroy(), detail: `${table.periods.length} periods`, knownAtMs: latestMs(table), personalUse: false };
    },
  });
}

// ---- RA --------------------------------------------------------------------------------------------------

export function mountRa(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let freq: Freq = "annual";
  return mountStored(container, ctx, {
    className: "eq-ra",
    noun: "Ratio analysis",
    fundamentals: true,
    bars: true,
    emptyRest: "No stored filing has the values these ratios need.",
    query: () => ({ dataset: DATASET_RA_RATIOS, params: { freq, periods: freq === "annual" ? "10" : "12" } }),
    toolbar(reread) {
      const seg = Segmented({ items: FREQS, activeId: freq, size: "sm", onSelect: (id) => ((freq = id as Freq), reread()) });
      return { els: [seg.el], destroy: () => seg.destroy() };
    },
    draw(buf, el) {
      const table = decodeStatement(buf);
      if (table.lines.length === 0 || table.periods.length === 0) return null;
      const personal = personalUseOf(buf);
      const t = metricTable(table);
      el.append(
        block(freq === "annual" ? "Fiscal years" : "Quarters (flows trailing twelve months)", t.el),
        note(
          "Margins, returns and balance ratios use the latest known values (as restated). Valuation multiples are point in time: the close before the source first published each period (SEC acceptance, CVM receipt), with only the figures published then. Raw closes; — where no close or share count is stored.",
        ),
      );
      return { teardown: () => t.destroy(), detail: `${table.periods.length} periods${personal ? ` · prices ${PERSONAL_USE_LABEL}` : ""}`, knownAtMs: latestMs(table), personalUse: personal };
    },
  });
}

// ---- KPI -------------------------------------------------------------------------------------------------

export function mountKpi(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  return mountStored(container, ctx, {
    className: "eq-kpi",
    noun: "Company KPIs",
    fundamentals: true,
    bars: true,
    emptyRest: "No stored filing has the values these metrics need.",
    query: () => ({ dataset: DATASET_KPI_SUMMARY, params: {} }),
    draw(buf, el) {
      const kpis = decodeKpis(buf);
      if (!kpis.some((k) => k.value !== null)) return null;
      const personal = personalUseOf(buf);
      const notes = new Set<string>();
      const groups = KPI_GROUPS.map((g) => ({
        title: g.title,
        rows: kpis
          .filter((k) => k.group === g.id)
          .map((k) => {
            if (k.value === null && k.note !== null) notes.add(`${k.label}: ${k.note}`);
            return { key: k.basis === null ? k.label : `${k.label} (${k.basis})`, value: formatKpi(k), tone: k.unit === "%" && (k.group === "growth" || k.id.endsWith("_growth")) ? toneOf(k.value) : ("neutral" as const) };
          }),
      })).filter((g) => g.rows.length > 0);
      const kv = KeyValue({ dense: true, groups });
      const top = document.createElement("div");
      top.className = "eq-row";
      top.append(kv.el);
      el.append(top);
      if (notes.size > 0) el.append(note([...notes].join(" · ")));
      el.append(note("Latest fiscal data known now (TTM where four quarters are filed, else the last fiscal year); valuation at the last stored close."));
      const known = kpis.map((k) => (k.knownAtUtc === null ? Number.NaN : Date.parse(k.knownAtUtc))).filter(Number.isFinite);
      return { teardown: () => kv.destroy(), detail: personal ? `prices ${PERSONAL_USE_LABEL}` : "", knownAtMs: known.length === 0 ? null : Math.max(...known), personalUse: personal };
    },
  });
}

// ---- STAT ------------------------------------------------------------------------------------------------

const pct = (v: number | null, dp = 1): string => (v === null ? DASH : `${fmtNumber(v, { dp })}%`);
const spct = (v: number | null, dp = 1): string => (v === null ? DASH : `${fmtSigned(v, dp)}%`);
const ratio = (v: number | null): string => fmtNumber(v, { dp: 2 });

export const STAT_COLUMNS: readonly { id: string; header: string; get: (w: WindowStat) => number | null; fmt: (v: number | null) => string; signed?: boolean }[] = [
  { id: "total", header: "Return", get: (w) => w.totalReturn, fmt: (v) => spct(v), signed: true },
  { id: "cagr", header: "CAGR", get: (w) => w.cagr, fmt: (v) => spct(v), signed: true },
  { id: "vol", header: "Vol (ann.)", get: (w) => w.annVol, fmt: (v) => pct(v) },
  { id: "sharpe", header: "Sharpe", get: (w) => w.sharpe, fmt: ratio },
  { id: "sortino", header: "Sortino", get: (w) => w.sortino, fmt: ratio },
  { id: "skew", header: "Skew", get: (w) => w.skew, fmt: ratio },
  { id: "kurt", header: "Kurtosis", get: (w) => w.kurtosis, fmt: ratio },
  { id: "mdd", header: "Max DD", get: (w) => w.maxDrawdown, fmt: (v) => spct(v), signed: true },
  { id: "var95", header: "VaR 95", get: (w) => w.var95, fmt: (v) => pct(v, 2) },
  { id: "var99", header: "VaR 99", get: (w) => w.var99, fmt: (v) => pct(v, 2) },
  { id: "cvar95", header: "CVaR 95", get: (w) => w.cvar95, fmt: (v) => pct(v, 2) },
  { id: "best", header: "Best day", get: (w) => w.bestDay, fmt: (v) => spct(v, 2), signed: true },
  { id: "worst", header: "Worst day", get: (w) => w.worstDay, fmt: (v) => spct(v, 2), signed: true },
  { id: "up", header: "Up days", get: (w) => w.upDays, fmt: (v) => pct(v, 0) },
];

export function mountStat(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  return mountStored(container, ctx, {
    className: "eq-stat",
    noun: "Statistics",
    fundamentals: false,
    bars: true,
    emptyRest: "No daily bars are stored for this listing yet.",
    query: () => ({ dataset: DATASET_STAT_RETURNS, params: {} }),
    draw(buf, el) {
      const { windows, splits } = decodeStats(buf);
      const shown = windows.filter((w) => w.observations > 0);
      if (shown.length === 0) return null;
      const personal = personalUseOf(buf);
      const columns: Column<WindowStat>[] = [
        { id: "window", header: "Window", width: "64px", value: (w) => w.id, render: (w) => span(w.covered ? w.id : `${w.id}*`) },
        { id: "from", header: "From", width: "88px", value: (w) => w.startDate ?? "", render: (w) => span(fmtDate(w.startDate, "date")) },
        ...STAT_COLUMNS.map((c): Column<WindowStat> => ({
          id: c.id,
          header: c.header,
          align: "right",
          value: (w) => c.get(w),
          render: (w) => span(c.fmt(c.get(w))),
          tone: (w) => (c.signed === true ? toneOf(c.get(w)) : "neutral"),
        })),
        { id: "n", header: "Days", align: "right", value: (w) => w.observations },
      ];
      const t = DataTable<WindowStat>({ columns, rows: shown, rowKey: (w) => w.id, size: "xs" });
      el.append(block("Daily returns by window", t.el));
      const lines = [
        "Price returns (dividends not included) from stored raw daily closes known now. Annualised with 252 days; Sharpe and Sortino without a risk-free rate; VaR and CVaR are one-day historical losses. * the stored history is shorter than the window.",
      ];
      if (splits.length > 0) {
        lines.push(`Split-like moves left out (raw prices are not split-adjusted): ${splits.map((s) => `${fmtDate(s.date, "date")} (${splitText(s.ratio)})`).join(", ")}.`);
      }
      el.append(note(lines.join(" ")));
      const max = windows.find((w) => w.id === "MAX");
      const end = max?.endDate ?? null;
      return {
        teardown: () => t.destroy(),
        detail: `${max?.observations ?? 0} daily returns${end === null ? "" : ` to ${end}`}${personal ? ` · ${PERSONAL_USE_LABEL}` : ""}`,
        knownAtMs: end === null ? null : Date.parse(`${end}T23:59:59Z`),
        personalUse: personal,
      };
    },
  });
}
