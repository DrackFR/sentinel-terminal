// KALSHI / POLY: prediction-market monitors (SPEC-0021 A7), from the host's `pred.*` datasets (venue public
// REST, keyless, read-only): a market list by category or search, the selected market's YES book and its
// probability history. Kalshi runs as personal use only and is never stored (SPEC-0036 A1): the panel keeps
// nothing beyond what it shows, and offers no export. PRED (SPEC-0036) is the same panel over the host's unified
// board (`pred.markets` key `all`): both venues in one list ranked by 24 h US$ volume, with a Venue column, each
// row's book and history read from its own venue.
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { fmtCompact, fmtDate, fmtNumber, fmtSigned } from "../../ui/format";
import { KeyValue } from "../../ui/KeyValue";
import { Segmented } from "../../ui/Segmented";
import { Select } from "../../ui/Select";
import { TextInput } from "../../ui/TextInput";
import { h } from "../../ui/types";
import { reasonStatement, toneOfSign } from "../derivs/shared";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST } from "../monitors/shared/panel";
import {
  bookKeyOf,
  decodePredBook,
  decodePredHistory,
  decodePredMarkets,
  DS_PRED_BOOK,
  DS_PRED_HISTORY,
  DS_PRED_MARKETS,
  PRED_CATEGORIES,
  PRED_RANGES,
  queryAt,
  type PredBook,
  type PredHistory,
  type PredMarket,
  type PredMarkets,
  type BoardVenue,
  type Venue,
} from "./data";

export const MARKETS_POLL_MS = 120_000;
export const BOOK_POLL_MS = 5_000;
export const HISTORY_POLL_MS = 300_000;
const REFRESH_MS = 2_000;
const BOOK_ROWS = 12;
const SVG = "http://www.w3.org/2000/svg";

const CATEGORY_LABEL: Readonly<Record<string, string>> = {
  TOP: "Top",
  FED: "Fed",
  INFL: "Inflation",
  ECON: "Economy",
  BRAZIL: "Brazil",
  POLITICS: "Politics",
  GEO: "Geopolitics",
  CRYPTO: "Crypto",
};

const VENUE_LABEL: Readonly<Record<Venue, string>> = { kalshi: "Kalshi", polymarket: "Polymarket" };

/** A probability `0..=1` as `42.5%`. */
export const probText = (p: number | null): string => (p === null ? fmtNumber(null) : `${fmtNumber(p * 100, { dp: 1 })}%`);
/** A 24 h change in probability points. */
export const ptsText = (p: number | null): string => (p === null ? fmtNumber(null) : `${fmtSigned(p * 100, 1)} pt`);

/** The venue's empty statement: Kalshi needs personal use. */
export function venueStatement(venue: Venue, reason: string | null): { lead: string; rest: string } | null {
  if (venue === "kalshi" && (reason === "NO_SOURCE" || reason === "OPT_IN_REQUIRED"))
    return {
      lead: "Kalshi is off.",
      rest: "Kalshi's terms allow its data only for a member's own use, so it runs as a personal-use source, off by default. Turn on personal-use sources in Settings. Nothing from Kalshi is ever stored.",
    };
  return reasonStatement(reason, "prediction markets");
}

/** A small probability line (0–100 %) for the history pane. */
export function historySvg(points: readonly { atMs: number; probability: number }[], label: string): SVGSVGElement {
  const W = 480;
  const H = 110;
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
  svg.setAttribute("class", "evt-history__svg");
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", label);
  if (points.length < 2) return svg;
  const t0 = points[0]?.atMs ?? 0;
  const t1 = points[points.length - 1]?.atMs ?? 1;
  const span = Math.max(1, t1 - t0);
  const pts = points.map((p) => `${(((p.atMs - t0) / span) * W).toFixed(1)},${((1 - Math.min(1, Math.max(0, p.probability))) * H).toFixed(1)}`).join(" ");
  for (const y of [0.25, 0.5, 0.75]) {
    const g = document.createElementNS(SVG, "line");
    g.setAttribute("x1", "0");
    g.setAttribute("x2", String(W));
    g.setAttribute("y1", String((1 - y) * H));
    g.setAttribute("y2", String((1 - y) * H));
    g.setAttribute("class", "evt-history__grid");
    svg.append(g);
  }
  const line = document.createElementNS(SVG, "polyline");
  line.setAttribute("points", pts);
  line.setAttribute("class", "evt-history__line");
  svg.append(line);
  return svg;
}

/** A row's key, unique across venues. */
const rowKeyOf = (m: PredMarket): string => `${m.venue ?? ""}:${m.marketId}`;

/** PRED's footer line on each venue that is not live (Kalshi off, an upstream error…). */
export function venuesLine(list: PredMarkets | null): string {
  if (list === null) return "";
  return list.venues
    .filter((v) => v.state !== "live" && v.source !== null)
    .map((v) => {
      const label = v.source === "kalshi" || v.source === "polymarket" ? VENUE_LABEL[v.source] : (v.source ?? "");
      return v.source === "kalshi" && (v.reason === "NO_SOURCE" || v.reason === "OPT_IN_REQUIRED") ? `${label} off (personal use)` : `${label}: ${(v.reason ?? v.state).toLowerCase().replace(/_/g, " ")}`;
    })
    .join(" · ");
}

export function mountPrediction(venue: BoardVenue) {
  return function mount(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
    const hub = ctx.dataHub;
    const all = venue === "all";
    const name = venue === "all" ? "All venues" : VENUE_LABEL[venue];
    /** The venue of a row (its own on the unified board). */
    const venueOf = (m: PredMarket): Venue => (venue === "all" ? (m.venue ?? "polymarket") : venue);
    const frame = createMonitorFrame(container, ctx, { className: "evt-pred", label: all ? "Prediction markets board" : `${name} prediction markets` });
    const modifier = (ctx.modifier ?? "").trim().toUpperCase();
    let category: string = (PRED_CATEGORIES as readonly string[]).includes(modifier) ? modifier : "TOP";
    let query = "";
    let range = "1M";
    let list: PredMarkets | null = null;
    let book: PredBook | null = null;
    let history: PredHistory | null = null;
    let selected: string | null = null;
    let hostError: string | null = null;
    let unmounted = false;
    let seq = 0;
    let bookSeq = 0;
    let histSeq = 0;

    const catSel = Select<string>({
      options: PRED_CATEGORIES.map((c) => ({ value: c, label: CATEGORY_LABEL[c] ?? c })),
      value: category,
      label: "Category",
      onChange: (v) => {
        category = v;
        selected = null;
        markets.now();
      },
    });
    const search = TextInput({
      value: "",
      placeholder: venue === "polymarket" ? "Search markets" : "Filter markets",
      size: "sm",
      onCommit: (v) => {
        query = v.trim();
        selected = null;
        markets.now();
      },
    });
    const rangeSeg = Segmented({
      items: PRED_RANGES.map((r) => ({ id: r, label: r })),
      activeId: range,
      size: "sm",
      onSelect: (id) => {
        range = id;
        history = null;
        hist.now();
      },
    });
    frame.setToolbar([catSel.el, search.el], [h("span", "drv-venue", all ? "Polymarket + Kalshi · public data" : `${name} · public data`)]);

    const marketKey = (m: PredMarket): string => (all ? rowKeyOf(m) : m.marketId);
    const text = (f: (m: PredMarket) => string) => (m: PredMarket) => h("span", "", f(m));
    const venueCol: Column<PredMarket> = { id: "venue", header: "Venue", align: "left", width: "minmax(70px, 0.8fr)", value: (m) => VENUE_LABEL[venueOf(m)] };
    const cols: Column<PredMarket>[] = [
      ...(all ? [venueCol] : []),
      { id: "event", header: "Event", align: "left", width: "minmax(160px, 3fr)", value: (m) => m.eventTitle },
      { id: "outcome", header: "Outcome", align: "left", width: "minmax(90px, 1.4fr)", value: (m) => m.outcome },
      { id: "prob", header: "Prob", align: "right", width: "minmax(56px, 0.8fr)", value: (m) => m.probability, render: text((m) => probText(m.probability)) },
      { id: "bid", header: "Bid", align: "right", width: "minmax(46px, 0.6fr)", value: (m) => m.bid, render: text((m) => fmtNumber(m.bid, { dp: 3 })) },
      { id: "ask", header: "Ask", align: "right", width: "minmax(46px, 0.6fr)", value: (m) => m.ask, render: text((m) => fmtNumber(m.ask, { dp: 3 })) },
      { id: "chg", header: "24h", align: "right", width: "minmax(56px, 0.7fr)", value: (m) => m.change24h, render: text((m) => ptsText(m.change24h)), tone: (m) => toneOfSign(m.change24h) },
      all
        ? { id: "v24", header: "Vol 24h $", align: "right", width: "minmax(58px, 0.8fr)", value: (m) => m.volume24hUsd, render: text((m) => fmtCompact(m.volume24hUsd)) }
        : { id: "v24", header: "Vol 24h", align: "right", width: "minmax(58px, 0.8fr)", value: (m) => m.volume24h, render: text((m) => fmtCompact(m.volume24h)) },
      { id: "vol", header: "Volume", align: "right", width: "minmax(58px, 0.8fr)", value: (m) => m.volume, render: text((m) => fmtCompact(m.volume)) },
      { id: "close", header: "Closes", align: "right", width: "minmax(76px, 0.9fr)", value: (m) => m.closeMs, render: text((m) => (m.closeMs === null ? fmtNumber(null) : fmtDate(new Date(m.closeMs).toISOString(), "date"))) },
    ];
    const table = DataTable<PredMarket>({
      columns: cols,
      rows: [],
      rowKey: marketKey,
      size: "xs",
      groupBy: (m) => (all ? `${VENUE_LABEL[venueOf(m)]} · ${m.eventTitle}` : m.eventTitle),
      onSelect: (key) => {
        selected = key;
        book = null;
        history = null;
        render();
        booker.now();
        hist.now();
      },
    });
    const tableHost = h("div", "mon-table evt-pred__list");
    tableHost.append(table.el);

    const detail = h("div", "evt-pred__detail");
    const kv = KeyValue({ groups: [], dense: true });
    const bookHost = h("div", "evt-pred__book");
    const histHead = h("div", "evt-pred__histhead");
    const histBody = h("div", "evt-pred__hist");
    histHead.append(h("span", "", "Probability history"), rangeSeg.el);
    detail.append(kv.el, bookHost, histHead, histBody);
    const split = h("div", "evt-pred__split");
    split.append(tableHost, detail);
    frame.content.append(split);

    const current = (): PredMarket | null => list?.markets.find((m) => marketKey(m) === selected) ?? null;

    function renderDetail(): void {
      const m = current();
      detail.hidden = m === null;
      if (m === null) return;
      const unit = (m.volumeUnit ?? list?.volumeUnit) === "usd" ? "USD" : "contracts";
      const rowVenue = venueOf(m);
      kv.update({
        groups: [
          {
            title: all ? `${VENUE_LABEL[rowVenue]} · ${m.eventTitle} · ${m.outcome}` : `${m.eventTitle} · ${m.outcome}`,
            rows: [
              { key: "Probability", value: probText(m.probability) },
              { key: "Bid / ask", value: `${fmtNumber(m.bid, { dp: 3 })} / ${fmtNumber(m.ask, { dp: 3 })}` },
              { key: "Last", value: fmtNumber(m.last, { dp: 3 }) },
              { key: "24h change", value: ptsText(m.change24h), tone: toneOfSign(m.change24h) },
              { key: `Volume (${unit})`, value: fmtCompact(m.volume) },
              { key: "Liquidity", value: fmtCompact(m.liquidity) },
              { key: "Open interest", value: fmtCompact(m.openInterest) },
              { key: "Closes", value: m.closeMs === null ? fmtNumber(null) : fmtDate(new Date(m.closeMs).toISOString(), "datetime") },
            ],
          },
        ],
      });
      const bids = book?.bids.slice(0, BOOK_ROWS) ?? [];
      const asks = book?.asks.slice(0, BOOK_ROWS) ?? [];
      const rows: HTMLElement[] = [h("div", "evt-book__row evt-book__head", "")];
      rows[0]?.append(h("span", "", "Bid size"), h("span", "", "YES bid"), h("span", "", "YES ask"), h("span", "", "Ask size"));
      for (let i = 0; i < Math.max(bids.length, asks.length); i++) {
        const r = h("div", "evt-book__row");
        const b = bids[i];
        const a = asks[i];
        r.append(
          h("span", "", b === undefined ? "" : fmtCompact(b.size)),
          h("span", "up", b === undefined ? "" : fmtNumber(b.price, { dp: 3 })),
          h("span", "down", a === undefined ? "" : fmtNumber(a.price, { dp: 3 })),
          h("span", "", a === undefined ? "" : fmtCompact(a.size)),
        );
        rows.push(r);
      }
      if (m.bookKey === null) rows.push(h("div", "evt-note", "This market has no order book."));
      else if (book !== null && bids.length + asks.length === 0) rows.push(h("div", "evt-note", book.reason === null ? "The book is empty." : (venueStatement(rowVenue, book.reason)?.lead ?? "—")));
      bookHost.replaceChildren(...rows);
      if (history !== null && history.points.length >= 2) histBody.replaceChildren(historySvg(history.points, `${m.outcome} probability, ${range}`));
      else histBody.replaceChildren(h("div", "evt-note", history === null || history.reason === "NOT_KNOWN_AS_OF" || history.state === "pending" ? "Loading history…" : history.reason !== null ? (venueStatement(rowVenue, history.reason)?.lead ?? "—") : "No price history for this range."));
    }

    function render(): void {
      if (unmounted) return;
      catSel.update({ value: category });
      rangeSeg.update({ activeId: range });
      const rows = list?.markets ?? [];
      table.update({ rows, ...(selected !== null ? { selectedKey: selected } : {}) });
      if (list === null) frame.showEmpty(hostError !== null ? { lead: "Prediction markets are unavailable.", rest: HOST_DOWN_REST } : { lead: `Loading ${name} markets…`, rest: "" });
      else if (rows.length === 0 && list.state !== "live") frame.showEmpty((venue === "all" ? reasonStatement(list.reason, "prediction markets") : venueStatement(venue, list.reason)) ?? { lead: `Loading ${name} markets…`, rest: "" });
      else if (rows.length === 0) frame.showEmpty({ lead: "No markets match.", rest: "Try another category or clear the search." });
      else frame.showEmpty(null);
      renderDetail();
      frame.setProvenance({
        demo: false,
        personalUse: list?.personalUse === true && rows.length > 0,
        knownAtMs: rows.length > 0 ? (list?.knownAtMs ?? null) : null,
        refreshing: list?.refreshing === true,
        extraTags: venue === "kalshi" ? ["Display only · never stored"] : all && rows.some((m) => m.venue === "kalshi") ? ["Kalshi: display only · never stored"] : [],
      });
      const off = all ? venuesLine(list) : "";
      frame.setDetail(rows.length > 0 ? `${rows.length} outcomes · ${CATEGORY_LABEL[category] ?? category}${query !== "" ? ` · “${query}”` : ""} · sorted by 24h ${all ? "US$ volume (Kalshi: contracts × price)" : "volume"}${off !== "" ? ` · ${off}` : ""}` : off);
    }

    const markets = createPoller(
      async () => {
        const mine = ++seq;
        try {
          const params: Record<string, string> = { category };
          if (query !== "") params["query"] = query;
          const buf = await queryAt(hub, DS_PRED_MARKETS, venue, Date.now(), params);
          if (unmounted || mine !== seq) return false;
          list = decodePredMarkets(buf);
          hostError = null;
          if (selected === null || !list.markets.some((m) => marketKey(m) === selected)) {
            const first = list.markets[0];
            selected = first === undefined ? null : marketKey(first);
            book = null;
            history = null;
            booker.now();
            hist.now();
          }
        } catch (err) {
          if (mine === seq) hostError = hostCode(err);
          throw err;
        } finally {
          if (mine === seq) render();
        }
        return list !== null && (list.refreshing || list.state === "pending" || list.reason === "NOT_KNOWN_AS_OF");
      },
      { everyMs: MARKETS_POLL_MS, refreshMs: REFRESH_MS, name: all ? "PRED" : venue.toUpperCase() },
    );

    const booker = createPoller(
      async () => {
        const m = current();
        if (m?.bookKey === null || m === null) return false;
        const mine = ++bookSeq;
        const buf = await queryAt(hub, DS_PRED_BOOK, bookKeyOf(venueOf(m), m.bookKey), Date.now());
        if (unmounted || mine !== bookSeq || selected !== marketKey(m)) return false;
        book = decodePredBook(buf);
        renderDetail();
        return book.refreshing || book.state === "pending" || book.reason === "NOT_KNOWN_AS_OF";
      },
      { everyMs: BOOK_POLL_MS, refreshMs: 1_000, name: `${venue}-book` },
    );

    const hist = createPoller(
      async () => {
        const m = current();
        if (m?.bookKey === null || m === null) return false;
        const mine = ++histSeq;
        const buf = await queryAt(hub, DS_PRED_HISTORY, bookKeyOf(venueOf(m), m.bookKey), Date.now(), { range });
        if (unmounted || mine !== histSeq || selected !== marketKey(m)) return false;
        history = decodePredHistory(buf);
        renderDetail();
        return history.refreshing || history.state === "pending" || history.reason === "NOT_KNOWN_AS_OF";
      },
      { everyMs: HISTORY_POLL_MS, refreshMs: REFRESH_MS, name: `${venue}-history` },
    );

    render();
    markets.now();
    return {
      setVisible(v) {
        markets.setVisible(v);
        booker.setVisible(v);
        hist.setVisible(v);
      },
      unmount() {
        if (unmounted) return;
        unmounted = true;
        markets.stop();
        booker.stop();
        hist.stop();
        table.destroy();
        kv.destroy();
        catSel.destroy();
        search.destroy();
        rangeSeg.destroy();
        frame.destroy();
      },
    };
  };
}
