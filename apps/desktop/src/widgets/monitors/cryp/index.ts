// CRYP: crypto monitor (SPEC-0021 §4.4, Amendment A3). A DOM `DataTable` (≤ 21 rows; A3 replaces the
// Perspective grid for this small universe) in two sections, COINS then FUTURES (perpetuals), fed by the
// host's `crypto.snapshot`, `crypto.bars` (15-minute sparkline, daily closes for the index) and the
// `news.backlog` crypto channel, through the pack's DEMO adapter. Values are never invented: a row the
// host cannot fill shows "—" and its reason. The "Sentinel Crypto 10" header is computed here (model.ts).
import type { WidgetMountContext } from "../../../registry/contracts";
import { classifyFreshness } from "../../../shell/FreshnessBadge";
import { DataTable, type Column } from "../../../ui/DataTable";
import { DemoBadge } from "../../../ui/DemoBadge";
import { EmptyState } from "../../../ui/EmptyState";
import { DASH, fmtCompact, fmtNumber, formatChange } from "../../../ui/format";
import { Radio } from "../../../ui/Radio";
import { Select } from "../../../ui/Select";
import { Sparkline } from "../../../ui/Sparkline";
import { h } from "../../../ui/types";
import {
  DS_CRYPTO_BARS,
  DS_CRYPTO_SNAPSHOT,
  DS_NEWS_BACKLOG,
  decodeCryptoBars,
  decodeCryptoSnapshot,
  decodeNewsBacklog,
  type CryptoRow,
  type NewsRow,
  type Series,
} from "../data/batch-b";
import { queryUniverseDataset } from "../data/datasets";
import { DEMO_INSTANT_ISO, DEMO_INSTANT_MS, withDemoFallback } from "../data/demo";
import { CRYP_DEFAULT, CRYP_INDEX10, CRYP_INSTRUMENTS, type CrypInstrument } from "../data/universes/cryp";
import { SPARK_WINDOWS, change, cryptoDigits, reasonText, sentinelCrypto10, sparkValues, type CrypView, type SparkWindow } from "./model";

export const CRYP_POLL_MS = 15_000;
export const CRYP_REFRESH_POLL_MS = 2_000;
/** Daily closes change once per UTC day: re-read hourly. */
const DAILY_POLL_MS = 3_600_000;
export const CRYP_HOST_LEAD = "Crypto quotes are unavailable.";
export const CRYP_HOST_REST = "The Sentinel host did not answer; CRYP asks again on its own.";
export const CRYP_INDEX_NOTE =
  "Sentinel Crypto 10: equal-weight index of BTC, ETH, XRP, BNB, SOL, DOGE, TRX, ADA, LINK, AVAX (Binance USD-M spot indices), level 1000 at 2026-01-01 00:00 UTC; daily returns close to close, today versus the UTC-day open.";
const VENUE_NOTE = "Binance USD-M and Hyperliquid public market data · personal use, never redistributed";
const DEMO_NOTE = "Demo data: deterministic fixture, not market data";

interface DisplayRow {
  readonly ins: CrypInstrument;
  readonly row: CryptoRow | undefined;
}

export function mountCryp(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = withDemoFallback(ctx.dataHub);
  let view: CrypView = "standard";
  let window: SparkWindow = "2D";
  let rows = new Map<string, CryptoRow>();
  let intraday = new Map<string, Series>();
  let daily = new Map<string, Series>();
  let news: NewsRow[] = [];
  let demo = false;
  let refreshing = false;
  let hostError = false;
  let visible = true;
  let unmounted = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let lastDaily = 0;
  let lastFresh = "";
  let selected: string | undefined;

  const root = h("div", "mon mon-cryp");
  root.tabIndex = 0;
  root.setAttribute("aria-label", "Crypto monitor");
  const toolbar = h("div", "mon-toolbar");
  const header = h("div", "mon-cryp__index");
  const body = h("div", "mon-body mon-body--scroll");
  const newsStrip = h("div", "mon-cryp__news");
  const footer = h("div", "mon-footer");
  const footerDetail = h("span", "mon-footer__detail");
  const footerTags = h("span", "mon-footer__tags");
  footer.append(footerDetail, footerTags);
  root.append(toolbar, header, body, newsStrip, footer);
  container.append(root);

  const viewSelect = Select<CrypView>({
    options: [
      { value: "standard", label: "Standard" },
      { value: "derivatives", label: "Derivatives" },
    ],
    value: view,
    label: "View",
    onChange: (v) => {
      view = v;
      render();
    },
  });
  const source = Radio({
    items: [
      { value: "exchange", label: "Exchange data" },
      { value: "network", label: "Network data", disabled: true, disabledReason: "On-chain network data is not in v1" },
    ],
    value: "exchange",
    onChange: () => undefined,
  });
  const quote = Select<"USD">({ options: [{ value: "USD", label: "Quote: USD" }], value: "USD", label: "Quote currency", onChange: () => undefined });
  const windowSelect = Select<SparkWindow>({
    options: SPARK_WINDOWS.map((w) => ({ value: w, label: `Interval ${w}` })),
    value: window,
    label: "Sparkline window",
    onChange: (w) => {
      window = w;
      render();
    },
  });
  toolbar.append(viewSelect.el, source.el, quote.el, windowSelect.el);

  const nowMs = (): number => (demo ? DEMO_INSTANT_MS : Date.now());

  const spark = (id: string, tone: "up" | "down" | "neutral"): HTMLElement => {
    const values = sparkValues(intraday.get(id), window, nowMs());
    if (values.length < 2) return h("span", "mon-muted", DASH);
    return Sparkline({ values, width: 72, height: 16, tone }).el;
  };

  const lastOf = (r: DisplayRow): number | null => r.row?.last ?? null;
  const chgOf = (r: DisplayRow): { net: number | null; pct: number | null } => change(lastOf(r), r.row?.prevClose ?? null);
  const priced = (v: number | null): string => fmtNumber(v, { dp: cryptoDigits(v) });
  const reasonCell = (r: DisplayRow, text: string): string => (r.row === undefined || r.row.state === "live" || r.row.state === "eod" ? text : DASH);

  const nameCol: Column<DisplayRow> = {
    id: "name",
    header: "Name",
    width: "minmax(0, 1.6fr)",
    value: (r) => r.ins.name,
    render: (r) => {
      const el = h("span", "", r.ins.name);
      el.title =
        r.row !== undefined && r.row.last === null
          ? `${r.ins.name}\n${reasonText(r.row.reason)}`
          : `${r.ins.name}\nTicker ${r.ins.ticker} CRYPTO\n${r.ins.section === "coins" ? "Last = Binance USD-M spot index" : "Last = mark price"}`;
      return el;
    },
  };
  const tkrCol: Column<DisplayRow> = { id: "tkr", header: "Tkr", width: "84px", value: (r) => r.ins.ticker };
  const sparkCol: Column<DisplayRow> = {
    id: "spark",
    header: window,
    width: "80px",
    value: () => null,
    render: (r) => spark(r.ins.id, formatChange(chgOf(r).net, chgOf(r).pct).tone === "down" ? "down" : "up"),
  };
  const pctCol: Column<DisplayRow> = {
    id: "pct",
    header: "%Chg",
    align: "right",
    width: "72px",
    value: (r) => reasonCell(r, formatChange(chgOf(r).net, chgOf(r).pct).pct),
    tone: (r) => formatChange(chgOf(r).net, chgOf(r).pct).tone,
  };
  const standardCols = (): Column<DisplayRow>[] => [
    nameCol,
    tkrCol,
    { id: "last", header: "Last", align: "right", width: "96px", value: (r) => priced(lastOf(r)) },
    {
      id: "net",
      header: "Net chg",
      align: "right",
      width: "84px",
      value: (r) => reasonCell(r, formatChange(chgOf(r).net, null, { digits: cryptoDigits(lastOf(r)) }).abs),
      tone: (r) => formatChange(chgOf(r).net, chgOf(r).pct).tone,
    },
    pctCol,
    { id: "open", header: "Open", align: "right", width: "92px", value: (r) => priced(r.row?.openUtc ?? null) },
    { id: "prev", header: "Prev", align: "right", width: "92px", value: (r) => priced(r.row?.prevClose ?? null) },
    { ...sparkCol, header: window },
  ];
  const derivativesCols = (): Column<DisplayRow>[] => [
    nameCol,
    tkrCol,
    { id: "mark", header: "Mark", align: "right", width: "96px", value: (r) => priced(r.row?.markPrice ?? (r.ins.section === "coins" ? null : lastOf(r))) },
    pctCol,
    {
      id: "f8",
      header: "Funding 8h",
      align: "right",
      width: "84px",
      value: (r) => (r.row?.funding8h == null ? DASH : `${fmtNumber(r.row.funding8h * 100, { dp: 4 })}%`),
      tone: (r) => (r.row?.funding8h == null ? "neutral" : r.row.funding8h >= 0 ? "up" : "down"),
    },
    { id: "apr", header: "APR", align: "right", width: "72px", value: (r) => (r.row?.fundingApr == null ? DASH : `${fmtNumber(r.row.fundingApr * 100, { dp: 2 })}%`) },
    { id: "oi", header: "OI (USD)", align: "right", width: "84px", value: (r) => (r.row?.oiUsd == null ? DASH : fmtCompact(r.row.oiUsd)) },
    { ...sparkCol, header: window },
  ];

  const display = (): DisplayRow[] => CRYP_INSTRUMENTS.map((ins) => ({ ins, row: rows.get(ins.id) }));
  const coins = CRYP_INSTRUMENTS.filter((i) => i.section === "coins").length;
  const futures = CRYP_INSTRUMENTS.length - coins;
  const table = DataTable<DisplayRow>({
    columns: standardCols(),
    rows: display(),
    rowKey: (r) => r.ins.id,
    groupBy: (r) => (r.ins.section === "coins" ? `COINS ${coins}` : `FUTURES ${futures}`),
    size: "xs",
    onSelect: (key) => {
      selected = key;
      table.update({ selectedKey: key });
    },
  });
  const empty = EmptyState({ lead: CRYP_HOST_LEAD, rest: CRYP_HOST_REST });
  empty.el.hidden = true;
  body.append(table.el, empty.el);

  const renderHeader = (): void => {
    const lv = sentinelCrypto10(CRYP_INDEX10, rows, daily, nowMs());
    const c = lv === null ? { net: null, pct: null } : change(lv.last, lv.prev);
    const f = formatChange(c.net, c.pct);
    const name = h("span", "mon-cryp__name", "Sentinel Crypto 10");
    const chip = h("span", "mon-tag", "IDX");
    const last = h("span", "mon-cryp__last", lv === null ? DASH : fmtNumber(lv.last, { dp: 2 }));
    const net = h("span", `mon-cryp__chg tone-${f.tone}`, f.abs);
    const pct = h("span", `mon-cryp__chg tone-${f.tone}`, f.pct);
    const open = h("span", "mon-cryp__ref", `Open ${lv === null ? DASH : fmtNumber(lv.open, { dp: 2 })}`);
    const prev = h("span", "mon-cryp__ref", `Prev ${lv === null ? DASH : fmtNumber(lv.prev, { dp: 2 })}`);
    header.replaceChildren(name, chip, last, net, pct, open, prev);
    header.title = lv === null ? `${CRYP_INDEX_NOTE}\nNot computed: a member's daily close or open is missing.` : CRYP_INDEX_NOTE;
  };

  const renderNews = (): void => {
    const title = h("div", "mon-cryp__news-head");
    const more = h("button", "mon-link", "More");
    more.type = "button";
    more.addEventListener("click", () => ctx.openFunction?.("TOP", { modifier: "CRYPTO" }));
    title.append(h("span", "", "CRYPTO NEWS"), more);
    const items = news.slice(0, 3).map((n) => {
      const li = h("div", "mon-cryp__news-item");
      li.append(h("span", "mon-cryp__headline", n.headline), h("span", "mon-muted", `${n.source} · ${new Date(n.publishedMs).toISOString().slice(11, 16)}`));
      return li;
    });
    if (items.length === 0) items.push(h("div", "mon-muted", "No crypto headlines from the enabled news sources."));
    newsStrip.replaceChildren(title, ...items);
  };

  const renderFooter = (): void => {
    const tags: HTMLElement[] = [];
    if (demo) tags.push(DemoBadge().el);
    else {
      const t = h("span", "mon-tag mon-tag--personal", "Personal use");
      t.title = VENUE_NOTE;
      tags.push(t);
      if (refreshing) tags.push(h("span", "mon-tag mon-tag--muted", "Refreshing…"));
    }
    footerTags.replaceChildren(...tags);
    const live = [...rows.values()].filter((r) => r.last !== null).length;
    footerDetail.textContent = demo ? DEMO_NOTE : `${live} of ${CRYP_INSTRUMENTS.length} live · Binance USD-M, Hyperliquid`;
  };

  const reportFreshness = (): void => {
    const known = Math.max(0, ...[...rows.values()].map((r) => r.knownAtMs ?? 0));
    const meta = demo
      ? { code: "*" as const, sourceProvider: "demo", updatedAtUtc: DEMO_INSTANT_ISO, entitlementNote: DEMO_NOTE }
      : known > 0
        ? { code: classifyFreshness(Date.now() - known), sourceProvider: "Binance, Hyperliquid", updatedAtUtc: new Date(known).toISOString(), entitlementNote: VENUE_NOTE }
        : null;
    if (meta === null) return;
    const sig = JSON.stringify(meta);
    if (sig !== lastFresh) {
      lastFresh = sig;
      ctx.onFreshnessChange(meta);
    }
  };

  function render(): void {
    if (unmounted) return;
    table.update({ columns: view === "standard" ? standardCols() : derivativesCols(), rows: display(), ...(selected !== undefined ? { selectedKey: selected } : {}) });
    table.el.hidden = hostError && rows.size === 0;
    empty.el.hidden = !table.el.hidden;
    renderHeader();
    renderNews();
    renderFooter();
    reportFreshness();
  }

  const load = async (): Promise<void> => {
    const now = Date.now();
    try {
      const snap = await queryUniverseDataset(hub, DS_CRYPTO_SNAPSHOT, CRYP_DEFAULT, now);
      demo = hub.isDemoBuffer(snap);
      const decoded = decodeCryptoSnapshot(snap);
      rows = new Map(decoded.rows.map((r) => [r.instrument, r]));
      refreshing = decoded.refreshing;
      hostError = false;
      const bars = await queryUniverseDataset(hub, DS_CRYPTO_BARS, CRYP_DEFAULT, now, { interval: "15m" });
      intraday = decodeCryptoBars(bars);
      if (daily.size === 0 || refreshing || now - lastDaily > DAILY_POLL_MS) {
        daily = decodeCryptoBars(await queryUniverseDataset(hub, DS_CRYPTO_BARS, CRYP_DEFAULT, now, { interval: "1d" }));
        if (!refreshing) lastDaily = now;
      }
      try {
        news = decodeNewsBacklog(await queryUniverseDataset(hub, DS_NEWS_BACKLOG, "crypto", now, { limit: "3" }));
      } catch {
        news = [];
      }
    } catch {
      hostError = true;
    }
    render();
  };

  const schedule = (): void => {
    if (unmounted || !visible || demo) return;
    timer = setTimeout(
      () => {
        void load().then(schedule);
      },
      refreshing ? CRYP_REFRESH_POLL_MS : CRYP_POLL_MS,
    );
  };

  const onKey = (ev: KeyboardEvent): void => {
    if (ev.key === "d" || ev.key === "D") {
      view = view === "standard" ? "derivatives" : "standard";
      viewSelect.update({ value: view });
      render();
      ev.preventDefault();
    } else if (ev.key === "m" || ev.key === "M") {
      ctx.openFunction?.("TOP", { modifier: "CRYPTO" });
      ev.preventDefault();
    }
  };
  root.addEventListener("keydown", onKey);

  render();
  void load().then(schedule);

  return {
    unmount() {
      unmounted = true;
      if (timer !== undefined) clearTimeout(timer);
      root.removeEventListener("keydown", onKey);
      for (const c of [viewSelect, source, quote, windowSelect, table, empty]) c.destroy();
      root.remove();
    },
    setVisible(v: boolean) {
      const was = visible;
      visible = v;
      if (!v && timer !== undefined) {
        clearTimeout(timer);
        timer = undefined;
      }
      if (v && !was && !unmounted) void load().then(schedule);
    },
  };
}
