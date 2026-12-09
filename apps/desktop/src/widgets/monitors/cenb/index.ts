// CENB: central bank monitor (SPEC-0021 §4.10, Amendment A3). BCB, Fed and ECB from the host's
// `cb.metrics` (BCB SGS + Focus, FRED BYOK, ECB via DBnomics), `cb.decisions` (derived from the policy-rate
// series), `cb.calendar` (curated official schedule) and `cb.forecasts`, plus `news.backlog` channel
// `cb.<bank>`, through the pack's DEMO adapter. A missing series shows "—" with its provenance; nothing is
// invented. Kalshi (market-implied path), members, speeches and publications are not in v1 (A3).
import type { WidgetMountContext } from "../../../registry/contracts";
import { getLogger } from "../../../telemetry/logger";
import { DataTable, type Column } from "../../../ui/DataTable";
import { DemoBadge } from "../../../ui/DemoBadge";
import { EmptyState } from "../../../ui/EmptyState";
import { DASH, fmtNumber } from "../../../ui/format";
import { KeyValue, type KeyValueRow } from "../../../ui/KeyValue";
import { Select } from "../../../ui/Select";
import { Statement } from "../../../ui/Statement";
import { Tabs } from "../../../ui/Tabs";
import { TreeNav } from "../../../ui/TreeNav";
import { h } from "../../../ui/types";
import {
  CB_BANKS,
  DS_CB_CALENDAR,
  DS_CB_DECISIONS,
  DS_CB_FORECASTS,
  DS_CB_METRICS,
  DS_NEWS_BACKLOG,
  decodeCbCalendar,
  decodeCbDecisions,
  decodeCbForecasts,
  decodeCbMetrics,
  decodeNewsBacklog,
  type CbBank,
  type CbDecision,
  type CbEvent,
  type CbForecast,
  type CbMetric,
  type NewsRow,
} from "../data/batch-b";
import { queryUniverseDataset } from "../data/datasets";
import { DEMO_INSTANT_ISO, DEMO_INSTANT_MS, withDemoFallback } from "../data/demo";
import {
  BANK_LABEL,
  BANK_TZ,
  FORECAST_SOURCE,
  bankForModifier,
  daysTo,
  forecastGrid,
  forecastLabel,
  lastDecision,
  localDateTime,
  metric,
  missingReason,
  nextBank,
  nextDecision,
  realRate,
  sinceDate,
  type ForecastRowId,
} from "./model";

const log = getLogger("widgets.monitors");

export const CENB_POLL_MS = 300_000;
/** Re-ask cadence after a failed answer (the host may still be starting). */
export const CENB_ERROR_POLL_MS = 10_000;
export const CENB_REFRESH_POLL_MS = 3_000;
export const CENB_HOST_LEAD = "Central bank data is unavailable.";
export const CENB_HOST_REST = "The Sentinel host did not answer; CENB asks again on its own.";
const DEMO_NOTE = "Demo data: deterministic fixture, not official data";

interface BankData {
  metrics: CbMetric[];
  instrument: string | null;
  decisions: CbDecision[];
  calendar: CbEvent[];
  forecasts: CbForecast[];
  refreshing: boolean;
}

type View = "overview" | "decisions" | "calendar" | "operations" | "expectations" | "forecasts" | "press" | "na";
type Tab = "events" | "news" | "all";

const NAV: { id: string; label: string; section: string; view: View }[] = [
  { id: "overview", label: "Overview", section: "Policy", view: "overview" },
  { id: "decisions", label: "Decisions history", section: "Policy", view: "decisions" },
  { id: "statements", label: "Statements & minutes", section: "Policy", view: "press" },
  { id: "calendar", label: "Calendar", section: "Policy", view: "calendar" },
  { id: "members", label: "Members", section: "Policy", view: "na" },
  { id: "omo", label: "Open market operations", section: "Operations", view: "operations" },
  { id: "balance", label: "Balance sheet", section: "Operations", view: "operations" },
  { id: "liquidity", label: "Liquidity & reserves", section: "Operations", view: "operations" },
  { id: "fx", label: "FX reference rates", section: "Operations", view: "operations" },
  { id: "survey", label: "Survey expectations", section: "Expectations", view: "expectations" },
  { id: "implied", label: "Market-implied path", section: "Expectations", view: "na" },
  { id: "forecasts", label: "Forecasts", section: "Expectations", view: "forecasts" },
  { id: "press", label: "Press releases", section: "Documents", view: "press" },
  { id: "speeches", label: "Speeches", section: "Documents", view: "na" },
  { id: "publications", label: "Publications", section: "Documents", view: "na" },
];
const SECTIONS = ["Policy", "Operations", "Expectations", "Documents"];

const RELATED: readonly [string, string, string?][] = [
  ["WIRP", "Rate probabilities"],
  ["MECO", "Macro economics"],
  ["ECAL", "Economic calendar"],
  ["GC", "Curves"],
  ["FX", "Currency"],
  ["N", "Central-bank news", "CB"],
];

function hostCode(err: unknown): string {
  if (typeof err === "object" && err !== null) {
    const e = err as { kind?: unknown; detail?: { code?: unknown }; message?: unknown };
    if (e.kind === "host" && typeof e.detail?.code === "string") return e.detail.code;
    if (typeof e.kind === "string") return e.kind;
    if (typeof e.message === "string") return e.message.slice(0, 80);
  }
  return "unknown";
}

const fmtPct = (v: number | null, dp = 2): string => (v === null ? DASH : `${fmtNumber(v, { dp })}%`);
const fmtBp = (v: number | null): string => (v === null ? DASH : v === 0 ? "0" : `${v > 0 ? "+" : ""}${fmtNumber(v, { dp: 0 })}`);

export function mountCenb(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = withDemoFallback(ctx.dataHub);
  let bank: CbBank = bankForModifier(ctx.modifier);
  let navId = "overview";
  let tab: Tab = "events";
  const data = new Map<CbBank, BankData>();
  let news: NewsRow[] = [];
  let demo = false;
  let hostError: string | null = null;
  let visible = true;
  let unmounted = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let seq = 0;
  let lastFresh = "";
  const parts: { destroy(): void }[] = [];
  const transient: { destroy(): void }[] = [];
  const keep = <T extends { destroy(): void }>(c: T): T => {
    parts.push(c);
    return c;
  };
  const temp = <T extends { destroy(): void }>(c: T): T => {
    transient.push(c);
    return c;
  };

  const root = h("div", "mon mon-cenb");
  root.tabIndex = 0;
  root.setAttribute("aria-label", "Central bank monitor");

  const header = h("div", "mon-cenb__header");
  const bankSelect = keep(
    Select<CbBank>({
      options: CB_BANKS.map((b) => ({ value: b, label: BANK_LABEL[b] })),
      value: bank,
      label: "Bank",
      onChange: (b) => setBank(b),
    }),
  );
  const headInfo = h("span", "mon-cenb__headinfo");
  header.append(bankSelect.el, headInfo);

  const nav = keep(
    TreeNav({
      sections: SECTIONS.map((s) => ({ id: s, label: s, items: NAV.filter((n) => n.section === s).map((n) => ({ id: n.id, label: n.label })) })),
      activeId: navId,
      onSelect: (id) => {
        navId = id;
        nav.update({ activeId: id });
        render();
      },
    }),
  );
  const navCol = h("nav", "mon-cenb__nav");
  navCol.append(nav.el);
  const center = h("div", "mon-cenb__center");
  const main = h("div", "mon-cenb__main");
  const tabs = keep(
    Tabs({
      items: [
        { id: "events", label: "Events" },
        { id: "news", label: "News" },
        { id: "research", label: "Research", disabled: true },
        { id: "speeches", label: "Speeches", disabled: true },
        { id: "all", label: "All banks" },
      ],
      activeId: tab,
      size: "function",
      onSelect: (id) => {
        tab = id as Tab;
        tabs.update({ activeId: tab });
        if (tab === "all") void loadAll();
        render();
      },
    }),
  );
  const tabBody = h("div", "mon-cenb__tabbody");
  center.append(main, tabs.el, tabBody);
  const rail = h("aside", "mon-cenb__rail");
  const body = h("div", "mon-body mon-cenb__body");
  body.append(navCol, center, rail);
  const footer = h("div", "mon-footer");
  const footerDetail = h("span", "mon-footer__detail");
  const footerTags = h("span", "mon-footer__tags");
  footer.append(footerDetail, footerTags);
  root.append(header, body, footer);
  container.append(root);

  // ---- related functions rail ----------------------------------------------------------------------------
  const renderRail = (): void => {
    const items: HTMLElement[] = [h("div", "mon-cenb__rail-title", "Related functions")];
    const add = (code: string, label: string, modifier?: string): void => {
      const b = h("button", "mon-cenb__fn");
      b.type = "button";
      b.append(h("span", "mon-tag", code), h("span", "", label));
      b.addEventListener("click", () => ctx.openFunction?.(code, modifier !== undefined ? { modifier } : undefined));
      items.push(b);
    };
    for (const [code, label, mod] of RELATED) add(code, label, mod);
    for (const b of CB_BANKS) if (b !== bank) add("CENB", `${BANK_LABEL[b]} monitor`, b);
    rail.replaceChildren(...items);
  };

  const nowMs = (): number => (demo ? DEMO_INSTANT_MS : Date.now());
  const cur = (): BankData | undefined => data.get(bank);

  const metricValue = (m: CbMetric | undefined, dp = 2): string | HTMLElement => {
    if (m === undefined) return DASH;
    if (m.value === null) {
      const el = h("span", "mon-muted", DASH);
      el.title = missingReason(m.reason, bank);
      return el;
    }
    const unit = m.unit.startsWith("%") ? m.unit.replace(/^%/, "%") : ` ${m.unit}`;
    const el = h("span", "", m.unit.startsWith("%") ? `${fmtNumber(m.value, { dp })}${unit}` : `${fmtNumber(m.value, { dp })}${unit}`);
    // A value older than 90 days says so next to it (for example a source that stopped updating).
    if (m.date !== null && nowMs() - Date.parse(m.date) > 90 * 86_400_000) el.append(h("span", "mon-muted", ` (${m.date.slice(0, 7)})`));
    el.title = [m.label, m.date !== null ? `as of ${m.date}` : "", m.source ?? ""].filter((x) => x !== "").join(" · ");
    return el;
  };
  const mrow = (key: string, label?: string, dp = 2): KeyValueRow => {
    const m = metric(cur()?.metrics ?? [], key);
    return { key: label ?? m?.label ?? key, value: metricValue(m, dp) };
  };

  const renderHeader = (): void => {
    const d = cur();
    const policy = metric(d?.metrics ?? [], "policy_rate");
    const lower = metric(d?.metrics ?? [], "policy_lower");
    const next = nextDecision(d?.calendar ?? [], nowMs());
    const since = sinceDate(d?.decisions ?? []);
    const value =
      policy?.value == null ? DASH : lower?.value != null ? `${fmtNumber(lower.value, { dp: 2 })}–${fmtNumber(policy.value, { dp: 2 })}%` : fmtPct(policy.value);
    const nd = next === undefined ? null : localDateTime(next.atMs, BANK_TZ[bank]);
    headInfo.replaceChildren(
      h("span", "mon-cenb__instrument", d?.instrument ?? policy?.label ?? ""),
      h("span", "mon-cenb__rate", value),
      h("span", "mon-muted", since !== undefined ? `since ${since}` : ""),
      h("span", "mon-muted", nd !== null ? `Next decision ${nd.date} ${nd.time}` : "Next decision —"),
    );
  };

  const kv = (title: string, rows: KeyValueRow[]): HTMLElement => temp(KeyValue({ groups: [{ title, rows }], dense: true })).el;

  const overview = (): HTMLElement[] => {
    const d = cur();
    const last = lastDecision(d?.decisions ?? []);
    const next = nextDecision(d?.calendar ?? [], nowMs());
    const nd = next === undefined ? null : localDateTime(next.atMs, BANK_TZ[bank]);
    const lastRows: KeyValueRow[] = [
      { key: "Date", value: last?.date ?? DASH },
      {
        key: "Policy rate",
        value: last === undefined ? DASH : last.lower !== null && last.upper !== null ? `${fmtNumber(last.lower, { dp: 2 })}–${fmtNumber(last.upper, { dp: 2 })}%` : fmtPct(last.rate),
      },
      { key: "Change (bp)", value: fmtBp(last?.changeBp ?? null), tone: last === undefined || last.changeBp === 0 ? "neutral" : last.changeBp > 0 ? "up" : "down" },
      { key: "Vote", value: last?.vote ?? DASH },
      { key: bank === "FED" ? "IORB rate" : "Deposit rate", value: fmtPct(last?.deposit ?? null) },
      { key: "Lending rate", value: fmtPct(last?.lending ?? null) },
    ];
    const nextRows: KeyValueRow[] = [
      { key: "Date", value: nd?.date ?? DASH },
      { key: "Time", value: nd?.time ?? DASH },
      { key: "Days to go", value: next === undefined ? DASH : String(daysTo(next.atMs, nowMs())) },
      { key: "Survey median", value: bank === "BCB" ? metricValue(metric(d?.metrics ?? [], "exp_policy")) : DASH },
      { key: "Market-implied", value: DASH },
    ];
    const split = h("div", "mon-cenb__split");
    // `cb.decisions` is derived from the policy-rate series, so it lists rate changes; holds are not visible.
    split.append(kv("Last rate change", lastRows), kv("Next decision", nextRows));
    const split2 = h("div", "mon-cenb__split");
    split2.append(operationsBlock(), expectationsBlock());
    const blocks: HTMLElement[] = [split, split2, forecastBlock()];
    const metrics = d?.metrics ?? [];
    if (metrics.length > 0 && metrics.every((m) => m.value === null)) {
      const reasons = [...new Set(metrics.map((m) => missingReason(m.reason, bank)))];
      blocks.unshift(temp(Statement({ lead: `No ${BANK_LABEL[bank]} data yet.`, rest: reasons.join("; "), size: "sm" })).el);
    }
    return blocks;
  };

  const operationsBlock = (): HTMLElement =>
    kv("Operations", [
      mrow("balance_sheet", "Balance sheet total", 0),
      ...(bank === "FED" ? [mrow("repo_facility", "Reverse repo facility", 1)] : []),
      ...(bank === "BCB" ? [mrow("reserves", "International reserves", 1)] : []),
      mrow("effective_rate", "Effective overnight rate"),
      ...(bank === "ECB" ? [mrow("mro_rate", "Main refinancing rate"), mrow("lending_rate", "Marginal lending rate")] : []),
      mrow("fx_ref", "FX reference rate", 4),
    ]);

  const expectationsBlock = (): HTMLElement =>
    kv("Expectations", [
      mrow("exp_cpi", "Inflation expectation (12m)"),
      mrow("exp_policy", "Policy rate expectation (end-year)"),
      mrow("cpi_yoy", "CPI y/y"),
      ...(bank === "FED" ? [mrow("core_pce_yoy", "Core PCE y/y"), mrow("unemployment", "Unemployment")] : []),
    ]);

  const forecastBlock = (): HTMLElement => {
    const grid = forecastGrid(cur()?.forecasts ?? [], nowMs());
    type G = (typeof grid.rows)[number];
    const cols: Column<G>[] = [
      { id: "row", header: "", width: "minmax(0, 1.6fr)", value: (r) => forecastLabel(r.id as ForecastRowId, bank) },
      ...grid.years.map(
        (_, i): Column<G> => ({
          id: `y${i}`,
          header: grid.headers[i] ?? "",
          align: "right",
          width: "64px",
          value: (r) => (r.cells[i]?.value == null ? DASH : fmtNumber(r.cells[i]?.value ?? null, { dp: 2 })),
          render: (r) => h("span", r.cells[i]?.projection === true ? "mon-muted" : "", r.cells[i]?.value == null ? DASH : fmtNumber(r.cells[i]?.value ?? null, { dp: 2 })),
        }),
      ),
    ];
    const wrap = h("div", "mon-cenb__forecast");
    const t = temp(DataTable<G>({ columns: cols, rows: grid.rows, rowKey: (r) => r.id, size: "xs" }));
    wrap.append(t.el, h("div", "mon-note", FORECAST_SOURCE[bank]));
    return wrap;
  };

  const decisionsTable = (): HTMLElement => {
    const rows = [...(cur()?.decisions ?? [])].sort((a, b) => (a.date < b.date ? 1 : -1));
    if (rows.length === 0) return temp(EmptyState({ lead: "No decisions yet.", rest: "The policy-rate series has not been fetched." })).el;
    return temp(
      DataTable<CbDecision>({
        columns: [
          { id: "date", header: "Date", width: "96px", value: (r) => r.date },
          { id: "rate", header: "Rate", align: "right", width: "96px", value: (r) => (r.lower !== null && r.upper !== null ? `${fmtNumber(r.lower, { dp: 2 })}–${fmtNumber(r.upper, { dp: 2 })}%` : fmtPct(r.rate)) },
          { id: "chg", header: "Change (bp)", align: "right", width: "84px", value: (r) => fmtBp(r.changeBp), tone: (r) => (r.changeBp === 0 ? "neutral" : r.changeBp > 0 ? "up" : "down") },
          { id: "dep", header: bank === "FED" ? "IORB" : "Deposit", align: "right", width: "72px", value: (r) => fmtPct(r.deposit) },
          { id: "lend", header: "Lending", align: "right", width: "72px", value: (r) => fmtPct(r.lending) },
          { id: "vote", header: "Vote", width: "minmax(0, 1fr)", value: (r) => r.vote ?? DASH },
        ],
        rows,
        rowKey: (r) => r.date,
        size: "xs",
      }),
    ).el;
  };

  const eventsTable = (): HTMLElement => {
    const rows = [...(cur()?.calendar ?? [])].sort((a, b) => a.atMs - b.atMs);
    if (rows.length === 0) return temp(EmptyState({ lead: "No scheduled events.", rest: "The curated calendar has no entry for this bank." })).el;
    return temp(
      DataTable<CbEvent>({
        columns: [
          { id: "date", header: "Date", width: "96px", value: (r) => localDateTime(r.atMs, BANK_TZ[bank]).date },
          { id: "time", header: "Time", width: "96px", value: (r) => localDateTime(r.atMs, BANK_TZ[bank]).time },
          { id: "event", header: "Event", width: "minmax(0, 1fr)", value: (r) => r.title },
          { id: "status", header: "Status", width: "84px", value: (r) => (r.atMs <= nowMs() ? "Done" : "Scheduled") },
        ],
        rows,
        rowKey: (r) => r.iso + r.title,
        size: "xs",
      }),
    ).el;
  };

  const newsTable = (): HTMLElement => {
    if (news.length === 0) return temp(EmptyState({ lead: "No press items.", rest: `No ${BANK_LABEL[bank]} press release from the enabled news sources.` })).el;
    const rows = news.slice(0, 200).map((n, i) => ({ n, i: i + 1 }));
    type R = (typeof rows)[number];
    return temp(
      DataTable<R>({
        columns: [
          { id: "n", header: "#", align: "right", width: "32px", value: (r) => r.i },
          { id: "headline", header: "Headline", width: "minmax(0, 1fr)", value: (r) => r.n.headline },
          { id: "source", header: "Source", width: "120px", value: (r) => r.n.source },
          { id: "date", header: "Date", width: "88px", value: (r) => new Date(r.n.publishedMs).toISOString().slice(0, 10) },
        ],
        rows,
        rowKey: (r) => r.n.id,
        size: "xs",
        onActivate: (key) => {
          const it = news.find((n) => n.id === key);
          if (it?.url != null && it.url.startsWith("https://")) ctx.openExternalUrl?.(it.url);
        },
      }),
    ).el;
  };

  const allBanksTable = (): HTMLElement => {
    type R = { bank: CbBank; d: BankData | undefined };
    const rows: R[] = CB_BANKS.map((b) => ({ bank: b, d: data.get(b) }));
    const policy = (r: R): number | null => metric(r.d?.metrics ?? [], "policy_rate")?.value ?? null;
    return temp(
      DataTable<R>({
        columns: [
          { id: "bank", header: "Bank", width: "64px", value: (r) => BANK_LABEL[r.bank] },
          { id: "rate", header: "Policy rate", align: "right", width: "84px", value: (r) => fmtPct(policy(r)) },
          { id: "chg", header: "Last change (bp)", align: "right", width: "96px", value: (r) => fmtBp(lastDecision(r.d?.decisions ?? [])?.changeBp ?? null) },
          { id: "last", header: "Last decision", width: "96px", value: (r) => lastDecision(r.d?.decisions ?? [])?.date ?? DASH },
          {
            id: "next",
            header: "Next decision",
            width: "96px",
            value: (r) => {
              const n = nextDecision(r.d?.calendar ?? [], nowMs());
              return n === undefined ? DASH : localDateTime(n.atMs, BANK_TZ[r.bank]).date;
            },
          },
          { id: "cpi", header: "CPI y/y", align: "right", width: "72px", value: (r) => fmtPct(metric(r.d?.metrics ?? [], "cpi_yoy")?.value ?? null, 1) },
          { id: "real", header: "Real rate", align: "right", width: "72px", value: (r) => fmtPct(realRate(r.d?.metrics ?? [])) },
        ],
        rows,
        rowKey: (r) => r.bank,
        size: "xs",
        onActivate: (key) => setBank(key as CbBank),
      }),
    ).el;
  };

  const renderFooter = (): void => {
    footerTags.replaceChildren(...(demo ? [DemoBadge().el] : cur()?.refreshing === true ? [h("span", "mon-tag mon-tag--muted", "Refreshing…")] : []));
    if (demo) {
      footerDetail.textContent = DEMO_NOTE;
      return;
    }
    const srcs = [...new Set((cur()?.metrics ?? []).map((m) => m.source).filter((s): s is string => s !== null && s !== ""))];
    footerDetail.textContent = srcs.length > 0 ? `Sources: ${srcs.join(", ")} · calendar: official schedules` : "";
  };

  const reportFreshness = (): void => {
    let meta: Parameters<WidgetMountContext["onFreshnessChange"]>[0] | null = null;
    if (demo) meta = { code: "*", sourceProvider: "demo", updatedAtUtc: DEMO_INSTANT_ISO, entitlementNote: DEMO_NOTE };
    else {
      const known = Math.max(0, ...(cur()?.metrics ?? []).map((m) => m.knownAtMs ?? 0));
      if (known > 0) meta = { code: "*", sourceProvider: "BCB, FRED, ECB (DBnomics)", updatedAtUtc: new Date(known).toISOString() };
    }
    if (meta === null) return;
    const sig = JSON.stringify(meta);
    if (sig === lastFresh) return;
    lastFresh = sig;
    ctx.onFreshnessChange(meta);
  };

  function render(): void {
    if (unmounted) return;
    for (const c of transient.splice(0)) c.destroy();
    renderHeader();
    const view = NAV.find((n) => n.id === navId)?.view ?? "overview";
    if (hostError !== null && cur() === undefined) main.replaceChildren(temp(EmptyState({ lead: CENB_HOST_LEAD, rest: `${CENB_HOST_REST} (${hostError})` })).el);
    else if (view === "overview") main.replaceChildren(...overview());
    else if (view === "decisions") main.replaceChildren(decisionsTable());
    else if (view === "calendar") main.replaceChildren(eventsTable());
    else if (view === "operations") main.replaceChildren(operationsBlock());
    else if (view === "expectations") main.replaceChildren(expectationsBlock());
    else if (view === "forecasts") main.replaceChildren(forecastBlock());
    else if (view === "press") main.replaceChildren(newsTable());
    else
      main.replaceChildren(
        temp(
          Statement({
            lead: "Not in v1.",
            rest:
              navId === "implied"
                ? "The market-implied path needs a prediction-market feed (Kalshi), which is not wired."
                : "This section needs an official source that Sentinel does not ingest yet.",
            size: "sm",
          }),
        ).el,
      );
    tabBody.replaceChildren(tab === "events" ? eventsTable() : tab === "news" ? newsTable() : allBanksTable());
    renderRail();
    renderFooter();
    reportFreshness();
  }

  const fetchBank = async (b: CbBank, now: number): Promise<BankData> => {
    const [m, d, c, f] = await Promise.all([
      queryUniverseDataset(hub, DS_CB_METRICS, b, now),
      queryUniverseDataset(hub, DS_CB_DECISIONS, b, now),
      queryUniverseDataset(hub, DS_CB_CALENDAR, b, now),
      queryUniverseDataset(hub, DS_CB_FORECASTS, b, now),
    ]);
    demo = hub.isDemoBuffer(m);
    const metrics = decodeCbMetrics(m);
    return { metrics: metrics.metrics, instrument: metrics.instrument, decisions: decodeCbDecisions(d), calendar: decodeCbCalendar(c), forecasts: decodeCbForecasts(f), refreshing: metrics.refreshing };
  };

  const load = async (): Promise<void> => {
    const mine = ++seq;
    const b = bank;
    const now = Date.now();
    try {
      const d = await fetchBank(b, now);
      if (mine !== seq || unmounted) return;
      data.set(b, d);
      hostError = null;
      try {
        news = decodeNewsBacklog(await queryUniverseDataset(hub, DS_NEWS_BACKLOG, `cb.${b.toLowerCase()}`, now, { limit: "200" })).sort((x, y) => y.publishedMs - x.publishedMs);
      } catch {
        news = [];
      }
      if (tab === "all") await loadAll();
    } catch (err) {
      if (mine !== seq) return;
      const code = hostCode(err);
      if (code !== hostError) log.info("cenb snapshot unavailable", { code, bank: b });
      hostError = code;
    }
    render();
  };

  async function loadAll(): Promise<void> {
    const now = Date.now();
    await Promise.all(
      CB_BANKS.filter((b) => b !== bank).map(async (b) => {
        try {
          data.set(b, await fetchBank(b, now));
        } catch {
          // Leave the bank's row on "—".
        }
      }),
    );
    render();
  }

  const schedule = (): void => {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
    if (unmounted || !visible || demo) return;
    const delay = hostError !== null ? CENB_ERROR_POLL_MS : cur()?.refreshing === true ? CENB_REFRESH_POLL_MS : CENB_POLL_MS;
    timer = setTimeout(() => void load().then(schedule), delay);
  };

  function setBank(b: CbBank): void {
    bank = b;
    bankSelect.update({ value: bank });
    news = [];
    render();
    void load().then(schedule);
  }

  const TAB_ORDER: Tab[] = ["events", "news", "all"];
  const onKey = (ev: KeyboardEvent): void => {
    const target = ev.target as HTMLElement | null;
    if (target !== null && (target.tagName === "INPUT" || target.tagName === "SELECT")) return;
    if (ev.key === "b" || ev.key === "B") setBank(nextBank(bank));
    else if (ev.key === "[" || ev.key === "]") {
      const i = TAB_ORDER.indexOf(tab);
      tab = TAB_ORDER[(i + (ev.key === "]" ? 1 : TAB_ORDER.length - 1)) % TAB_ORDER.length] ?? "events";
      tabs.update({ activeId: tab });
      if (tab === "all") void loadAll();
      render();
    } else return;
    ev.preventDefault();
    ev.stopPropagation();
  };
  root.addEventListener("keydown", onKey);

  render();
  void load().then(schedule);

  return {
    unmount() {
      unmounted = true;
      if (timer !== undefined) clearTimeout(timer);
      root.removeEventListener("keydown", onKey);
      for (const c of transient.splice(0)) c.destroy();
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
