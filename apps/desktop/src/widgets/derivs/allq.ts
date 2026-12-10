// ALLQ: all quotes of one instrument across venues (SPEC-0021 A5), from the host's `allq.quotes`: crypto on
// Binance (spot index, USDⓈ-M perp) and Hyperliquid (perp), keyless; equities on the primary listing and its
// ADR / BDR cross-listings (Yahoo, personal use, delayed) with the USD parity per primary share.
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { fmtCompact, fmtNumber, fmtSigned } from "../../ui/format";
import { Segmented } from "../../ui/Segmented";
import { TextInput } from "../../ui/TextInput";
import { h } from "../../ui/types";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST, PERSONAL_USE_LABEL } from "../monitors/shared/panel";
import { decodeAllQuotes, DS_ALLQ, parityUsd, queryDataset, type AllQuotes, type VenueQuote } from "./data/datasets";
import { VENUE_TAG } from "./perp";
import { coinOf, hostSymbol, liveFreshnessCtx, reasonStatement, toneOfSign, unsettled } from "./shared";

export const ALLQ_POLL_MS = 15_000;
export const ALLQ_REFRESH_MS = 1_500;
export type AllqClass = "crypto" | "equity";

const KNOWN_COINS = new Set(["BTC", "ETH", "SOL", "XRP", "BNB", "DOGE", "ADA", "AVAX", "LINK", "DOT", "LTC", "TRX", "SUI", "HYPE", "TON", "BCH", "NEAR", "APT", "ARB", "OP"]);

/** The asset class a typed symbol most likely means (`BTC` → crypto, `PETR4` → equity). */
export function guessClass(text: string | undefined): AllqClass {
  const t = (text ?? "").trim().toUpperCase().split(/\s+/)[0] ?? "";
  return KNOWN_COINS.has(t) || KNOWN_COINS.has(coinOf(t, "")) || /(USDT|USDC|-USD|PERP)$/.test(t) ? "crypto" : "equity";
}

const symbolFor = (text: string | undefined, cls: AllqClass): string | null => (cls === "crypto" ? coinOf(text, "") || null : hostSymbol(text));

export interface AllqRow extends VenueQuote {
  readonly parity: number | null;
  /** Premium of the line's parity over the first priced line's, in percent. */
  readonly premiumPct: number | null;
}

/** Rows with parity and premium against the reference (first priced) line. */
export function allqRows(q: AllQuotes): AllqRow[] {
  const parities = q.rows.map((r) => (q.assetClass === "crypto" ? r.last : parityUsd(r, q.usdBrl)));
  const ref = parities.find((p): p is number => p !== null && p > 0) ?? null;
  return q.rows.map((r, i) => {
    const p = parities[i] ?? null;
    return { ...r, parity: p, premiumPct: p !== null && ref !== null ? (p / ref - 1) * 100 : null };
  });
}

const digits = (v: number | null): number => (v === null ? 2 : Math.abs(v) >= 1000 ? 2 : Math.abs(v) >= 1 ? 3 : 6);

export function mountAllq(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = ctx.dataHub;
  let cls: AllqClass = guessClass(ctx.symbolDisplay);
  const frame = createMonitorFrame(container, liveFreshnessCtx(ctx, () => cls === "crypto"), { className: "drv-allq", label: "All quotes" });
  let symbol = symbolFor(ctx.symbolDisplay, cls) ?? (cls === "crypto" ? "BTC" : "PETR4.SA");
  let data: AllQuotes | null = null;
  let hostError: string | null = null;
  let unmounted = false;
  let seq = 0;

  const input = TextInput({
    value: symbol,
    size: "sm",
    label: "Symbol",
    onCommit: (v) => {
      const next = guessClass(v);
      const s = symbolFor(v, next);
      if (s === null) return;
      cls = next;
      symbol = s;
      refetch();
    },
  });
  const clsSeg = Segmented({
    items: [
      { id: "crypto", label: "Crypto" },
      { id: "equity", label: "Equity" },
    ],
    activeId: cls,
    size: "sm",
    onSelect: (id) => {
      cls = id === "crypto" ? "crypto" : "equity";
      symbol = symbolFor(symbol, cls) ?? symbol;
      refetch();
    },
  });
  frame.setToolbar([input.el, clsSeg.el]);

  const text = (f: (r: AllqRow) => string) => (r: AllqRow) => h("span", "", f(r));
  const columns = (): Column<AllqRow>[] => {
    const cols: Column<AllqRow>[] = [
      { id: "venue", header: "Venue", align: "left", width: "minmax(80px, 1fr)", value: (r) => r.venue },
      { id: "inst", header: "Instrument", align: "left", width: "minmax(80px, 1fr)", value: (r) => r.instrument },
      { id: "kind", header: "Kind", align: "left", width: "minmax(56px, 0.8fr)", value: (r) => r.kind },
      { id: "ccy", header: "Ccy", align: "left", width: "minmax(40px, 0.5fr)", value: (r) => r.currency ?? "—" },
      { id: "last", header: "Last", align: "right", width: "minmax(70px, 1fr)", value: (r) => r.last, render: text((r) => (r.last === null ? reasonStatement(r.reason, "quotes")?.lead ?? "—" : fmtNumber(r.last, { dp: digits(r.last) }))) },
    ];
    if (cls === "crypto") {
      cols.push(
        { id: "mark", header: "Mark", align: "right", width: "minmax(70px, 1fr)", value: (r) => r.mark, render: text((r) => fmtNumber(r.mark, { dp: digits(r.mark) })) },
        { id: "index", header: "Index", align: "right", width: "minmax(70px, 1fr)", value: (r) => r.indexPrice, render: text((r) => fmtNumber(r.indexPrice, { dp: digits(r.indexPrice) })) },
        { id: "f8", header: "Funding 8h", align: "right", width: "minmax(64px, 0.8fr)", value: (r) => r.funding8h, render: text((r) => (r.funding8h === null ? "—" : `${fmtSigned(r.funding8h * 100, 4)}%`)), tone: (r) => toneOfSign(r.funding8h) },
        { id: "oi", header: "OI $", align: "right", width: "minmax(56px, 0.8fr)", value: (r) => r.openInterestUsd, render: text((r) => fmtCompact(r.openInterestUsd)) },
      );
    } else {
      const chg = (r: AllqRow): number | null => (r.last !== null && r.prevClose !== null && r.prevClose !== 0 ? (r.last / r.prevClose - 1) * 100 : null);
      cols.push(
        { id: "chg", header: "Chg %", align: "right", width: "minmax(56px, 0.8fr)", value: chg, render: text((r) => fmtSigned(chg(r), 2)), tone: (r) => toneOfSign(chg(r)) },
        { id: "ratio", header: "Shares/unit", align: "right", width: "minmax(60px, 0.8fr)", value: (r) => r.sharesPerUnit, render: text((r) => fmtNumber(r.sharesPerUnit, { dp: 0 })) },
        { id: "parity", header: "USD/share", align: "right", width: "minmax(64px, 1fr)", value: (r) => r.parity, render: text((r) => fmtNumber(r.parity, { dp: 3 })) },
      );
    }
    cols.push(
      { id: "prem", header: "vs ref %", align: "right", width: "minmax(56px, 0.8fr)", value: (r) => r.premiumPct, render: text((r) => fmtSigned(r.premiumPct, 2)), tone: (r) => toneOfSign(r.premiumPct) },
      { id: "src", header: "Source", align: "left", width: "minmax(90px, 1fr)", value: (r) => (r.personalUse ? `${PERSONAL_USE_LABEL}, delayed` : (r.source ?? "—")) },
    );
    return cols;
  };
  const host = h("div", "mon-table");
  const table = DataTable<AllqRow>({ columns: columns(), rows: [], rowKey: (r) => `${r.venue}:${r.instrument}:${r.kind}`, size: "xs" });
  host.append(table.el);
  frame.content.append(host);

  function render(): void {
    if (unmounted) return;
    input.update({ value: symbol });
    clsSeg.update({ activeId: cls });
    const rows = data === null ? [] : allqRows(data);
    table.update({ columns: columns(), rows });
    const priced = rows.filter((r) => r.last !== null || r.mark !== null);
    if (data === null) frame.showEmpty(hostError !== null ? { lead: "Quotes are unavailable.", rest: HOST_DOWN_REST } : { lead: `Loading ${symbol}…`, rest: "" });
    else if (rows.length === 0) frame.showEmpty({ lead: `No venues list ${symbol}.`, rest: "Crypto covers Binance and Hyperliquid; equities cover the primary listing and its known ADR / BDR lines." });
    else frame.showEmpty(null);
    const known = priced.reduce<number | null>((a, r) => (r.knownAtMs === null ? a : Math.max(a ?? 0, r.knownAtMs)), null);
    frame.setProvenance({
      demo: false,
      personalUse: priced.some((r) => r.personalUse),
      knownAtMs: known,
      refreshing: data?.refreshing === true,
      provider: cls === "crypto" ? "Binance · Hyperliquid" : "host",
      ...(cls === "crypto" && priced.length > 0 ? { extraTags: [VENUE_TAG] } : {}),
    });
    frame.setDetail(
      cls === "equity"
        ? `USD/BRL ${fmtNumber(data?.usdBrl ?? null, { dp: 4 })} · parity = price ÷ shares per unit, BRL lines at USD/BRL · ref = first priced line`
        : "Perp marks vs the Binance spot index · ref = first priced line",
    );
  }

  const poller = createPoller(
    async () => {
      const mine = ++seq;
      try {
        const buf = await queryDataset(hub, DS_ALLQ, symbol, Date.now(), { class: cls });
        if (unmounted || mine !== seq) return false;
        data = decodeAllQuotes(buf);
        hostError = null;
      } catch (err) {
        if (mine === seq) hostError = hostCode(err);
        throw err;
      } finally {
        if (mine === seq) render();
      }
      return data !== null && (data.refreshing || data.rows.some((r) => unsettled(r.state, r.reason, false)));
    },
    { everyMs: ALLQ_POLL_MS, refreshMs: ALLQ_REFRESH_MS, name: "ALLQ" },
  );

  function refetch(): void {
    data = null;
    render();
    poller.now();
  }

  render();
  poller.now();
  return {
    setVisible: (v) => poller.setVisible(v),
    unmount() {
      if (unmounted) return;
      unmounted = true;
      poller.stop();
      table.destroy();
      input.destroy();
      clsSeg.destroy();
      frame.destroy();
    },
  };
}
