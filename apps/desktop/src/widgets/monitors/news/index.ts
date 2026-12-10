// TOP / N: news with intelligence filters (SPEC-0021 §4.8, Amendment A4). Headlines come from the host's
// `news.backlog` (C6, SPEC-0032 official feeds) and `news.sources` (per-feed health) through the pack's DEMO
// adapter; the UI never fetches. A4: a DOM `DataTable` replaces the Perspective grid (≤ 500 rows), polling
// replaces the `news:stream:<CHANNEL>` topics, and saved feeds / searches, translation and AI rows are not
// in v1. Severity is deterministic (severity.ts). Text only: headlines and summaries are never parsed as HTML.
import type { WidgetMountContext } from "../../../registry/contracts";
import { classifyFreshness } from "../../../shell/FreshnessBadge";
import { Button } from "../../../ui/Button";
import { Chip } from "../../../ui/Chip";
import { DataTable, type Column } from "../../../ui/DataTable";
import { DemoBadge } from "../../../ui/DemoBadge";
import { EmptyState } from "../../../ui/EmptyState";
import { PanelToolbar } from "../../../ui/PanelToolbar";
import { Select } from "../../../ui/Select";
import { Tabs } from "../../../ui/Tabs";
import { TextInput } from "../../../ui/TextInput";
import { h } from "../../../ui/types";
import { DS_NEWS_BACKLOG, DS_NEWS_SECURITY, DS_NEWS_SOURCES, decodeNewsBacklog, decodeNewsSecurity, decodeNewsSources, type NewsRow, type NewsSourceRow } from "../data/batch-b";
import { hostSymbol } from "../../derivs/shared";
import { queryUniverseDataset } from "../data/datasets";
import { DEMO_INSTANT_ISO, DEMO_INSTANT_MS, withDemoFallback } from "../data/demo";
import { NEWS_REGIONS, NEWS_TABS, matchesQuery, newsTime, severityOf, tabForModifier, tickerCell, type NewsRegionChoice, type NewsTab, type Severity } from "./severity";

export const NEWS_POLL_MS = 30_000;
export const NEWS_REFRESH_POLL_MS = 2_000;
export const NEWS_LIMIT = 500;
export const NEWS_NO_MATCH_LEAD = "No headlines match.";
export const NEWS_NO_MATCH_REST = "Widen the filters or clear the search.";
export const NEWS_HOST_LEAD = "Headlines are unavailable.";
export const NEWS_HOST_REST = "The Sentinel host did not answer; the feed asks again on its own.";
const DEMO_NOTE = "Demo data: deterministic fixture, not news";
const PERSONAL_NOTE = "Personal use: official press feeds, links only, never redistributed";

type Coverage = "all" | "linked";

interface FeedRow {
  readonly item: NewsRow;
  readonly severity: Severity;
  /** 1-based position in the shown feed (the v2 rank column). */
  readonly rank: number;
}

export function mountNews(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = withDemoFallback(ctx.dataHub);
  const isN = ctx.commandCode.toUpperCase() === "N";
  const figi = isN ? ctx.canonicalFigi : undefined;
  // N also asks the host for stories about the linked security (SPEC-0021 A7: Yahoo, personal use).
  const secSymbol = isN ? hostSymbol(ctx.symbolDisplay) : null;

  let tab: NewsTab = tabForModifier(ctx.modifier);
  let region: NewsRegionChoice = "All regions";
  let coverage: Coverage = figi !== undefined ? "linked" : "all";
  let query = "";
  let items: NewsRow[] = [];
  let pending: NewsRow[] | null = null;
  let sources: NewsSourceRow[] = [];
  let paused = false;
  let demo = false;
  let refreshing = false;
  let hostError = false;
  let loaded = false;
  let visible = true;
  let unmounted = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let seq = 0;
  let selected: string | undefined;
  let story: string | undefined;
  let lastFresh = "";
  const read = new Set<string>();
  const parts: { destroy(): void }[] = [];
  const keep = <T extends { destroy(): void }>(c: T): T => {
    parts.push(c);
    return c;
  };

  const root = h("div", "mon mon-news");
  root.tabIndex = 0;
  root.setAttribute("aria-label", isN ? "News" : "Top news");

  // ---- toolbar and intelligence row ----------------------------------------------------------------------
  const translate = keep(Button({ label: "Translate", variant: "ghost", size: "sm", disabled: true, title: "Translation arrives with the AI copilot", onClick: () => undefined }));
  const chips = h("span", "mon-news__chips");
  const refreshBtn = keep(Button({ icon: "refresh", iconOnly: true, variant: "ghost", size: "sm", title: "Refresh (R)", onClick: () => void refresh() }));
  const toolbar = keep(PanelToolbar({ left: [translate.el, chips], right: [refreshBtn.el] }));

  const search = keep(
    TextInput({
      value: "",
      placeholder: "Search headlines, tickers, topics",
      size: "sm",
      label: "Search headlines",
      onInput: (v) => {
        query = v;
        render();
      },
      onCommit: () => void refresh(),
      onCancel: () => {
        query = "";
        search.update({ value: "" });
        render();
        root.focus({ preventScroll: true });
      },
    }),
  );
  const tabs = keep(
    Tabs({
      items: NEWS_TABS.map((t) => ({ id: t, label: t })),
      activeId: tab,
      size: "function",
      onSelect: (id) => setTab(id as NewsTab),
    }),
  );
  const regionSelect = keep(
    Select<NewsRegionChoice>({
      options: NEWS_REGIONS.map((r) => ({ value: r, label: r })),
      value: region,
      label: "Region",
      onChange: (v) => {
        region = v;
        void refresh();
      },
    }),
  );
  const coverageSelect = keep(
    Select<Coverage>({
      options: [
        { value: "all", label: "All coverage" },
        ...(figi !== undefined ? [{ value: "linked" as const, label: "Linked security" }] : []),
      ],
      value: coverage,
      label: "Coverage",
      onChange: (v) => {
        coverage = v;
        void refresh();
      },
    }),
  );
  const intel = h("div", "mon-news__intel");
  intel.append(search.el, regionSelect.el, coverageSelect.el);

  const feedHead = h("div", "mon-news__feedhead");
  const feedCount = h("span", "mon-news__count");
  const pausedChip = h("span", "mon-tag mon-tag--warn");
  pausedChip.hidden = true;
  const pauseBtn = keep(Button({ label: "Pause", variant: "ghost", size: "sm", title: "Pause (Space)", onClick: () => togglePause() }));
  const refresh2 = keep(Button({ label: "Refresh", variant: "ghost", size: "sm", onClick: () => void refresh() }));
  feedHead.append(feedCount, pausedChip, pauseBtn.el, refresh2.el);

  // ---- feed and story pane -------------------------------------------------------------------------------
  let newestHot: string | undefined;
  // Live QA (owner report): no rank or dot columns, the real source name, one time format, and the
  // headline takes the remaining width. The Ticker column only shows when a row carries a ticker.
  const headlineCol: Column<FeedRow> = {
    id: "headline",
    header: "Headline",
    width: "minmax(0, 1fr)",
    className: "ui-table__td--prose",
    value: (r) => r.item.headline,
    render: (r) => {
      const el = h("span", `mon-news__headline sev-${r.severity}${read.has(r.item.id) ? " is-read" : ""}`, r.item.headline);
      el.title = r.item.headline;
      return el;
    },
  };
  const tickerCol: Column<FeedRow> = { id: "ticker", header: "Ticker", width: "72px", className: "mon-news__meta", value: (r) => tickerCell(r.item.tickers) };
  const sourceCol: Column<FeedRow> = {
    id: "source",
    header: "Source",
    width: "minmax(64px, 120px)",
    className: "mon-news__meta",
    value: (r) => r.item.source || r.item.sourceClass,
    render: (r) => {
      const el = h("span", "mon-news__src", r.item.source || r.item.sourceClass);
      el.title = r.item.sourceClass !== "" && r.item.sourceClass !== r.item.source ? `${r.item.source} · ${r.item.sourceClass}` : r.item.source;
      return el;
    },
  };
  const timeCol: Column<FeedRow> = {
    id: "time",
    header: "Time",
    align: "right",
    width: "52px",
    className: "mon-news__meta",
    value: (r) => r.item.publishedMs,
    render: (r) => {
      const el = h("span", "", newsTime(r.item.publishedMs, nowMs()));
      el.title = new Date(r.item.publishedMs).toLocaleString();
      return el;
    },
  };
  let columns: Column<FeedRow>[] = [headlineCol, sourceCol, timeCol];
  const columnsFor = (rows: readonly FeedRow[]): Column<FeedRow>[] =>
    rows.some((r) => r.item.tickers.length > 0) ? [headlineCol, tickerCol, sourceCol, timeCol] : [headlineCol, sourceCol, timeCol];

  const table = keep(
    DataTable<FeedRow>({
      columns,
      rows: [],
      rowKey: (r) => r.item.id,
      size: "xs",
      sort: { columnId: "time", dir: "desc" },
      // v2: the lead story (newest unread high-severity headline) sits on the highlight fill.
      rowClass: (r) => (r.item.id === newestHot ? "mon-news__row--lead" : undefined),
      onSelect: (key) => {
        selected = key;
        table.update({ selectedKey: key });
      },
      onActivate: (key) => openStory(key),
    }),
  );
  const empty = h("div", "mon-empty");
  empty.hidden = true;
  const feed = h("div", "mon-news__feed");
  feed.append(table.el, empty);
  const storyPane = h("aside", "mon-news__story");
  storyPane.hidden = true;
  const body = h("div", "mon-body mon-news__body");
  body.append(feed, storyPane);

  const footer = h("div", "mon-footer");
  const footerDetail = h("span", "mon-footer__detail");
  const footerTags = h("span", "mon-footer__tags");
  footer.append(footerDetail, footerTags);

  const tabsRow = h("div", "mon-news__tabs");
  tabsRow.append(tabs.el);
  root.append(toolbar.el, intel, tabsRow, feedHead, body, footer);
  container.append(root);

  // ---- logic ---------------------------------------------------------------------------------------------
  const nowMs = (): number => (demo ? DEMO_INSTANT_MS : Date.now());
  const coverageSet = (): ReadonlySet<string> => (figi !== undefined ? new Set([figi]) : new Set());

  const visibleRows = (): FeedRow[] => {
    const cov = coverageSet();
    return items
      .filter((i) => (tab === "All" ? true : i.category === tab))
      .filter((i) => (region === "All regions" ? true : i.region === region))
      .filter((i) => (coverage === "linked" && figi !== undefined ? i.figis.includes(figi) : true))
      .filter((i) => matchesQuery(i, query))
      .map((item, k) => ({ item, severity: severityOf(item, cov), rank: k + 1 }));
  };

  let emptyState: ReturnType<typeof EmptyState> | undefined;
  const showEmpty = (lead: string | null, rest = ""): void => {
    emptyState?.destroy();
    emptyState = undefined;
    empty.hidden = lead === null;
    table.el.hidden = lead !== null;
    if (lead === null) return;
    emptyState = EmptyState({ lead, rest });
    empty.replaceChildren(emptyState.el);
  };

  const renderChips = (): void => {
    const list: HTMLElement[] = [];
    const add = (text: string, clear: () => void): void => {
      const c = Chip({ text, kind: "tag", onRemove: clear });
      list.push(c.el);
    };
    if (tab !== "All") add(tab, () => setTab("All"));
    if (region !== "All regions")
      add(region, () => {
        region = "All regions";
        regionSelect.update({ value: region });
        void refresh();
      });
    if (coverage === "linked")
      add("Linked security", () => {
        coverage = "all";
        coverageSelect.update({ value: coverage });
        void refresh();
      });
    chips.replaceChildren(...list);
  };

  const renderStory = (): void => {
    const it = story === undefined ? undefined : items.find((i) => i.id === story);
    storyPane.hidden = it === undefined;
    if (it === undefined) {
      storyPane.replaceChildren();
      return;
    }
    const head = h("div", "mon-news__story-head");
    const close = h("button", "mon-link", "Close");
    close.type = "button";
    close.addEventListener("click", () => closeStory());
    head.append(h("span", "mon-muted", `${it.source} · ${new Date(it.publishedMs).toISOString().slice(0, 16).replace("T", " ")} UTC`), close);
    const title = h("h3", "mon-news__story-title", it.headline);
    const tickers = h("div", "mon-news__story-tickers");
    it.tickers.forEach((t, i) => {
      const f = it.figis[i];
      const chip = Chip({ text: t, kind: "code", ...(f !== undefined ? { onClick: () => ctx.onNavigateSymbol(f, t) } : {}) });
      tickers.append(chip.el);
    });
    const parts2: HTMLElement[] = [head, title, tickers];
    if (it.summary !== null && it.summary !== "" && it.summary.trim() !== it.headline.trim()) parts2.push(h("p", "mon-news__story-summary", it.summary));
    if (it.url !== null) {
      if (it.url.startsWith("https://") && ctx.openExternalUrl !== undefined) {
        const open = h("button", "mon-link", "Open source");
        open.type = "button";
        const url = it.url;
        open.addEventListener("click", () => ctx.openExternalUrl?.(url));
        parts2.push(open);
      } else {
        const u = h("input", "mon-news__url");
        u.readOnly = true;
        u.value = it.url;
        parts2.push(u);
      }
    }
    const meta = [it.category, it.region ?? "", it.exportClass === "personal_use" ? "Personal use" : "", it.attribution ?? ""].filter((x) => x !== "");
    parts2.push(h("div", "mon-muted", meta.join(" · ")));
    storyPane.replaceChildren(...parts2);
  };

  const renderFooter = (): void => {
    const tags: HTMLElement[] = [];
    if (demo) tags.push(DemoBadge().el);
    else {
      if (items.some((i) => i.exportClass === "personal_use")) {
        const t = h("span", "mon-tag mon-tag--personal", "Personal use");
        t.title = PERSONAL_NOTE;
        tags.push(t);
      }
      if (refreshing) tags.push(h("span", "mon-tag mon-tag--muted", "Refreshing…"));
    }
    footerTags.replaceChildren(...tags);
    if (demo) {
      footerDetail.textContent = DEMO_NOTE;
      return;
    }
    const ok = sources.filter((s) => s.state === "ok").length;
    const failing = sources.filter((s) => s.state === "failing");
    const off = sources.filter((s) => s.state === "off").length;
    const bits = [`${ok} of ${sources.length} feeds ok`];
    if (failing.length > 0) bits.push(`failing: ${failing.map((s) => s.provider).join(", ")}`);
    if (off > 0) bits.push(`${off} off`);
    footerDetail.textContent = bits.join(" · ");
    footerDetail.title = sources.map((s) => `${s.provider} (${s.channel}): ${s.state}${s.reason !== null ? ` — ${s.reason}` : ""} · ${s.items} items`).join("\n");
  };

  const reportFreshness = (): void => {
    let meta: Parameters<WidgetMountContext["onFreshnessChange"]>[0] | null = null;
    if (demo) meta = { code: "*", sourceProvider: "demo", updatedAtUtc: DEMO_INSTANT_ISO, entitlementNote: DEMO_NOTE };
    else {
      const last = Math.max(0, ...sources.map((s) => s.lastOkMs ?? 0));
      if (last > 0) {
        const personal = sources.some((s) => s.personalUse && s.state === "ok");
        // Official feeds publish minutes to hours apart: a silent stream is `S` only after the recent window.
        meta = {
          code: classifyFreshness(Date.now() - last),
          sourceProvider: "official feeds",
          updatedAtUtc: new Date(last).toISOString(),
          ...(personal ? { entitlementNote: PERSONAL_NOTE } : {}),
        };
      }
    }
    if (meta === null) return;
    const sig = JSON.stringify(meta);
    if (sig === lastFresh) return;
    lastFresh = sig;
    ctx.onFreshnessChange(meta);
  };

  function render(): void {
    if (unmounted) return;
    const rows = visibleRows();
    newestHot = rows.find((r) => r.severity >= 2 && !read.has(r.item.id))?.item.id;
    columns = columnsFor(rows);
    table.update({ columns, rows, ...(selected !== undefined ? { selectedKey: selected } : {}) });
    feedCount.textContent = `Main feed · ${rows.length} items`;
    if (hostError && items.length === 0) showEmpty(NEWS_HOST_LEAD, NEWS_HOST_REST);
    else if (loaded && rows.length === 0) showEmpty(NEWS_NO_MATCH_LEAD, NEWS_NO_MATCH_REST);
    else showEmpty(null);
    const fresh = pending === null ? 0 : pending.filter((p) => !items.some((i) => i.id === p.id)).length;
    pausedChip.hidden = !paused;
    pausedChip.textContent = `Paused · ${fresh} new`;
    pauseBtn.update({ label: paused ? "Resume" : "Pause" });
    renderChips();
    renderStory();
    renderFooter();
    reportFreshness();
  }

  const params = (): Record<string, string> => {
    const p: Record<string, string> = { limit: String(NEWS_LIMIT) };
    if (tab !== "All") p["category"] = tab;
    if (region !== "All regions") p["region"] = region;
    if (coverage === "linked" && figi !== undefined) p["coverage"] = figi;
    if (query.trim() !== "") p["query"] = query.trim();
    return p;
  };

  const load = async (): Promise<void> => {
    const mine = ++seq;
    const now = Date.now();
    try {
      const buf = await queryUniverseDataset(hub, DS_NEWS_BACKLOG, "*", now, params());
      if (mine !== seq || unmounted) return;
      demo = hub.isDemoBuffer(buf);
      const merged = decodeNewsBacklog(buf);
      let secSource: NewsSourceRow | null = null;
      let secRefreshing = false;
      if (secSymbol !== null && !demo) {
        try {
          const p: Record<string, string> = { limit: String(NEWS_LIMIT) };
          if (figi !== undefined) p["figi"] = figi;
          const sec = decodeNewsSecurity(await queryUniverseDataset(hub, DS_NEWS_SECURITY, secSymbol, now, p));
          const seen = new Set(merged.map((i) => i.id));
          for (const r of sec.rows) if (!seen.has(r.id)) merged.push(r);
          secSource = sec.source;
          secRefreshing = sec.refreshing || sec.source?.state === "pending";
        } catch {
          secSource = null;
        }
        if (mine !== seq || unmounted) return;
      }
      const next = merged.sort((a, b) => b.publishedMs - a.publishedMs || (a.id < b.id ? -1 : 1));
      if (paused && loaded) pending = next;
      else {
        items = next;
        pending = null;
      }
      hostError = false;
      loaded = true;
      try {
        const s = decodeNewsSources(await queryUniverseDataset(hub, DS_NEWS_SOURCES, "*", now));
        sources = s.rows;
        refreshing = s.refreshing;
      } catch {
        sources = [];
        refreshing = false;
      }
      if (secSource !== null) sources = [...sources, secSource];
      refreshing = refreshing || secRefreshing;
    } catch {
      if (mine !== seq) return;
      hostError = true;
      loaded = true;
    }
    render();
  };

  const schedule = (): void => {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
    if (unmounted || !visible || demo) return;
    timer = setTimeout(() => void load().then(schedule), refreshing ? NEWS_REFRESH_POLL_MS : NEWS_POLL_MS);
  };

  async function refresh(): Promise<void> {
    if (paused && pending !== null) {
      items = pending;
      pending = null;
    }
    await load();
    schedule();
  }

  function setTab(t: NewsTab): void {
    tab = t;
    tabs.update({ activeId: tab });
    void refresh();
  }

  function togglePause(): void {
    paused = !paused;
    if (!paused && pending !== null) {
      items = pending;
      pending = null;
    }
    render();
  }

  function openStory(key: string): void {
    story = key;
    selected = key;
    read.add(key);
    render();
  }

  function closeStory(): void {
    story = undefined;
    render();
    root.focus({ preventScroll: true });
  }

  const onKey = (ev: KeyboardEvent): void => {
    const target = ev.target as HTMLElement | null;
    if (target !== null && (target.tagName === "INPUT" || target.tagName === "TEXTAREA")) return;
    let handled = true;
    if (ev.key === "Escape") {
      if (story === undefined) return;
      closeStory();
    } else if (ev.key === "/") search.input.focus();
    else if (ev.key === " ") togglePause();
    else if (ev.key === "r" || ev.key === "R") void refresh();
    else if (ev.key === "Enter" && selected !== undefined) openStory(selected);
    else if (/^[1-9]$/.test(ev.key) && !ev.ctrlKey && !ev.altKey && !ev.metaKey) {
      const t = NEWS_TABS[Number(ev.key) - 1];
      if (t !== undefined) setTab(t);
    } else handled = false;
    if (handled) {
      ev.preventDefault();
      ev.stopPropagation();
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
      emptyState?.destroy();
      for (const p of parts) p.destroy();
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
