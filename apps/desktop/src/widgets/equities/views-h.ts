// Equities batch H views on host-served `eq.*` datasets: EM (earnings model: reported quarters and years
// next to today's consensus), EVT (corporate events: the source's dated events plus the issuer's stored
// filings) and GICS (sector classification). GICS is not licensed: the tree is the TradingView screener's
// own sector/industry taxonomy (personal use), labelled as such everywhere it shows.
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { DASH, fmtCompact, fmtDate, fmtNumber, fmtPct, fmtSigned, toneOf } from "../../ui/format";
import { Select } from "../../ui/Select";
import { isDemoFrozen } from "../core/data/demo-hub";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST, needsPersonalUse, NOT_KNOWN_AS_OF, PERSONAL_USE_LABEL, reasonText } from "../monitors/shared/panel";
import {
  DATASET_EVENTS,
  DATASET_MODEL,
  decodeEvents,
  decodeModel,
  decodeSectors,
  isB3,
  listingOf,
  querySectors,
  unsettled,
  type CorpEvent,
  type ModelRow,
  type SectorGroup,
} from "./data";
import { block, DEMO_STATEMENT, mountSection, PERSONAL_USE_REST } from "./shared";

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
const fracSigned = (v: number | null, dp = 1): string => (v === null ? fmtPct(null) : `${fmtSigned(v * 100, dp)}%`);

// ---- EM --------------------------------------------------------------------------------------------------

/** One line of the earnings model matrix: a label and how to read it from a period column. */
export interface ModelLine {
  readonly id: string;
  readonly label: string;
  readonly get: (r: ModelRow) => number | null;
  readonly fmt: (v: number | null) => string;
  readonly signed?: boolean;
}

const eps = (v: number | null): string => fmtNumber(v, { dp: 2 });
export const MODEL_LINES: readonly ModelLine[] = [
  { id: "eps", label: "EPS (reported)", get: (r) => r.epsActual, fmt: eps },
  { id: "eps_est", label: "EPS consensus", get: (r) => r.epsEstimate, fmt: eps },
  { id: "eps_low", label: "  low", get: (r) => r.epsLow, fmt: eps },
  { id: "eps_high", label: "  high", get: (r) => r.epsHigh, fmt: eps },
  { id: "surprise", label: "Surprise", get: (r) => r.surprisePct, fmt: (v) => fracSigned(v), signed: true },
  { id: "eps_30d", label: "EPS consensus 30 days ago", get: (r) => r.eps30dAgo, fmt: eps },
  { id: "eps_g", label: "EPS growth (consensus)", get: (r) => r.epsGrowth, fmt: (v) => fracSigned(v), signed: true },
  { id: "rev", label: "Revenue (reported)", get: (r) => r.revenueActual, fmt: fmtCompact },
  { id: "rev_est", label: "Revenue consensus", get: (r) => r.revenueEstimate, fmt: fmtCompact },
  { id: "rev_low", label: "  low", get: (r) => r.revenueLow, fmt: fmtCompact },
  { id: "rev_high", label: "  high", get: (r) => r.revenueHigh, fmt: fmtCompact },
  { id: "rev_g", label: "Revenue growth (consensus)", get: (r) => r.revenueGrowth, fmt: (v) => fracSigned(v), signed: true },
  { id: "earn", label: "Net income (reported)", get: (r) => r.earningsActual, fmt: fmtCompact },
  { id: "analysts", label: "Analysts", get: (r) => r.analysts, fmt: (v) => (v === null ? DASH : String(v)) },
];

/** Column header: `Q3 2026` for a reported period, `Q4 2026E` for an estimate. */
export const modelHeader = (r: ModelRow): string => (r.status === "estimate" ? `${r.period}E` : r.period);

function modelTable(rows: readonly ModelRow[]): ReturnType<typeof DataTable<ModelLine>> {
  const lines = MODEL_LINES.filter((l) => rows.some((r) => l.get(r) !== null));
  const columns: Column<ModelLine>[] = [
    { id: "line", header: "", width: "minmax(150px, 1.6fr)", value: (l) => l.label },
    ...rows.map((r, i): Column<ModelLine> => ({
      id: `p${i}`,
      header: modelHeader(r),
      align: "right",
      value: (l) => l.get(r),
      render: (l) => span(l.fmt(l.get(r)), r.status === "estimate" ? "eq-est" : ""),
      tone: (l) => (l.signed === true ? toneOf(l.get(r)) : "neutral"),
    })),
  ];
  const t = DataTable<ModelLine>({ columns, rows: lines, rowKey: (l) => l.id, size: "xs" });
  // The model keeps its line order: header clicks never sort.
  t.el.addEventListener("click", (ev) => {
    if ((ev.target as HTMLElement).closest(".ui-table__head") !== null) ev.stopPropagation();
  }, true);
  return t;
}

export function mountEm(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  return mountSection(container, ctx, {
    className: "eq-em",
    noun: "Earnings model",
    dataset: DATASET_MODEL,
    decode: decodeModel,
    hasData: (d) => d.model.length > 0,
    detail: (d) => {
      const n = d.model.find((r) => r.status === "estimate")?.analysts;
      return n == null ? "" : `${n} analysts`;
    },
    render(d, el) {
      const quarters = d.model.filter((r) => r.kind === "quarter");
      const years = d.model.filter((r) => r.kind === "year");
      const tables: { destroy(): void }[] = [];
      if (quarters.length > 0) {
        const t = modelTable(quarters);
        tables.push(t);
        el.append(block("Quarters", t.el));
      }
      if (years.length > 0) {
        const t = modelTable(years);
        tables.push(t);
        el.append(block("Fiscal years", t.el));
      }
      el.append(
        note(
          "Reported periods carry the consensus the source recorded before each report; columns marked E are today's consensus. Amounts in the reporting currency; — where the source has no value.",
        ),
      );
      return () => {
        for (const t of tables) t.destroy();
      };
    },
  });
}

// ---- EVT -------------------------------------------------------------------------------------------------

const KIND_LABEL: Readonly<Record<string, string>> = {
  earnings: "Earnings",
  ex_dividend: "Ex-dividend",
  dividend_pay: "Payment",
  dividend: "Dividend",
  split: "Split",
  filing: "Filing",
};

/** The source a row came from, in plain words. */
export function eventSource(e: CorpEvent): string {
  if (e.source === "sec_edgar") return "SEC EDGAR";
  if (e.source === "cvm_dados_abertos") return "CVM";
  if (e.source === "yahoo") return PERSONAL_USE_LABEL;
  return e.source ?? DASH;
}

/** `true` for a date after today (UTC): an upcoming event. */
export const isUpcoming = (e: CorpEvent, nowMs: number): boolean => e.date > new Date(nowMs).toISOString().slice(0, 10);

export function mountEvt(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  return mountSection(container, ctx, {
    className: "eq-evt",
    noun: "Corporate events",
    dataset: DATASET_EVENTS,
    decode: decodeEvents,
    hasData: (d) => d.events.length > 0,
    detail: (d) => `${d.events.length} events · ${d.filings} filings`,
    render(d, el, listing) {
      const now = Date.now();
      const value = (e: CorpEvent): string => {
        if (e.value === null) return DASH;
        if (e.kind === "split") return `×${fmtNumber(e.value, { dp: 4 }).replace(/\.?0+$/, "")}`;
        if (e.kind === "earnings") return `EPS est. ${fmtNumber(e.value, { dp: 2 })}`;
        return fmtNumber(e.value, { dp: 4 }).replace(/(\.\d\d)0+$/, "$1");
      };
      const columns: Column<CorpEvent>[] = [
        { id: "date", header: "Date", width: "96px", value: (e) => e.date, render: (e) => span(e.endDate === null ? fmtDate(e.date, "date") : `${fmtDate(e.date, "date")} – ${fmtDate(e.endDate, "date")}`, isUpcoming(e, now) ? "eq-upcoming" : "") },
        { id: "kind", header: "Type", width: "84px", value: (e) => KIND_LABEL[e.kind] ?? e.kind },
        { id: "title", header: "Event", value: (e) => (e.estimated && !/estimated/i.test(e.title) ? `${e.title} (estimated)` : e.title) },
        { id: "value", header: "Value", align: "right", value: (e) => e.value, render: (e) => span(value(e)) },
        { id: "source", header: "Source", width: "96px", value: (e) => eventSource(e) },
        { id: "detail", header: "Detail", value: (e) => e.detail ?? "" },
      ];
      const upcoming = d.events.filter((e) => isUpcoming(e, now)).reverse();
      const past = d.events.filter((e) => !isUpcoming(e, now));
      const tables: { destroy(): void }[] = [];
      if (upcoming.length > 0) {
        const t = DataTable<CorpEvent>({ columns, rows: upcoming, rowKey: (e) => `${e.kind}|${e.date}|${e.title}`, size: "xs" });
        tables.push(t);
        el.append(block("Upcoming", t.el));
      }
      const t = DataTable<CorpEvent>({ columns, rows: past, rowKey: (e) => `${e.kind}|${e.date}|${e.title}`, size: "xs" });
      tables.push(t);
      el.append(block(`History (${past.length})`, t.el));
      const hostRows = d.events.some((e) => e.source === "yahoo");
      const parts = [
        isB3(listing) ? "Filings: CVM (DFP/ITR), dated when they became public." : "Filings: SEC EDGAR, dated by acceptance time.",
        hostRows ? "Earnings dates, dividends and splits: Yahoo (personal use, as traded)." : "Earnings dates, dividends and splits need personal-use sources.",
        "Shareholder meetings are not available (no free source is stored).",
      ];
      el.append(note(parts.join(" ")));
      return () => {
        for (const x of tables) x.destroy();
      };
    },
  });
}

// ---- GICS ------------------------------------------------------------------------------------------------

export const GICS_POLL_MS = 600_000;
export const GICS_REFRESH_POLL_MS = 2_000;
export const TAXONOMY_LABEL = "Screener taxonomy (TradingView), not GICS";

/** Row key of a group: `Sector` or `Sector / Industry`. */
export const groupKey = (g: SectorGroup): string => (g.industry === null ? g.sector : `${g.sector} / ${g.industry}`);

/** The groups to show: every sector, and the industries of the open sectors. */
export function visibleGroups(groups: readonly SectorGroup[], open: ReadonlySet<string>): SectorGroup[] {
  return groups.filter((g) => g.industry === null || open.has(g.sector));
}

export function mountGics(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  const frame = createMonitorFrame(container, ctx, { className: "eq eq-gics", label: "Sector classification" });
  if (isDemoFrozen()) {
    frame.showEmpty(DEMO_STATEMENT("Sector classification"));
    return { unmount: () => frame.destroy(), setVisible: () => undefined };
  }
  const linked = ctx.canonicalFigi !== undefined && ctx.canonicalFigi !== "" ? listingOf(ctx.symbolDisplay) : null;
  const mod = (ctx.modifier ?? "").toUpperCase();
  let market: "US" | "BR" = mod === "BR" || mod === "B3" || (linked !== null && isB3(linked)) ? "BR" : "US";
  const focus = linked?.ticker ?? null;
  const open = new Set<string>();
  let groups: SectorGroup[] = [];
  let focusSector: string | null = null;
  let focusKey: string | undefined;
  let unmounted = false;
  let shown = false;

  const marketSel = Select<"US" | "BR">({
    options: [
      { value: "US", label: "United States" },
      { value: "BR", label: "Brazil (B3)" },
    ],
    value: market,
    label: "Market",
    onChange: (v) => {
      market = v;
      open.clear();
      shown = false;
      poller.now();
    },
  });
  const caption = span(TAXONOMY_LABEL, "eq-note");
  frame.setToolbar([marketSel.el, caption]);

  const columns: Column<SectorGroup>[] = [
    {
      id: "name",
      header: "Sector / industry",
      width: "minmax(180px, 2fr)",
      value: (g) => g.industry ?? g.sector,
      render: (g) => (g.industry === null ? span(`${open.has(g.sector) ? "▾" : "▸"} ${g.sector}`, "eq-sector") : span(g.industry, "eq-industry")),
    },
    { id: "n", header: "Stocks", align: "right", value: (g) => g.members },
    { id: "mcap", header: "Mkt cap $", align: "right", value: (g) => g.mcapUsd, render: (g) => span(fmtCompact(g.mcapUsd)) },
    { id: "chg", header: "Chg %", align: "right", value: (g) => g.chgPct, render: (g) => span(g.chgPct === null ? fmtPct(null) : `${fmtSigned(g.chgPct)}%`), tone: (g) => toneOf(g.chgPct) },
    { id: "ytd", header: "YTD", align: "right", value: (g) => g.perfYtdPct, render: (g) => span(g.perfYtdPct === null ? fmtPct(null) : `${fmtSigned(g.perfYtdPct, 1)}%`), tone: (g) => toneOf(g.perfYtdPct) },
    { id: "pe", header: "P/E (median)", align: "right", value: (g) => g.peMedian, render: (g) => span(fmtNumber(g.peMedian, { dp: 1 })) },
    { id: "leaders", header: "Largest", value: (g) => g.leaders },
  ];
  const table = DataTable<SectorGroup>({
    columns,
    rows: [],
    rowKey: groupKey,
    size: "xs",
    onSelect: (key) => {
      const g = groups.find((x) => groupKey(x) === key);
      if (g === undefined || g.industry !== null) return;
      if (open.has(g.sector)) open.delete(g.sector);
      else open.add(g.sector);
      draw();
    },
  });
  frame.content.append(table.el);

  function draw(): void {
    table.update({ rows: visibleGroups(groups, open), ...(focusKey !== undefined ? { selectedKey: focusKey } : {}) });
  }

  const run = async (): Promise<boolean> => {
    let buf: ArrayBuffer;
    try {
      buf = await querySectors(ctx.dataHub, market, focus, Date.now());
    } catch (err) {
      if (unmounted) return false;
      if (!shown) frame.showEmpty({ lead: "Sector classification is unavailable.", rest: `${HOST_DOWN_REST} (${hostCode(err)})` });
      throw err;
    }
    if (unmounted) return false;
    const tree = decodeSectors(buf);
    const st = tree.status;
    if (needsPersonalUse(st.reason)) {
      shown = false;
      frame.showEmpty({ lead: "Sector classification needs personal-use sources.", rest: PERSONAL_USE_REST });
      frame.setProvenance({ demo: false, personalUse: false, knownAtMs: null, refreshing: false });
      return false;
    }
    if (tree.groups.length === 0) {
      if (unsettled(st) || st.reason === NOT_KNOWN_AS_OF) {
        if (!shown) frame.showEmpty({ lead: "Scanning the market…", rest: "Fetching the listing universe from the source." });
        frame.setProvenance({ demo: false, personalUse: st.personalUse, knownAtMs: null, refreshing: true });
        return true;
      }
      shown = false;
      frame.showEmpty({ lead: "Sector classification is unavailable.", rest: st.reason === null ? "The source returned no sectors." : `The source answered: ${reasonText(st.reason)}.` });
      frame.setProvenance({ demo: false, personalUse: st.personalUse, knownAtMs: null, refreshing: false });
      return false;
    }
    groups = tree.groups;
    if (tree.focusSector !== null && tree.focusSector !== focusSector) {
      focusSector = tree.focusSector;
      open.add(tree.focusSector);
    }
    focusKey = tree.focusSector === null ? undefined : tree.focusIndustry === null ? tree.focusSector : `${tree.focusSector} / ${tree.focusIndustry}`;
    draw();
    shown = true;
    frame.showEmpty(null);
    const sectors = groups.filter((g) => g.industry === null).length;
    const where = focus === null ? "" : tree.focusSector === null ? ` · ${focus} not in this universe` : ` · ${focus}: ${tree.focusSector}${tree.focusIndustry === null ? "" : ` / ${tree.focusIndustry}`}`;
    frame.setDetail(`${sectors} sectors${where} · ${TAXONOMY_LABEL} · ${PERSONAL_USE_LABEL}, delayed`);
    frame.setProvenance({ demo: false, personalUse: st.personalUse, knownAtMs: st.knownAtMs, refreshing: st.refreshing });
    return unsettled(st);
  };

  frame.showEmpty({ lead: "Scanning the market…", rest: "Fetching the listing universe from the source." });
  const poller = createPoller(run, { everyMs: GICS_POLL_MS, refreshMs: GICS_REFRESH_POLL_MS, name: "gics" });
  poller.now();
  return {
    setVisible(v) {
      poller.setVisible(v);
    },
    unmount() {
      unmounted = true;
      poller.stop();
      table.destroy();
      marketSel.destroy();
      frame.destroy();
    },
  };
}
