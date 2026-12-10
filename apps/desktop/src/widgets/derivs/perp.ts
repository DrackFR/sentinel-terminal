// HYPE / PERP, DOM and TAS for perpetuals (SPEC-0021 A5), from the host's `perp.*` datasets (Hyperliquid public
// REST, keyless, rate-limited by the host): HYPE is the contract's detail (mark, funding, open interest, funding
// history, top of book, last trades), DOM the depth ladder, TAS the time and sales tape.
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { fmtCompact, fmtNumber, fmtSigned } from "../../ui/format";
import { KeyValue, type KeyValueRow } from "../../ui/KeyValue";
import { TextInput } from "../../ui/TextInput";
import { h } from "../../ui/types";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST, type MonitorFrame } from "../monitors/shared/panel";
import {
  cumulative,
  decodeBook,
  decodeFunding,
  decodeTrades,
  DS_PERP_BOOK,
  DS_PERP_FUNDING,
  DS_PERP_TRADES,
  queryDataset,
  type BookLevel,
  type FundingPoint,
  type PerpContext,
  type Trade,
} from "./data/datasets";
import { coinOf, hms, liveFreshnessCtx, reasonStatement, toneOfSign, unsettled } from "./shared";

export const VENUE = "hyperliquid";
export const HYPE_POLL_MS = 5_000;
export const DOM_POLL_MS = 2_000;
export const TAS_POLL_MS = 3_000;
const REFRESH_MS = 1_000;
export const VENUE_TAG = "Personal use · venue public data";
const HYPE_BOOK_LEVELS = 10;

/** Price digits from the mark: more for small coins. */
export function pxDigits(v: number | null): number {
  if (v === null) return 2;
  const a = Math.abs(v);
  return a >= 1000 ? 1 : a >= 10 ? 2 : a >= 1 ? 4 : 6;
}

const bps = (v: number | null): string => (v === null ? fmtNumber(null) : `${fmtSigned(v * 10_000, 2)} bp`);
const pct = (v: number | null, dp = 4): string => (v === null ? fmtNumber(null) : `${fmtSigned(v * 100, dp)}%`);

/** One mounted perp panel: a coin input, a frame and a poll over some of the `perp.*` datasets. */
interface PerpPanel {
  readonly frame: MonitorFrame;
  coin(): string;
  destroy(): void;
}

function perpPanel(
  container: HTMLElement,
  ctx: WidgetMountContext,
  opts: { className: string; label: string; name: string; everyMs: number },
  load: (coin: string, nowMs: number) => Promise<PerpContext>,
  onCoin: () => void,
): PerpPanel & { poller: ReturnType<typeof createPoller>; render(ctxState: PerpContext | null, hostError: string | null, hasValues: boolean): void } {
  const frame = createMonitorFrame(container, liveFreshnessCtx(ctx), { className: opts.className, label: opts.label });
  let coin = coinOf(ctx.symbolDisplay ?? ctx.modifier);
  let seq = 0;
  let destroyed = false;
  const input = TextInput({
    value: coin,
    size: "sm",
    label: "Coin",
    onCommit: (v) => {
      const c = coinOf(v, coin);
      if (c === coin) return;
      coin = c;
      onCoin();
      poller.now();
    },
  });
  frame.setToolbar([input.el, h("span", "drv-venue", "Hyperliquid perp")]);
  const poller = createPoller(
    async () => {
      const mine = ++seq;
      const s = await load(coin, Date.now());
      if (destroyed || mine !== seq) return false;
      // The host refreshes perps every few seconds: only a cold or withheld answer shortens the cadence.
      return unsettled(s.state, s.reason, false);
    },
    { everyMs: opts.everyMs, refreshMs: REFRESH_MS, name: opts.name },
  );
  return {
    frame,
    poller,
    coin: () => coin,
    render(s, hostError, hasValues) {
      input.update({ value: coin });
      if (hasValues) frame.showEmpty(null);
      else if (s === null) frame.showEmpty(hostError !== null ? { lead: `${coin} perp data is unavailable.`, rest: HOST_DOWN_REST } : { lead: `Loading ${coin}…`, rest: "" });
      else frame.showEmpty(reasonStatement(s.reason, `${coin} perpetuals`) ?? { lead: `Loading ${coin}…`, rest: "" });
      // Venue public data, labelled personal use as CRYP does (SPEC-0021 A4.4); live, so not "delayed".
      frame.setProvenance({
        demo: false,
        personalUse: false,
        knownAtMs: hasValues ? (s?.bookKnownAtMs ?? s?.tradesKnownAtMs ?? s?.knownAtMs ?? null) : null,
        refreshing: !hasValues && s?.refreshing === true,
        provider: "Hyperliquid",
        ...(hasValues ? { extraTags: [VENUE_TAG] } : {}),
      });
    },
    destroy() {
      destroyed = true;
      poller.stop();
      input.destroy();
      frame.destroy();
    },
  };
}

// --------------------------------------------------------------------------------------------- book table

interface LadderRow {
  readonly level: number;
  readonly bid: BookLevel | null;
  readonly bidCum: number | null;
  readonly ask: BookLevel | null;
  readonly askCum: number | null;
}

/** Bids and asks side by side by level, best first, with cumulative size. */
export function ladder(bids: readonly BookLevel[], asks: readonly BookLevel[], depth: number): LadderRow[] {
  const bc = cumulative(bids);
  const ac = cumulative(asks);
  const n = Math.min(depth, Math.max(bids.length, asks.length));
  return Array.from({ length: n }, (_, i) => ({ level: i + 1, bid: bids[i] ?? null, bidCum: bc[i] ?? null, ask: asks[i] ?? null, askCum: ac[i] ?? null }));
}

function ladderColumns(digits: () => number): Column<LadderRow>[] {
  const text = (f: (r: LadderRow) => string) => (r: LadderRow) => h("span", "", f(r));
  const sz = (v: number | null): string => fmtNumber(v, { dp: v !== null && v < 10 ? 4 : 2 });
  return [
    { id: "bo", header: "Orders", align: "right", width: "minmax(44px, 0.6fr)", value: (r) => r.bid?.orders ?? null },
    { id: "bc", header: "Bid cum", align: "right", width: "minmax(60px, 1fr)", value: (r) => r.bidCum, render: text((r) => sz(r.bidCum)) },
    { id: "bs", header: "Bid size", align: "right", width: "minmax(60px, 1fr)", value: (r) => r.bid?.sz ?? null, render: text((r) => sz(r.bid?.sz ?? null)) },
    { id: "bp", header: "Bid", align: "right", width: "minmax(70px, 1fr)", value: (r) => r.bid?.px ?? null, render: text((r) => fmtNumber(r.bid?.px ?? null, { dp: digits() })), tone: () => "up" },
    { id: "ap", header: "Ask", align: "right", width: "minmax(70px, 1fr)", value: (r) => r.ask?.px ?? null, render: text((r) => fmtNumber(r.ask?.px ?? null, { dp: digits() })), tone: () => "down" },
    { id: "as", header: "Ask size", align: "right", width: "minmax(60px, 1fr)", value: (r) => r.ask?.sz ?? null, render: text((r) => sz(r.ask?.sz ?? null)) },
    { id: "ac", header: "Ask cum", align: "right", width: "minmax(60px, 1fr)", value: (r) => r.askCum, render: text((r) => sz(r.askCum)) },
    { id: "ao", header: "Orders", align: "right", width: "minmax(44px, 0.6fr)", value: (r) => r.ask?.orders ?? null },
  ];
}

/** A trade with a stable row key (prints can repeat time, price and size). */
export type TradeRow = Trade & { readonly key: string };

export function keyedTrades(trades: readonly Trade[]): TradeRow[] {
  const seen = new Map<string, number>();
  return trades.map((t) => {
    const base = `${t.atMs}:${t.px}:${t.sz}:${t.buy ? "b" : "s"}`;
    const n = seen.get(base) ?? 0;
    seen.set(base, n + 1);
    return { ...t, key: `${base}#${n}` };
  });
}

function tradeColumns(digits: () => number): Column<TradeRow>[] {
  const text = (f: (r: TradeRow) => string) => (r: TradeRow) => h("span", "", f(r));
  return [
    { id: "t", header: "Time (UTC)", align: "left", width: "minmax(70px, 1fr)", value: (r) => r.atMs, render: text((r) => hms(r.atMs)) },
    { id: "side", header: "Side", align: "left", width: "minmax(40px, 0.6fr)", value: (r) => (r.buy ? "Buy" : "Sell"), tone: (r) => (r.buy ? "up" : "down") },
    { id: "px", header: "Price", align: "right", width: "minmax(70px, 1fr)", value: (r) => r.px, render: text((r) => fmtNumber(r.px, { dp: digits() })), tone: (r) => (r.buy ? "up" : "down") },
    { id: "sz", header: "Size", align: "right", width: "minmax(60px, 1fr)", value: (r) => r.sz, render: text((r) => fmtNumber(r.sz, { dp: r.sz < 10 ? 4 : 2 })) },
    { id: "notional", header: "Notional $", align: "right", width: "minmax(64px, 1fr)", value: (r) => r.px * r.sz, render: text((r) => fmtCompact(r.px * r.sz)) },
  ];
}

// ------------------------------------------------------------------------------------------------- HYPE

export function contextRows(s: PerpContext): KeyValueRow[] {
  const d = pxDigits(s.mark);
  const chg = s.mark !== null && s.prevDayPx !== null && s.prevDayPx !== 0 ? (s.mark / s.prevDayPx - 1) * 100 : null;
  return [
    { key: "Mark", value: fmtNumber(s.mark, { dp: d }) },
    { key: "Oracle", value: fmtNumber(s.oracle, { dp: d }) },
    { key: "Mid", value: fmtNumber(s.mid, { dp: d }) },
    { key: "24h change", value: chg === null ? fmtNumber(null) : `${fmtSigned(chg, 2)}%`, tone: toneOfSign(chg) },
    { key: "Funding (1h)", value: pct(s.fundingRate), tone: toneOfSign(s.fundingRate) },
    { key: "Funding (8h)", value: pct(s.funding8h), tone: toneOfSign(s.funding8h) },
    { key: "Funding APR", value: pct(s.fundingApr, 2), tone: toneOfSign(s.fundingApr) },
    { key: "Premium", value: bps(s.premium) },
    { key: "Open interest", value: `${fmtCompact(s.openInterestBase)} ${s.coin}` },
    { key: "Open interest $", value: fmtCompact(s.openInterestUsd) },
    { key: "24h volume $", value: fmtCompact(s.dayNotionalVolume) },
  ];
}

export function mountHype(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = ctx.dataHub;
  let state: PerpContext | null = null;
  let bids: BookLevel[] = [];
  let asks: BookLevel[] = [];
  let trades: Trade[] = [];
  let funding: FundingPoint[] = [];
  let hostError: string | null = null;
  let unmounted = false;

  const panel = perpPanel(
    container,
    ctx,
    { className: "drv-hype", label: "Perpetual detail", name: "HYPE", everyMs: HYPE_POLL_MS },
    async (coin, now) => {
      try {
        const params = { venue: VENUE };
        const [b, t, f] = await Promise.all([
          queryDataset(hub, DS_PERP_BOOK, coin, now, params),
          queryDataset(hub, DS_PERP_TRADES, coin, now, params),
          queryDataset(hub, DS_PERP_FUNDING, coin, now, params),
        ]);
        const book = decodeBook(b);
        state = book.context;
        bids = book.bids;
        asks = book.asks;
        trades = decodeTrades(t).trades;
        funding = decodeFunding(f).funding;
        hostError = null;
        return state;
      } catch (err) {
        hostError = hostCode(err);
        throw err;
      } finally {
        render();
      }
    },
    () => {
      state = null;
      bids = [];
      asks = [];
      trades = [];
      funding = [];
      render();
    },
  );
  const digits = (): number => pxDigits(state?.mark ?? null);
  const kv = KeyValue({ groups: [], dense: true });
  const bookTable = DataTable<LadderRow>({ columns: ladderColumns(digits), rows: [], rowKey: (r) => String(r.level), size: "xs" });
  const tradeTable = DataTable<TradeRow>({ columns: tradeColumns(digits), rows: [], rowKey: (r) => r.key, size: "xs" });
  const fundingCols: Column<FundingPoint>[] = [
    { id: "t", header: "Funding time (UTC)", align: "left", width: "minmax(110px, 1.4fr)", value: (r) => r.atMs, render: (r) => h("span", "", new Date(r.atMs).toISOString().slice(0, 16).replace("T", " ")) },
    { id: "rate", header: "Rate (1h)", align: "right", width: "minmax(70px, 1fr)", value: (r) => r.rate, render: (r) => h("span", "", pct(r.rate)), tone: (r) => toneOfSign(r.rate) },
    { id: "apr", header: "APR", align: "right", width: "minmax(60px, 1fr)", value: (r) => r.rate * 24 * 365, render: (r) => h("span", "", pct(r.rate * 24 * 365, 2)) },
    { id: "prem", header: "Premium", align: "right", width: "minmax(60px, 1fr)", value: (r) => r.premium, render: (r) => h("span", "", bps(r.premium)) },
  ];
  const fundingTable = DataTable<FundingPoint>({ columns: fundingCols, rows: [], rowKey: (r) => String(r.atMs), size: "xs" });
  const section = (title: string, el: HTMLElement): HTMLElement => {
    const s = h("section", "drv-section");
    s.append(h("div", "drv-section__title", title), el);
    return s;
  };
  const grid = h("div", "drv-hype__grid");
  grid.append(section("Contract", kv.el), section("Top of book", bookTable.el), section("Funding history", fundingTable.el), section("Last trades", tradeTable.el));
  panel.frame.content.append(grid);

  function render(): void {
    if (unmounted) return;
    const s = state;
    if (s !== null) kv.update({ groups: [{ title: `${s.coin} · Hyperliquid`, rows: contextRows(s) }] });
    bookTable.update({ rows: ladder(bids, asks, HYPE_BOOK_LEVELS) });
    tradeTable.update({ rows: keyedTrades(trades.slice(0, 50)) });
    fundingTable.update({ rows: [...funding].reverse().slice(0, 72) });
    const has = s !== null && (s.mark !== null || bids.length > 0);
    panel.render(s, hostError, has);
    if (has && s !== null) panel.frame.setDetail(`${s.coin}-PERP · funding every 1h · 8h = 8 × hourly, APR = 24 × 365 × hourly`);
  }

  render();
  panel.poller.now();
  return {
    setVisible: (v) => panel.poller.setVisible(v),
    unmount() {
      if (unmounted) return;
      unmounted = true;
      bookTable.destroy();
      tradeTable.destroy();
      fundingTable.destroy();
      kv.destroy();
      panel.destroy();
    },
  };
}

// -------------------------------------------------------------------------------------------------- DOM

export const DOM_DEPTH = 40;

export function mountDom(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = ctx.dataHub;
  let state: PerpContext | null = null;
  let bids: BookLevel[] = [];
  let asks: BookLevel[] = [];
  let hostError: string | null = null;
  let unmounted = false;
  const panel = perpPanel(
    container,
    ctx,
    { className: "drv-dom", label: "Depth of market", name: "DOM", everyMs: DOM_POLL_MS },
    async (coin, now) => {
      try {
        const book = decodeBook(await queryDataset(hub, DS_PERP_BOOK, coin, now, { venue: VENUE }));
        state = book.context;
        bids = book.bids;
        asks = book.asks;
        hostError = null;
        return state;
      } catch (err) {
        hostError = hostCode(err);
        throw err;
      } finally {
        render();
      }
    },
    () => {
      state = null;
      bids = [];
      asks = [];
      render();
    },
  );
  const digits = (): number => pxDigits(state?.mid ?? state?.mark ?? null);
  const host = h("div", "mon-table");
  const table = DataTable<LadderRow>({ columns: ladderColumns(digits), rows: [], rowKey: (r) => String(r.level), size: "xs" });
  host.append(table.el);
  panel.frame.content.append(host);

  function render(): void {
    if (unmounted) return;
    table.update({ rows: ladder(bids, asks, DOM_DEPTH) });
    const has = bids.length > 0 || asks.length > 0;
    panel.render(state, hostError, has);
    const bb = bids[0]?.px ?? null;
    const ba = asks[0]?.px ?? null;
    if (has && bb !== null && ba !== null) {
      const spread = ba - bb;
      const m = (ba + bb) / 2;
      const bidDepth = bids.reduce((a, l) => a + l.sz * l.px, 0);
      const askDepth = asks.reduce((a, l) => a + l.sz * l.px, 0);
      panel.frame.setDetail(`spread ${fmtNumber(spread, { dp: digits() })} (${fmtNumber((spread / m) * 10_000, { dp: 2 })} bp) · depth shown $${fmtCompact(bidDepth)} bid / $${fmtCompact(askDepth)} ask`);
    }
  }

  render();
  panel.poller.now();
  return {
    setVisible: (v) => panel.poller.setVisible(v),
    unmount() {
      if (unmounted) return;
      unmounted = true;
      table.destroy();
      panel.destroy();
    },
  };
}

// -------------------------------------------------------------------------------------------------- TAS

export function mountTas(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = ctx.dataHub;
  let state: PerpContext | null = null;
  let trades: Trade[] = [];
  let hostError: string | null = null;
  let unmounted = false;
  const panel = perpPanel(
    container,
    ctx,
    { className: "drv-tas", label: "Time and sales", name: "TAS", everyMs: TAS_POLL_MS },
    async (coin, now) => {
      try {
        const t = decodeTrades(await queryDataset(hub, DS_PERP_TRADES, coin, now, { venue: VENUE }));
        state = t.context;
        trades = t.trades;
        hostError = null;
        return state;
      } catch (err) {
        hostError = hostCode(err);
        throw err;
      } finally {
        render();
      }
    },
    () => {
      state = null;
      trades = [];
      render();
    },
  );
  const digits = (): number => pxDigits(trades[0]?.px ?? null);
  const host = h("div", "mon-table");
  const table = DataTable<TradeRow>({ columns: tradeColumns(digits), rows: [], rowKey: (r) => r.key, size: "xs" });
  host.append(table.el);
  panel.frame.content.append(host);

  function render(): void {
    if (unmounted) return;
    table.update({ rows: keyedTrades(trades) });
    panel.render(state, hostError, trades.length > 0);
    if (trades.length > 0) {
      const buys = trades.filter((t) => t.buy).reduce((a, t) => a + t.px * t.sz, 0);
      const sells = trades.filter((t) => !t.buy).reduce((a, t) => a + t.px * t.sz, 0);
      panel.frame.setDetail(`${trades.length} prints · buy $${fmtCompact(buys)} / sell $${fmtCompact(sells)} · aggressor side`);
    }
  }

  render();
  panel.poller.now();
  return {
    setVisible: (v) => panel.poller.setVisible(v),
    unmount() {
      if (unmounted) return;
      unmounted = true;
      table.destroy();
      panel.destroy();
    },
  };
}
