// Market boards of batch J: BRDTH (today's breadth of an index's members, host op `market.breadth`), GMM
// (global macro movers from the `GMM.DEFAULT` snapshot) and HOME (a market board composing WEI levels, GMM
// top movers, IBOV breadth and the top headlines). Every value is host-served (S4); sources that are
// personal use stay off until the user turns them on, and the panels say so.
import type { WidgetMountContext } from "../../registry/contracts";
import { Button } from "../../ui/Button";
import { DataTable, type Column } from "../../ui/DataTable";
import { DASH, fmtNumber, fmtSigned, toneOf } from "../../ui/format";
import { isDemoFrozen } from "../core/data/demo-hub";
import { block } from "../equities/shared";
import { decodeNewsBacklog, DS_NEWS_BACKLOG } from "../monitors/data/batch-b";
import { DATASET_INDEX_SNAPSHOT, decodeIndexSnapshot, queryUniverseDataset } from "../monitors/data/datasets";
import { WEI_CASH, WEI_CASH_INDICES } from "../monitors/data/universes/wei";
import { createMonitorFrame, createPoller, HOST_DOWN_REST, needsPersonalUse, reasonText } from "../monitors/shared/panel";
import { BREADTH_INDICES, breadthMembers, decode, GMM_CLASSES, GMM_PERIODS, GMM_UNIVERSE, gmmRows, jNum, jStr, queryAt, topMoves, type BreadthMember, type GmmPeriod, type GmmRow, type Json } from "./data";
import type { Mounted } from "./frame";
import { num, type Row } from "../monitors/data/arrow";

export const MARKET_POLL_MS = 60_000;
export const MARKET_REFRESH_MS = 2_000;
const PERSONAL_REST = "Turn on personal-use sources in Settings (unofficial, delayed, never redistributed).";
const DEMO = { lead: "This board has no demo data.", rest: "It shows live data only. Open it outside the demo workspace." };

const div = (cls: string, text?: string): HTMLElement => {
  const el = document.createElement("div");
  el.className = cls;
  if (text !== undefined) el.textContent = text;
  return el;
};
const spanT = (s: string, cls = ""): HTMLElement => {
  const el = document.createElement("span");
  el.textContent = s;
  if (cls !== "") el.className = cls;
  return el;
};
const share = (v: number | null): string => (v === null ? DASH : `${fmtNumber(v * 100, { dp: 0 })}%`);
const spct = (v: number | null, dp = 2): string => (v === null ? DASH : `${fmtSigned(v, dp)}%`);

/** A labelled tile (value plus optional sub line). */
function tile(label: string, value: string, tone: "up" | "down" | "neutral" = "neutral", sub?: string): HTMLElement {
  const el = div("cj-tile");
  el.append(div("cj-tile__label", label), div(`cj-tile__value is-${tone}`, value));
  if (sub !== undefined) el.append(div("cj-tile__sub", sub));
  return el;
}
const toneWord = (v: number | null): "up" | "down" | "neutral" => {
  const t = toneOf(v);
  return t === "up" || t === "down" ? t : "neutral";
};

// ---- BRDTH --------------------------------------------------------------------------------------------------

export interface BreadthState {
  readonly summary: Row | null;
  readonly members: BreadthMember[];
  readonly status: Json;
  readonly personalUse: boolean;
}

export async function readBreadth(ctx: WidgetMountContext, index: string, withMembers: boolean): Promise<BreadthState> {
  const now = Date.now();
  const [s, m] = await Promise.all([
    queryAt(ctx.dataHub, "brdth.summary", index, now).then(decode),
    withMembers ? queryAt(ctx.dataHub, "brdth.members", index, now).then(decode) : Promise.resolve(null),
  ]);
  const row = s.rows[0] ?? null;
  return { summary: row !== null && num(row["members"]) !== null ? row : null, members: m === null ? [] : breadthMembers(m.rows), status: s.status, personalUse: s.personalUse };
}

/** The statement of an answer without readings, or null while the host fetches. */
export function breadthStatement(st: Json): { lead: string; rest: string } | null {
  const reason = jStr(st["reason"]);
  if (needsPersonalUse(reason)) return { lead: "Market breadth needs personal-use sources.", rest: PERSONAL_REST };
  if (st["refreshing"] === true || jStr(st["state"]) === "pending") return null;
  return { lead: "Market breadth is unavailable.", rest: `The source answered: ${reasonText(reason)}. The panel asks again on its own.` };
}

export function breadthTiles(s: Row): HTMLElement {
  const v = (k: string): number | null => num(s[k]);
  const grid = div("cj-tiles");
  const adv = v("advancers") ?? 0;
  const dec = v("decliners") ?? 0;
  grid.append(
    tile("Advancers / decliners", `${adv} / ${dec}`, adv > dec ? "up" : adv < dec ? "down" : "neutral", `${v("unchanged") ?? 0} unchanged of ${v("members") ?? 0}`),
    tile("Net advance ratio", fmtNumber(v("net_advance_ratio"), { dp: 2 }), toneWord(v("net_advance_ratio"))),
    tile("Mean change", spct(v("mean_change_pct")), toneWord(v("mean_change_pct"))),
    tile("Above SMA 20", share(v("above_sma20"))),
    tile("Above SMA 50", share(v("above_sma50"))),
    tile("Above SMA 200", share(v("above_sma200"))),
    tile("New 52W highs / lows", `${v("new_highs_52w") ?? 0} / ${v("new_lows_52w") ?? 0}`),
    tile("New 1M highs / lows", `${v("new_highs_1m") ?? 0} / ${v("new_lows_1m") ?? 0}`),
    tile("Up over 1M / 3M", `${share(v("up_1m"))} / ${share(v("up_3m"))}`),
    tile("Up/down value", fmtNumber(v("up_down_volume"), { dp: 2 })),
    tile("TRIN (Arms)", fmtNumber(v("trin"), { dp: 2 }), "neutral", "below 1: buying pressure"),
  );
  return grid;
}

export function mountBrdth(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  const frame = createMonitorFrame(container, ctx, { className: "cj cj-brdth", label: "Market breadth" });
  const view = div("cj-view");
  frame.content.append(view);
  const mod = (ctx.modifier ?? "").toUpperCase();
  let index: string = (BREADTH_INDICES as readonly string[]).includes(mod) ? mod : "IBOV";
  let table: ReturnType<typeof DataTable<BreadthMember>> | null = null;
  let unmounted = false;
  const seg = Button; // keep import graph small: index picker is a row of buttons
  const buttons = BREADTH_INDICES.map((id) =>
    seg({
      label: id,
      variant: "ghost",
      size: "sm",
      pressed: id === index,
      onClick: () => {
        index = id;
        buttons.forEach((b, i) => b.update({ pressed: BREADTH_INDICES[i] === index }));
        poller.now();
      },
    }),
  );
  frame.setToolbar(buttons.map((b) => b.el));

  const columns: Column<BreadthMember>[] = [
    { id: "ticker", header: "Ticker", width: "72px", value: (m) => m.ticker },
    { id: "name", header: "Name", width: "minmax(120px, 2fr)", value: (m) => m.name },
    { id: "sector", header: "Sector", width: "minmax(90px, 1fr)", value: (m) => m.sector },
    { id: "close", header: "Close", align: "right", value: (m) => m.close, render: (m) => spanT(fmtNumber(m.close, { dp: 2 })) },
    { id: "chg", header: "Chg %", align: "right", value: (m) => m.changePct, render: (m) => spanT(spct(m.changePct)), tone: (m) => toneOf(m.changePct) },
    { id: "p1m", header: "1M %", align: "right", value: (m) => m.perf1m, render: (m) => spanT(spct(m.perf1m, 1)), tone: (m) => toneOf(m.perf1m) },
    { id: "p3m", header: "3M %", align: "right", value: (m) => m.perf3m, render: (m) => spanT(spct(m.perf3m, 1)), tone: (m) => toneOf(m.perf3m) },
    { id: "s50", header: "vs SMA50", align: "right", value: (m) => m.vsSma50, render: (m) => spanT(spct(m.vsSma50, 1)), tone: (m) => toneOf(m.vsSma50) },
    { id: "s200", header: "vs SMA200", align: "right", value: (m) => m.vsSma200, render: (m) => spanT(spct(m.vsSma200, 1)), tone: (m) => toneOf(m.vsSma200) },
    { id: "hl", header: "52W", width: "56px", value: (m) => (m.high52 ? "High" : m.low52 ? "Low" : ""), tone: (m) => (m.high52 ? "up" : m.low52 ? "down" : "neutral") },
  ];

  const poller = createPoller(
    async () => {
      const want = index;
      let st: BreadthState;
      try {
        st = await readBreadth(ctx, want, true);
      } catch {
        if (unmounted) return false;
        frame.showEmpty({ lead: "Market breadth is unavailable.", rest: HOST_DOWN_REST });
        throw new Error("breadth read failed");
      }
      if (unmounted || want !== index) return false;
      const refreshing = st.status["refreshing"] === true;
      if (st.summary === null) {
        const s = breadthStatement(st.status);
        frame.showEmpty(s ?? { lead: `Reading ${want} members…`, rest: "The data host is fetching today's screener." });
        frame.setProvenance({ demo: false, personalUse: false, knownAtMs: null, refreshing });
        return s === null;
      }
      table?.destroy();
      view.replaceChildren();
      table = DataTable<BreadthMember>({ columns, rows: st.members, rowKey: (m) => m.ticker, size: "xs", sort: { columnId: "chg", dir: "desc" } });
      view.append(
        breadthTiles(st.summary),
        block(`${want} members (${st.members.length})`, table.el),
        div("cj-note", "Today's readings from the screener's member snapshot (delayed). Historical advance/decline lines need stored constituent history and are not shown."),
      );
      frame.showEmpty(null);
      frame.setDetail(`${want} · ${jStr(st.status["source"]) ?? "screener"}`);
      frame.setProvenance({ demo: false, personalUse: st.personalUse, knownAtMs: jNum(st.status["known_at_ms"]), refreshing });
      return refreshing;
    },
    { everyMs: MARKET_POLL_MS, refreshMs: MARKET_REFRESH_MS, name: "BRDTH" },
  );
  if (isDemoFrozen()) frame.showEmpty(DEMO);
  else {
    frame.showEmpty({ lead: "Loading market breadth…", rest: "" });
    poller.now();
  }
  return {
    setVisible: (v) => poller.setVisible(v),
    unmount() {
      unmounted = true;
      poller.stop();
      table?.destroy();
      buttons.forEach((b) => b.destroy());
      frame.destroy();
    },
  };
}

// ---- GMM ----------------------------------------------------------------------------------------------------

export async function readGmm(ctx: WidgetMountContext): Promise<{ rows: ReturnType<typeof decodeIndexSnapshot>["rows"]; refreshing: boolean }> {
  return decodeIndexSnapshot(await queryUniverseDataset(ctx.dataHub, DATASET_INDEX_SNAPSHOT, GMM_UNIVERSE, Date.now()));
}

const moveText = (r: GmmRow): string => (r.move === null ? DASH : r.unit === "bp" ? `${fmtSigned(r.move, 0)} bp` : `${fmtSigned(r.move, 2)}%`);

function moverList(rows: readonly GmmRow[]): HTMLElement {
  const list = div("cj-movers");
  for (const r of rows) {
    const li = div(`cj-mover is-${toneWord(r.move)}`);
    li.append(spanT(r.name, "cj-mover__name"), spanT(r.last === null ? DASH : fmtNumber(r.last, { dp: r.last >= 1000 ? 0 : 2 }), "cj-mover__last"), spanT(moveText(r), "cj-mover__move"));
    list.append(li);
  }
  if (rows.length === 0) list.append(div("cj-note", "No move yet."));
  return list;
}

export function mountGmm(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  const frame = createMonitorFrame(container, ctx, { className: "cj cj-gmm", label: "Global macro movers" });
  const view = div("cj-view");
  frame.content.append(view);
  let period: GmmPeriod = "1D";
  let unmounted = false;
  let last: Awaited<ReturnType<typeof readGmm>> | null = null;
  const buttons = GMM_PERIODS.map((p) =>
    Button({
      label: p,
      variant: "ghost",
      size: "sm",
      pressed: p === period,
      onClick: () => {
        period = p;
        buttons.forEach((b, i) => b.update({ pressed: GMM_PERIODS[i] === period }));
        render();
      },
    }),
  );
  frame.setToolbar(buttons.map((b) => b.el));

  function render(): void {
    if (last === null) return;
    const rows = gmmRows(last.rows, period);
    const shown = rows.filter((r) => r.move !== null);
    if (shown.length === 0) {
      const reasons = rows.map((r) => r.reason);
      const off = reasons.length > 0 && reasons.every((r) => needsPersonalUse(r) || r === "MISSING_CREDENTIAL");
      frame.showEmpty(off ? { lead: "Global movers need a source.", rest: `${PERSONAL_REST} FRED (your key) covers part of the board end of day.` } : { lead: "Reading global markets…", rest: "The data host is fetching the board." });
      frame.setProvenance({ demo: false, personalUse: false, knownAtMs: null, refreshing: last.refreshing });
      return;
    }
    const grid = div("cj-gmm__grid");
    for (const c of GMM_CLASSES) {
      const { up, down } = topMoves(rows, c.id, 5);
      const col = div("cj-gmm__class");
      col.append(div("cj-gmm__title", c.label), div("cj-gmm__sub", "Up"), moverList(up), div("cj-gmm__sub", "Down"), moverList(down));
      grid.append(col);
    }
    view.replaceChildren(grid, div("cj-note", `Moves over ${period} (rates in basis points of yield). Delayed or end-of-day levels; "—" where a source has no value yet.`));
    frame.showEmpty(null);
    const known = shown.map((r) => r.knownAtMs).filter((v): v is number => v !== null);
    frame.setDetail(`${shown.length} of ${rows.length} instruments`);
    frame.setProvenance({ demo: false, personalUse: shown.some((r) => r.personalUse), knownAtMs: known.length === 0 ? null : Math.max(...known), refreshing: last.refreshing, ...(shown.some((r) => !r.personalUse) ? { extraTags: ["FRED · end of day *"] } : {}) });
  }

  const poller = createPoller(
    async () => {
      try {
        const res = await readGmm(ctx);
        if (unmounted) return false;
        last = res;
      } catch (err) {
        if (!unmounted && last === null) frame.showEmpty({ lead: "Global movers are unavailable.", rest: HOST_DOWN_REST });
        throw err;
      }
      render();
      return last.refreshing;
    },
    { everyMs: MARKET_POLL_MS, refreshMs: MARKET_REFRESH_MS, name: "GMM" },
  );
  if (isDemoFrozen()) frame.showEmpty(DEMO);
  else {
    frame.showEmpty({ lead: "Loading global movers…", rest: "" });
    poller.now();
  }
  return {
    setVisible: (v) => poller.setVisible(v),
    unmount() {
      unmounted = true;
      poller.stop();
      buttons.forEach((b) => b.destroy());
      frame.destroy();
    },
  };
}

// ---- HOME ---------------------------------------------------------------------------------------------------

export const HOME_LINKS: readonly { code: string; label: string }[] = [
  { code: "WEI", label: "World indices" },
  { code: "GMM", label: "Global movers" },
  { code: "BRDTH", label: "Breadth" },
  { code: "TOP", label: "Top news" },
  { code: "ECO", label: "Economic calendar" },
  { code: "GLCO", label: "Commodities" },
  { code: "CRYP", label: "Crypto" },
  { code: "AL", label: "Alerts" },
];
const HOME_INDICES = ["idx:SPX", "idx:NDX", "idx:DJI", "idx:IBOV", "idx:SX5E", "idx:FTSE", "idx:N225", "idx:HSI"];

export function mountHome(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  const frame = createMonitorFrame(container, ctx, { className: "cj cj-home", label: "Market home" });
  const view = div("cj-view cj-home__view");
  frame.content.append(view);
  let unmounted = false;
  const links = HOME_LINKS.map((l) => Button({ label: l.label, variant: "ghost", size: "sm", title: l.code, onClick: () => ctx.openFunction?.(l.code) }));
  frame.setToolbar(links.map((b) => b.el));

  const sections = { wei: div("cj-home__sec"), gmm: div("cj-home__sec"), brdth: div("cj-home__sec"), news: div("cj-home__sec") };
  view.append(block("World indices", sections.wei), block("Global movers · 1D", sections.gmm), block("Ibovespa breadth", sections.brdth), block("Top headlines", sections.news));

  const poller = createPoller(
    async () => {
      const now = Date.now();
      const [wei, gmm, br, news] = await Promise.allSettled([
        queryUniverseDataset(ctx.dataHub, DATASET_INDEX_SNAPSHOT, WEI_CASH, now).then(decodeIndexSnapshot),
        readGmm(ctx),
        readBreadth(ctx, "IBOV", false),
        queryUniverseDataset(ctx.dataHub, DS_NEWS_BACKLOG, "*", now, { limit: "12" }).then(decodeNewsBacklog),
      ]);
      if (unmounted) return false;
      let refreshing = false;
      let personal = false;
      const known: number[] = [];
      // WEI strip
      if (wei.status === "fulfilled") {
        refreshing ||= wei.value.refreshing;
        const strip = div("cj-tiles");
        for (const id of HOME_INDICES) {
          const r = wei.value.rows.find((x) => x.instrument === id);
          const name = WEI_CASH_INDICES.find((i) => i.id === id)?.name ?? id;
          const chg = r?.last != null && r.prevClose != null && r.prevClose !== 0 ? (r.last / r.prevClose - 1) * 100 : null;
          strip.append(tile(name, r?.last == null ? DASH : fmtNumber(r.last, { dp: 2 }), toneWord(chg), spct(chg)));
          if (r?.last != null) {
            personal ||= r.personalUse;
            if (r.knownAtMs !== null) known.push(r.knownAtMs);
          }
        }
        sections.wei.replaceChildren(strip);
      } else sections.wei.replaceChildren(div("cj-note", "Index levels unavailable."));
      // GMM
      if (gmm.status === "fulfilled") {
        refreshing ||= gmm.value.refreshing;
        const rows = gmmRows(gmm.value.rows, "1D").filter((r) => r.move !== null && r.unit === "%");
        const ranked = [...rows].sort((a, b) => Math.abs(b.move ?? 0) - Math.abs(a.move ?? 0)).slice(0, 8);
        if (ranked.some((r) => r.personalUse)) personal = true;
        sections.gmm.replaceChildren(ranked.length === 0 ? div("cj-note", "No move yet (personal-use sources may be off).") : moverList(ranked));
      } else sections.gmm.replaceChildren(div("cj-note", "Global movers unavailable."));
      // Breadth
      if (br.status === "fulfilled" && br.value.summary !== null) {
        personal ||= br.value.personalUse;
        sections.brdth.replaceChildren(breadthTiles(br.value.summary));
      } else {
        const st = br.status === "fulfilled" ? breadthStatement(br.value.status) : null;
        if (br.status === "fulfilled" && (br.value.status["refreshing"] === true || st === null)) refreshing = true;
        sections.brdth.replaceChildren(div("cj-note", st === null ? "Reading breadth…" : `${st.lead} ${st.rest}`));
      }
      // News
      if (news.status === "fulfilled" && news.value.length > 0) {
        const ol = document.createElement("ol");
        ol.className = "cj-news";
        for (const n of news.value.slice(0, 12)) {
          const li = document.createElement("li");
          li.append(spanT(new Date(n.publishedMs).toISOString().slice(11, 16), "cj-news__date"), spanT(n.headline, "cj-news__headline"), spanT(n.source, "cj-news__source"));
          ol.append(li);
        }
        sections.news.replaceChildren(ol);
      } else sections.news.replaceChildren(div("cj-note", "No headline yet. Open TOP to see the news sources."));
      frame.showEmpty(null);
      frame.setProvenance({ demo: false, personalUse: personal, knownAtMs: known.length === 0 ? null : Math.max(...known), refreshing });
      return refreshing;
    },
    { everyMs: MARKET_POLL_MS, refreshMs: 5_000, name: "HOME" },
  );
  if (isDemoFrozen()) frame.showEmpty(DEMO);
  else poller.now();
  return {
    setVisible: (v) => poller.setVisible(v),
    unmount() {
      unmounted = true;
      poller.stop();
      links.forEach((b) => b.destroy());
      frame.destroy();
    },
  };
}
