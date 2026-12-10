// IPO, HALT and TREND (SPEC-0021 A7): one table each, from the host's `ipo.calendar` (Nasdaq.com calendar,
// personal use), `halt.list` (the official Nasdaq Trader halts RSS, keyless) and `trend.list` (Yahoo trending
// tickers, personal use). Every value comes from the host (S4); missing values show "—".
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { fmtCompact, fmtDate, fmtNumber, fmtSigned } from "../../ui/format";
import { Segmented } from "../../ui/Segmented";
import { h } from "../../ui/types";
import { liveFreshnessCtx, reasonStatement, toneOfSign } from "../derivs/shared";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST } from "../monitors/shared/panel";
import {
  decodeHalts,
  decodeIpos,
  decodeTrending,
  DS_HALTS,
  DS_IPO,
  DS_TREND,
  haltReasonText,
  IPO_STATUSES,
  queryAt,
  type Events,
  type HaltRow,
  type IpoRow,
  type TrendRow,
} from "./data";

export const IPO_POLL_MS = 600_000;
export const HALT_POLL_MS = 60_000;
export const TREND_POLL_MS = 300_000;
const REFRESH_MS = 2_000;

const isoOf = (ms: number | null): string | null => (ms === null ? null : new Date(ms).toISOString());
const timeOf = (ms: number | null): string => fmtDate(isoOf(ms), "datetime");

interface ListSpec<R> {
  readonly className: string;
  readonly label: string;
  readonly what: string;
  readonly dataset: string;
  readonly everyMs: number;
  readonly live: boolean;
  readonly provider: string;
  decode(buffer: ArrayBuffer): Events<R>;
  columns(): Column<R>[];
  rowKey(r: R, i: number): string;
  /** Rows shown under the current filter (default: all). */
  filter?(rows: readonly R[]): readonly R[];
  toolbar?(rerender: () => void): { els: HTMLElement[]; destroy(): void };
  groupBy?(r: R): string;
  detail(rows: readonly R[], all: readonly R[]): string;
}

function mountList<R>(spec: ListSpec<R>) {
  return function mount(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
    const hub = ctx.dataHub;
    const frame = createMonitorFrame(container, spec.live ? liveFreshnessCtx(ctx) : ctx, { className: `evt-list ${spec.className}`, label: spec.label });
    let snap: Events<R> | null = null;
    let hostError: string | null = null;
    let unmounted = false;
    let seq = 0;
    const keyed = new Map<R, string>();
    const table = DataTable<R>({ columns: spec.columns(), rows: [], rowKey: (r) => keyed.get(r) ?? "", size: "xs", ...(spec.groupBy !== undefined ? { groupBy: spec.groupBy } : {}) });
    const host = h("div", "mon-table");
    host.append(table.el);
    frame.content.append(host);
    const bar = spec.toolbar?.(() => render());
    if (bar !== undefined) frame.setToolbar(bar.els);

    function render(): void {
      if (unmounted) return;
      const all = snap?.rows ?? [];
      const rows = spec.filter?.(all) ?? all;
      keyed.clear();
      rows.forEach((r, i) => keyed.set(r, spec.rowKey(r, i)));
      table.update({ rows });
      if (snap === null) frame.showEmpty(hostError !== null ? { lead: `${spec.label} is unavailable.`, rest: HOST_DOWN_REST } : { lead: `Loading ${spec.what}…`, rest: "" });
      else if (all.length === 0 && snap.state !== "live") frame.showEmpty(reasonStatement(snap.reason, spec.what) ?? { lead: `Loading ${spec.what}…`, rest: "" });
      else if (rows.length === 0) frame.showEmpty({ lead: `No ${spec.what} right now.`, rest: "The source answered with an empty list." });
      else frame.showEmpty(null);
      frame.setProvenance({
        demo: false,
        personalUse: snap?.personalUse === true && all.length > 0,
        knownAtMs: snap?.state === "live" ? snap.knownAtMs : null,
        refreshing: snap?.refreshing === true,
        provider: spec.provider,
        ...(snap?.personalUse === false && snap.state === "live" ? { extraTags: [spec.provider] } : {}),
      });
      frame.setDetail(snap === null || all.length === 0 ? "" : spec.detail(rows, all));
    }

    const poller = createPoller(
      async () => {
        const mine = ++seq;
        try {
          const buf = await queryAt(hub, spec.dataset, "*", Date.now());
          if (unmounted || mine !== seq) return false;
          snap = spec.decode(buf);
          hostError = null;
        } catch (err) {
          if (mine === seq) hostError = hostCode(err);
          throw err;
        } finally {
          if (mine === seq) render();
        }
        return snap !== null && (snap.refreshing || snap.state === "pending" || snap.reason === "NOT_KNOWN_AS_OF");
      },
      { everyMs: spec.everyMs, refreshMs: REFRESH_MS, name: spec.className },
    );
    render();
    poller.now();
    return {
      setVisible: (v) => poller.setVisible(v),
      unmount() {
        if (unmounted) return;
        unmounted = true;
        poller.stop();
        bar?.destroy();
        table.destroy();
        frame.destroy();
      },
    };
  };
}

const text = <R>(f: (r: R) => string) => (r: R) => h("span", "", f(r));

// ---------------------------------------------------------------------------------------------- IPO

export const mountIpo = (container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } => {
  let status = "upcoming";
  return mountList<IpoRow>({
    className: "evt-ipo",
    label: "IPO calendar",
    what: "IPOs",
    dataset: DS_IPO,
    everyMs: IPO_POLL_MS,
    live: false,
    provider: "Nasdaq.com",
    decode: decodeIpos,
    rowKey: (r, i) => `${r.status}:${r.symbol ?? ""}:${r.company}:${i}`,
    filter: (rows) => rows.filter((r) => r.status === status).sort((a, b) => (a.date ?? "").localeCompare(b.date ?? "") * (status === "upcoming" ? 1 : -1)),
    toolbar: (rerender) => {
      const seg = Segmented({
        items: IPO_STATUSES.map((s) => ({ id: s.id, label: s.label })),
        activeId: status,
        size: "sm",
        onSelect: (id) => {
          status = id;
          seg.update({ activeId: id });
          rerender();
        },
      });
      return { els: [seg.el], destroy: () => seg.destroy() };
    },
    columns: () => [
      { id: "date", header: "Date", align: "left", width: "minmax(84px, 0.9fr)", value: (r) => r.date },
      { id: "symbol", header: "Symbol", align: "left", width: "minmax(62px, 0.7fr)", value: (r) => r.symbol },
      { id: "company", header: "Company", align: "left", width: "minmax(160px, 3fr)", value: (r) => r.company },
      { id: "exchange", header: "Exchange", align: "left", width: "minmax(80px, 1fr)", value: (r) => r.exchange },
      { id: "price", header: "Price", align: "right", width: "minmax(60px, 0.8fr)", value: (r) => r.price ?? r.priceRange, render: text((r: IpoRow) => (r.price !== null ? fmtNumber(r.price, { dp: 2 }) : (r.priceRange ?? fmtNumber(null)))) },
      { id: "shares", header: "Shares", align: "right", width: "minmax(62px, 0.8fr)", value: (r) => r.shares, render: text((r: IpoRow) => fmtCompact(r.shares)) },
      { id: "amount", header: "Amount ($)", align: "right", width: "minmax(70px, 0.9fr)", value: (r) => r.amount, render: text((r: IpoRow) => fmtCompact(r.amount)) },
    ],
    detail: (rows, all) => `${rows.length} ${IPO_STATUSES.find((s) => s.id === status)?.label.toLowerCase() ?? status} of ${all.length} deals · US listings, this month and next`,
  })(container, ctx);
};

// ---------------------------------------------------------------------------------------------- HALT

export const mountHalt = mountList<HaltRow>({
  className: "evt-halt",
  label: "Trading halts",
  what: "trading halts",
  dataset: DS_HALTS,
  everyMs: HALT_POLL_MS,
  live: true,
  provider: "Nasdaq Trader",
  decode: decodeHalts,
  rowKey: (r, i) => `${r.symbol}:${r.haltedMs ?? 0}:${i}`,
  columns: () => [
    { id: "halted", header: "Halted (UTC)", align: "left", width: "minmax(124px, 1.2fr)", value: (r) => r.haltedMs, render: text((r: HaltRow) => timeOf(r.haltedMs)) },
    { id: "symbol", header: "Symbol", align: "left", width: "minmax(62px, 0.7fr)", value: (r) => r.symbol },
    { id: "name", header: "Name", align: "left", width: "minmax(140px, 2.4fr)", value: (r) => r.name },
    { id: "market", header: "Market", align: "left", width: "minmax(64px, 0.8fr)", value: (r) => r.market },
    { id: "reason", header: "Reason", align: "left", width: "minmax(140px, 1.8fr)", value: (r) => r.reason, render: text((r: HaltRow) => haltReasonText(r.reason)) },
    { id: "quote", header: "Quotes resume", align: "left", width: "minmax(124px, 1.2fr)", value: (r) => r.resumeQuoteMs, render: text((r: HaltRow) => timeOf(r.resumeQuoteMs)) },
    { id: "trade", header: "Trading resumes", align: "left", width: "minmax(124px, 1.2fr)", value: (r) => r.resumedMs, render: text((r: HaltRow) => timeOf(r.resumedMs)) },
  ],
  detail: (rows) => {
    const now = Date.now();
    const open = rows.filter((r) => r.resumedMs === null || r.resumedMs > now).length;
    return `${rows.length} halts in the feed · ${open} not yet resumed · official Nasdaq Trader feed`;
  },
});

// ---------------------------------------------------------------------------------------------- TREND

export const mountTrend = mountList<TrendRow>({
  className: "evt-trend",
  label: "Trending tickers",
  what: "trending tickers",
  dataset: DS_TREND,
  everyMs: TREND_POLL_MS,
  live: false,
  provider: "Yahoo",
  decode: decodeTrending,
  rowKey: (r) => r.symbol,
  columns: () => [
    { id: "rank", header: "#", align: "right", width: "minmax(32px, 0.3fr)", value: (r) => r.rank },
    { id: "symbol", header: "Symbol", align: "left", width: "minmax(70px, 0.8fr)", value: (r) => r.symbol },
    { id: "name", header: "Name", align: "left", width: "minmax(150px, 2.6fr)", value: (r) => r.name },
    { id: "price", header: "Price", align: "right", width: "minmax(66px, 0.9fr)", value: (r) => r.price, render: text((r: TrendRow) => fmtNumber(r.price, { dp: 2 })) },
    { id: "chg", header: "Chg %", align: "right", width: "minmax(60px, 0.8fr)", value: (r) => r.changePct, render: text((r: TrendRow) => fmtSigned(r.changePct === null ? null : r.changePct * 100, 2)), tone: (r) => toneOfSign(r.changePct) },
    { id: "volume", header: "Volume", align: "right", width: "minmax(64px, 0.8fr)", value: (r) => r.volume, render: text((r: TrendRow) => fmtCompact(r.volume)) },
    { id: "cap", header: "Mkt cap", align: "right", width: "minmax(64px, 0.8fr)", value: (r) => r.marketCap, render: text((r: TrendRow) => fmtCompact(r.marketCap)) },
    { id: "ccy", header: "Ccy", align: "left", width: "minmax(40px, 0.4fr)", value: (r) => r.currency },
  ],
  detail: (rows) => `${rows.length} most-searched US tickers on Yahoo Finance, by rank`,
});
