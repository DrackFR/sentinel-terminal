// EQS: equity screener over the TradingView scanner universe (personal use, delayed). The host caches the
// whole market scan and filters it in memory, so changing a filter costs no request. Selecting a result
// links it: the panel's group (DES, G, ANR…) follows the chosen listing.
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { fmtCompact, fmtNumber, fmtPct, fmtSigned, toneOf } from "../../ui/format";
import { Select } from "../../ui/Select";
import { parseDecimal, TextInput } from "../../ui/TextInput";
import { isDemoFrozen } from "../core/data/demo-hub";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST, needsPersonalUse, NOT_KNOWN_AS_OF, PERSONAL_USE_LABEL, reasonText } from "../monitors/shared/panel";
import { decodeScreen, queryScreen, unsettled, type ScreenFilters, type ScreenRow } from "./data";
import { DEMO_STATEMENT, PERSONAL_USE_REST } from "./shared";

export const EQS_POLL_MS = 120_000;
export const EQS_REFRESH_POLL_MS = 2_000;

export const DEFAULT_FILTERS: ScreenFilters = {
  market: "US",
  sector: "",
  mcapMinBn: null,
  peMin: null,
  peMax: null,
  divYieldMin: null,
  chgMin: null,
  chgMax: null,
  volumeMinM: null,
  sort: "mcap",
  descending: true,
};

/** Filters per panel, kept across the remount a linked selection causes. */
const kept = new Map<string, { filters: ScreenFilters; selected: string | undefined }>();

/** Columns the host can rank by (others sort the returned rows only). */
const HOST_SORT: Readonly<Record<string, ScreenFilters["sort"]>> = { name: "name", chg: "chg", volume: "volume", mcap: "mcap", pe: "pe", dy: "div_yield", ytd: "perf_ytd" };

export const rowKey = (r: ScreenRow): string => `${r.ticker} ${r.exchange}`;

/** The modifier `BR` / `B3` opens the Brazilian market. */
export function marketOf(modifier: string | undefined): ScreenFilters["market"] {
  const m = (modifier ?? "").toUpperCase();
  return m === "BR" || m === "B3" ? "BR" : "US";
}

export function mountEqs(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const frame = createMonitorFrame(container, ctx, { className: "eq eq-eqs", label: "Equity screener" });
  const saved = kept.get(ctx.panelId);
  let filters: ScreenFilters = saved?.filters ?? { ...DEFAULT_FILTERS, market: marketOf(ctx.modifier) };
  let selected = saved?.selected;
  let sectors: readonly string[] = [];
  let unmounted = false;
  let shown = false;
  const save = (): void => {
    kept.set(ctx.panelId, { filters, selected });
  };

  if (isDemoFrozen()) {
    frame.showEmpty(DEMO_STATEMENT("The equity screener"));
    return { unmount: () => frame.destroy(), setVisible: () => undefined };
  }

  const set = (patch: Partial<ScreenFilters>): void => {
    filters = { ...filters, ...patch };
    save();
    poller.now();
  };
  const marketSel = Select<ScreenFilters["market"]>({
    options: [
      { value: "US", label: "United States" },
      { value: "BR", label: "Brazil (B3)" },
    ],
    value: filters.market,
    label: "Market",
    onChange: (v) => set({ market: v, sector: "" }),
  });
  const sectorOptions = (): { value: string; label: string }[] => [{ value: "", label: "All sectors" }, ...sectors.map((s) => ({ value: s, label: s }))];
  const sectorSel = Select<string>({ options: sectorOptions(), value: filters.sector, label: "Sector", onChange: (v) => set({ sector: v }) });
  const numInput = (label: string, unit: string, get: () => number | null, put: (v: number | null) => Partial<ScreenFilters>): ReturnType<typeof TextInput> =>
    TextInput({
      value: get() === null ? "" : String(get()),
      placeholder: label,
      label,
      unit,
      size: "sm",
      kind: "number",
      onCommit: (text) => {
        const v = text.trim() === "" ? null : (parseDecimal(text) ?? null);
        set(put(v));
      },
    });
  const inputs = [
    numInput("Mkt cap ≥", "B$", () => filters.mcapMinBn, (v) => ({ mcapMinBn: v })),
    numInput("P/E ≥", "", () => filters.peMin, (v) => ({ peMin: v })),
    numInput("P/E ≤", "", () => filters.peMax, (v) => ({ peMax: v })),
    numInput("Yield ≥", "%", () => filters.divYieldMin, (v) => ({ divYieldMin: v })),
    numInput("Chg ≥", "%", () => filters.chgMin, (v) => ({ chgMin: v })),
    numInput("Chg ≤", "%", () => filters.chgMax, (v) => ({ chgMax: v })),
    numInput("Volume ≥", "M", () => filters.volumeMinM, (v) => ({ volumeMinM: v })),
  ];
  frame.setToolbar([marketSel.el, sectorSel.el, ...inputs.map((i) => i.el)]);

  const price = (r: ScreenRow): string => (r.last === null ? fmtNumber(null) : `${fmtNumber(r.last, { dp: Math.abs(r.last) < 10 ? 3 : 2 })}`);
  const columns: Column<ScreenRow>[] = [
    { id: "ticker", header: "Ticker", width: "72px", value: (r) => r.ticker },
    { id: "name", header: "Name", value: (r) => r.name },
    { id: "sector", header: "Sector", value: (r) => r.sector },
    { id: "last", header: "Last", align: "right", value: (r) => r.last, render: (r) => span(`${price(r)}${r.currency !== null ? ` ${r.currency}` : ""}`) },
    { id: "chg", header: "Chg %", align: "right", value: (r) => r.chgPct, render: (r) => span(r.chgPct === null ? fmtPct(null) : `${fmtSigned(r.chgPct)}%`), tone: (r) => toneOf(r.chgPct) },
    { id: "volume", header: "Volume", align: "right", value: (r) => r.volume, render: (r) => span(fmtCompact(r.volume)) },
    { id: "mcap", header: "Mkt cap $", align: "right", value: (r) => r.mcapUsd, render: (r) => span(fmtCompact(r.mcapUsd)) },
    { id: "pe", header: "P/E", align: "right", value: (r) => r.pe, render: (r) => span(fmtNumber(r.pe, { dp: 1 })) },
    { id: "dy", header: "Yield", align: "right", value: (r) => r.divYieldPct, render: (r) => span(fmtPct(r.divYieldPct)) },
    { id: "ytd", header: "YTD", align: "right", value: (r) => r.perfYtdPct, render: (r) => span(r.perfYtdPct === null ? fmtPct(null) : `${fmtSigned(r.perfYtdPct, 1)}%`), tone: (r) => toneOf(r.perfYtdPct) },
  ];
  const sortColumn = Object.entries(HOST_SORT).find(([, s]) => s === filters.sort)?.[0] ?? "mcap";
  let rows: ScreenRow[] = [];
  const table = DataTable<ScreenRow>({
    columns,
    rows,
    rowKey,
    size: "xs",
    sort: { columnId: sortColumn, dir: filters.descending ? "desc" : "asc" },
    ...(selected !== undefined ? { selectedKey: selected } : {}),
    onSort: (s) => {
      const host = HOST_SORT[s.columnId];
      if (host === undefined) return;
      set({ sort: host, descending: s.dir === "desc" });
    },
    onSelect: (key) => void link(key, false),
    onActivate: (key) => void link(key, true),
  });
  frame.content.append(table.el);

  /** Links the chosen listing to the panel's group; activation also opens DES when the shell offers it. */
  async function link(key: string, open: boolean): Promise<void> {
    selected = key;
    save();
    const r = rows.find((x) => rowKey(x) === key);
    const resolve = ctx.resolveIdentity;
    if (r === undefined) return;
    if (open) ctx.openFunction?.("DES");
    if (resolve === undefined) {
      frame.setDetail(`${key}: linking needs the live host`);
      return;
    }
    try {
      const id = await resolve({ symbol: r.ticker, exchange: r.exchange, assetClass: "EQ" });
      if (unmounted) return;
      if (id === undefined) {
        frame.setDetail(`${key}: no identity found to link`);
        return;
      }
      ctx.onNavigateSymbol(id.figi, id.symbolDisplay);
    } catch {
      if (!unmounted) frame.setDetail(`${key}: identity lookup failed`);
    }
  }

  const run = async (): Promise<boolean> => {
    let buf: ArrayBuffer;
    try {
      buf = await queryScreen(ctx.dataHub, filters, Date.now());
    } catch (err) {
      if (unmounted) return false;
      if (!shown) frame.showEmpty({ lead: "The equity screener is unavailable.", rest: `${HOST_DOWN_REST} (${hostCode(err)})` });
      throw err;
    }
    if (unmounted) return false;
    const { status, rows: got } = decodeScreen(buf);
    if (status.sectors.length > 0 && status.sectors.join("|") !== sectors.join("|")) {
      sectors = status.sectors;
      sectorSel.update({ options: sectorOptions(), value: filters.sector });
    }
    if (needsPersonalUse(status.reason)) {
      shown = false;
      frame.showEmpty({ lead: "The equity screener needs personal-use sources.", rest: PERSONAL_USE_REST });
      frame.setProvenance({ demo: false, personalUse: false, knownAtMs: null, refreshing: false });
      return false;
    }
    if (status.reason !== null && status.reason !== NOT_KNOWN_AS_OF && got.length === 0 && !unsettled(status)) {
      shown = false;
      frame.showEmpty({ lead: "The equity screener is unavailable.", rest: `The source answered: ${reasonText(status.reason)}. The panel asks again on its own.` });
      frame.setProvenance({ demo: false, personalUse: status.personalUse, knownAtMs: null, refreshing: false });
      return false;
    }
    if (got.length === 0 && (unsettled(status) || status.reason === NOT_KNOWN_AS_OF)) {
      if (!shown) frame.showEmpty({ lead: "Scanning the market…", rest: "Fetching the listing universe from the source." });
      frame.setProvenance({ demo: false, personalUse: status.personalUse, knownAtMs: null, refreshing: true });
      return true;
    }
    rows = got;
    table.update({ rows });
    shown = true;
    frame.showEmpty(got.length === 0 ? { lead: "No listing matches these filters.", rest: "Widen a bound or pick another sector." } : null);
    const total = status.total ?? got.length;
    frame.setDetail(`${got.length.toLocaleString("en-US")} shown of ${total.toLocaleString("en-US")} matches${status.personalUse ? ` · ${PERSONAL_USE_LABEL}, delayed` : ""} · select a row to link it`);
    frame.setProvenance({ demo: false, personalUse: status.personalUse, knownAtMs: status.knownAtMs, refreshing: status.refreshing });
    return unsettled(status);
  };

  frame.showEmpty({ lead: "Scanning the market…", rest: "Fetching the listing universe from the source." });
  const poller = createPoller(run, { everyMs: EQS_POLL_MS, refreshMs: EQS_REFRESH_POLL_MS, name: "eqs" });
  poller.now();
  return {
    setVisible(v) {
      poller.setVisible(v);
    },
    unmount() {
      unmounted = true;
      poller.stop();
      table.destroy();
      for (const c of [marketSel, sectorSel, ...inputs]) c.destroy();
      frame.destroy();
    },
  };
}

function span(s: string): HTMLElement {
  const el = document.createElement("span");
  el.textContent = s;
  return el;
}
