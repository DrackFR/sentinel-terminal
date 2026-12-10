// DES — Security description (SPEC-0008 §4.3, prototype 04-des): quote strip, identity block,
// description, price chart card, Stats card, EPS estimates, analyst ratings and the Snapshot rail.
// Data: `market:quote:<FIGI>` (strip, live price) and the C1 datasets ref.profile, ref.snapshot,
// est.eps, est.ratings and mkt.session_ref through the DEMO adapter (§4.6). Lifecycle per §4.2.
// Vertical slice 2: outside demo mode DES asks the host to sync the issuer's filings (US and B3
// listings) and re-reads ref.profile / ref.snapshot; a live profile hides the EPS estimates and
// analyst ratings cards (no source yet). Demo labelling is per region: the panel says "Demo data"
// only when every shown data region is demo, otherwise each demo region carries its own label.
import { missingSecurityText } from "../data/identity-status";
import { csvText } from "../chart/core/csv";
import "./des.css";
import type { WidgetMountContext } from "../../../registry/contracts";
import { DemoBadge, EmptyState, Statement, getPanelHost } from "../../../ui";
import type { ExportFormat, ExportResult, PanelHelp } from "../../../ui";
import { priceDigits } from "../../../ui/format";
import { h } from "../../../ui/types";
import { getLogger } from "../../../telemetry/logger";
import type { QuoteRow } from "../data/arrow";
import { decodeLatestQuote } from "../data/arrow";
import {
  DATASET_EPS,
  DATASET_PROFILE,
  DATASET_RATINGS,
  DATASET_SESSION_REF,
  DATASET_SNAPSHOT,
  decodeEps,
  decodeProfile,
  decodeRatings,
  decodeSessionRef,
  decodeSnapshot,
  figiListKey,
  queryDataset,
  snapshotByField,
} from "../data/datasets";
import type { ProfileRow, SnapshotRow } from "../data/datasets";
import { isDemoFrozen, isDemoStateMode, withDemoFallback } from "../data/demo-hub";
import { type HostSyncResult, parseListing, syncDailyBars, syncFundamentals } from "../data/host-sync";
import type { FreshnessMeta } from "../data/types";
import { DEMO_INSTANT_MS, PERSONAL_USE_LABEL, PERSONAL_USE_NOTE, PERSONAL_USE_SOURCE, demoMeta } from "../data/types";
import { micTimeZone } from "../qm/lists/time";
import { ADJUSTMENT_LABELS } from "../chart/toolbar/top-bar";
import { type Shortcut, Tips, isEditableTarget, shortcutChip } from "./common";
import {
  B3_SHARES_TIP,
  type Cell,
  type DerivedId,
  NOT_REPORTED,
  PROFILE_UNAVAILABLE_TIP,
  type PriceInput,
  SNAPSHOT_UNAVAILABLE,
  SNAPSHOT_UNAVAILABLE_TIP,
  deriveRows,
  loadingCell,
  missing,
  priceCell,
  profileCell,
  servedCell,
} from "./derive";
import type { ServedFormat } from "./derive";
import { createEps } from "./eps";
import { createIdentity } from "./identity";
import { type LastClose, createPriceCard } from "./price-card";
import { createQuoteStrip } from "./quote-strip";
import { createRail } from "./rail";
import { createRatings } from "./ratings";
import { createStats } from "./stats";

export { SNAPSHOT_GROUPS, NO_PARENT_BADGE, RAIL_TITLE } from "./rail";
export type { SnapshotGroupDef, SnapshotRowDef } from "./rail";
export { LINKED_FUNCTIONS_TOOLTIP } from "./common";

const log = getLogger("widgets.core");

/** The v2 function footer of DES: code and name of the functions most used from a description. */
export const DES_FOOTER_FUNCTIONS: readonly (readonly [string, string])[] = [
  ["HP", "Historical prices"],
  ["EE", "Estimates"],
  ["CF", "Filings"],
  ["OMON", "Options"],
  ["HDS", "Holders"],
  ["DVD", "Dividends"],
];

/** Every §4.3 region, in layout order; each region element carries `data-region="<id>"`. */
export const DES_REGIONS = [
  { id: "strip", label: "Quote strip" },
  { id: "identity", label: "Identity block" },
  { id: "description", label: "Description" },
  { id: "price", label: "Price chart card" },
  { id: "stats", label: "Stats card" },
  { id: "eps", label: "EPS estimates" },
  { id: "ratings", label: "Analyst ratings" },
  { id: "rail", label: "Snapshot rail" },
] as const;

export const NO_SECURITY_LEAD = "No security selected.";
export const NO_SECURITY_REST = "Type a ticker in the panel's security selector.";
export const EQUITY_ONLY_LEAD = "Equity-only data hidden.";

/** Quote silence: no quote frame for this long -> strip faint, freshness S. */
export const QUOTE_SILENCE_MS = 60_000;
const SILENCE_CHECK_MS = 5_000;
/** Below this panel width the rail moves below the main column. */
export const NARROW_WIDTH_PX = 760;
export const SCROLL_STEP_PX = 40;

/** Keyboard (§4.3): letter -> linked function code (C3). */
export const KEY_FUNCTIONS: Readonly<Record<string, string>> = { G: "G", N: "N", A: "ANR", F: "FA", E: "EM" };

export const DES_HELP: PanelHelp = {
  summary: "Security description: live quote, profile, price chart, stats, EPS estimates, analyst ratings and the Snapshot rail.",
  sections: [
    { title: "Keys", body: "G chart · N news · A analyst ratings · F financials · E earnings · S see more / see less · ↑/↓ scroll." },
    {
      title: "Derived values",
      body: "Market cap, EV and the price ratios use the live price converted from minor currency units (e.g. GBp to GBP). Hover any value for its formula, inputs, source and known-at time.",
    },
  ],
};

const SERVED_ROWS: readonly (readonly [string, string, ServedFormat])[] = [
  ["float", "float_shares", "compact"],
  ["insiders", "insiders_pct", "pct"],
  ["institutions", "institutions_pct", "pct"],
  ["yld_5y", "yld_5y_avg_pct", "pct"],
  ["payout", "payout_ratio_pct", "pct"],
  ["ex_div", "ex_div_date", "text"],
  ["div_date", "div_date", "text"],
  ["beta", "beta", "num2"],
  ["short", "short_pct_float", "pct"],
  ["short_r", "short_ratio_days", "num2"],
];
/** Rail rows served from `ref.profile` (FIGI comes from the panel when the profile fails). */
const PROFILE_ROWS: readonly string[] = ["exchange", "currency", "employees", "isin", "lei", "cik_cnpj", "opendata", "mic"];
export const FIGI_FROM_PANEL = "Canonical FIGI from the panel";
const RAIL_DERIVED: readonly DerivedId[] = ["p_sales", "p_book", "ev_ebitda", "ev_r", "ev", "trl_pe", "fwd_pe", "trl_yld", "fwd_yld"];

const CODE_RANK: Readonly<Record<string, number>> = { A: 0, L: 1, "*": 2, S: 3, STALE: 4 };

/** Exchange tokens whose listings have a filings source (the host routes US to EDGAR, B3 to CVM). */
export const FUNDAMENTALS_EXCHANGES: readonly string[] = ["US", "XNYS", "XNAS", "ARCX", "B3", "BVMF", "BZ"];

/** The data regions labelled one by one (brief §7.6); `profile` covers identity and description. */
export const DEMO_REGIONS = ["strip", "profile", "price", "stats", "eps", "ratings", "rail"] as const;
export type DemoRegion = (typeof DEMO_REGIONS)[number];

/** The worst (most stale) of the live inputs' freshness (D5). */
export function worstFreshness(metas: readonly FreshnessMeta[]): FreshnessMeta | null {
  let worst: FreshnessMeta | null = null;
  for (const m of metas) if (worst === null || (CODE_RANK[m.code] ?? 0) > (CODE_RANK[worst.code] ?? 0)) worst = m;
  return worst;
}

/** The Snapshot rail as `label,value` CSV rows (missing values are empty fields; provider text is
 *  formula-neutralised by `csvText`). */
export function railCsv(rows: readonly { label: string; value: string }[]): string {
  return `label,value\n${rows.map((r) => `${csvText(r.label)},${csvText(r.value)}`).join("\n")}\n`;
}

export interface DesHandle {
  unmount(): void;
  setVisible(visible: boolean): void;
  /** Resolves once every card has rendered its first data (or its statement). */
  readonly ready: Promise<void>;
}

type Frame = { readonly kind: "raf"; readonly id: number } | { readonly kind: "timeout"; readonly id: ReturnType<typeof setTimeout> };

function requestFrame(cb: () => void): Frame {
  const raf = globalThis.requestAnimationFrame;
  if (typeof raf === "function") return { kind: "raf", id: raf(() => cb()) };
  return { kind: "timeout", id: setTimeout(cb, 16) };
}

const dayFormats = new Map<string, Intl.DateTimeFormat>();

/** The calendar day ("YYYY-MM-DD") of `ms` in the IANA zone `tz` (UTC when the zone is unknown). */
export function exchangeDay(ms: number, tz: string): string {
  let f = dayFormats.get(tz);
  if (f === undefined) {
    try {
      f = new Intl.DateTimeFormat("en-CA", { timeZone: tz, year: "numeric", month: "2-digit", day: "2-digit" });
    } catch {
      return new Date(ms).toISOString().slice(0, 10);
    }
    dayFormats.set(tz, f);
  }
  return f.format(ms);
}

function cancelFrame(f: Frame): void {
  if (f.kind === "raf") {
    if (typeof globalThis.cancelAnimationFrame === "function") globalThis.cancelAnimationFrame(f.id);
  } else clearTimeout(f.id);
}

export function mountDes(container: HTMLElement, ctx: WidgetMountContext): DesHandle {
  const host = getPanelHost(container);
  const root = h("div", "des");
  container.append(root);
  host?.setHelp(DES_HELP);

  const figi = ctx.canonicalFigi;
  if (figi === undefined || figi === "") {
    const empty = EmptyState(missingSecurityText(ctx) ?? { lead: NO_SECURITY_LEAD, rest: NO_SECURITY_REST });
    root.classList.add("des--empty");
    root.append(empty.el);
    return {
      ready: Promise.resolve(),
      setVisible() {
        /* nothing runs */
      },
      unmount() {
        empty.destroy();
        root.remove();
        host?.setHelp(undefined);
      },
    };
  }

  const symbol = ctx.symbolDisplay?.trim().split(/\s+/)[0] || undefined;
  const frozen = isDemoFrozen();
  /** "Now" (the demo instant when frozen); read per request by the price card and `mkt.session_ref`. */
  const clock = (): number => (frozen ? DEMO_INSTANT_MS : Date.now());
  const asOfUtc = new Date(clock()).toISOString();
  const hub = withDemoFallback(ctx.dataHub, {
    frozen,
    symbolOf: (f) => (f === figi ? symbol : undefined),
  });

  let disposed = false;
  let visible = true;
  /** Any shown region is demo (freshness `*` demo meta). */
  let demo = false;
  /** The panel-level label (every shown region is demo). */
  let panelDemo = false;
  let demoBadge: { destroy(): void } | null = null;
  const regionDemo = new Map<DemoRegion, boolean>();
  const regionBadges = new Map<DemoRegion, { destroy(): void }>();
  /** The price card labels its explicit intraday demo history itself. */
  let priceSelfLabelled = false;
  /** ref.profile came from stored filings (live mode: EPS estimates and ratings hidden). */
  let liveProfile = false;
  let profileDemo: boolean | null = null;
  let snapshotDemo: boolean | null = null;
  let profile: ProfileRow | null = null;
  let snapshot: ReadonlyMap<string, SnapshotRow> = new Map();
  let tz = "UTC";
  let quote: QuoteRow | null = null;
  let pending: QuoteRow | null = null;
  let quoteMeta: FreshnessMeta | null = null;
  let lastFrameAt = Date.now();
  let silent = false;
  let lastClose: LastClose | null = null;
  let snapshotFailed = false;
  /** True from mount until the issuer's first filings sync settles, for a listing that will be synced:
   *  derived cells with no snapshot value yet say "Loading…" instead of "—". */
  let filingsLoading = ((): boolean => {
    if (frozen) return false;
    const ex = parseListing(ctx.symbolDisplay ?? "")?.exchange ?? null;
    return ex !== null && FUNDAMENTALS_EXCHANGES.includes(ex);
  })();
  let dirty = false;
  let frame: Frame | null = null;
  let silenceTimer: ReturnType<typeof setInterval> | undefined;
  let derivedKey = "";
  /** The clock reading of the last `mkt.session_ref` request, and the request in flight. */
  let sessionAt: number | null = null;
  let sessionLoad: Promise<void> | null = null;
  let reportedKey = "";

  const tips = new Tips();
  const strip = createQuoteStrip();
  strip.setIdentity(ctx.symbolDisplay ?? figi, null);
  const identity = createIdentity(ctx);
  const shortcuts: Shortcut[] = [];
  const keepShortcut = (code: string): Shortcut => {
    const s = shortcutChip(ctx, code);
    shortcuts.push(s);
    return s;
  };
  const rail = createRail(tips, keepShortcut);
  const stats = createStats(ctx, tips);
  const eps = createEps();
  const ratings = createRatings(ctx);
  const price = createPriceCard({
    ctx,
    hub,
    figi,
    symbol,
    now: clock,
    timeZone: () => tz,
    onDemo: (d, self) => {
      priceSelfLabelled = self;
      setRegion("price", d);
    },
    isDemoBuffer: (buf) => hub.isDemoBuffer(buf),
    onBusy: (b) => host?.setBusy(b),
    onLastClose: (last) => {
      lastClose = last;
      updateDerived();
      reportFreshness();
    },
    syncFromHost: async () => {
      // Real demo mode only: a cold-start `not_ready` fallback must not cancel the sync.
      if (disposed || isDemoStateMode(hub, frozen)) return { kind: "none" };
      const res = await syncDailyBars(ctx.dataHub, figi, ctx.symbolDisplay ?? "", () => !disposed);
      if (res.kind === "error") log.info("des host sync unavailable", { code: res.code });
      return res;
    },
  });

  const main = h("div", "des__main");
  const row = h("div", "des__row");
  row.append(stats.card.el, eps.card.el);
  const equityNote = h("div", "des__equity");
  equityNote.hidden = true;
  /** The fundamentals sync failure (plain sentence), above the identity block. */
  const syncNote = h("div", "des__sync");
  syncNote.hidden = true;
  // v2 function footer: the security's most used functions as amber chips with their names.
  const fnFooter = h("div", "des-fn");
  fnFooter.dataset["part"] = "functions"; // not a §4.3 region: a v2 shortcut row
  for (const [code, label] of DES_FOOTER_FUNCTIONS) {
    const item = h("span", "des-fn__i");
    item.append(keepShortcut(code).el, h("span", "des-fn__l", label));
    fnFooter.append(item);
  }
  main.append(syncNote, identity.el, identity.descEl, price.card.el, row, ratings.card.el, equityNote, fnFooter);
  root.append(strip.el, main, rail.el);
  const parts: { destroy(): void }[] = [];

  // ------------------------------------------------------------------ derived values and freshness

  const currentPrice = (): PriceInput => {
    const ccy = profile?.currency ?? null;
    if (quote !== null && Number.isFinite(quote.last)) {
      return { value: quote.last, ccy, source: quoteMeta?.sourceProvider ?? "quote", label: "live quote", knownAtUtc: quoteMeta?.updatedAtUtc ?? null };
    }
    if (lastClose !== null) {
      const personal = regionDemo.get("price") !== true && lastClose.personalUse === true;
      const source = regionDemo.get("price") === true ? "demo" : personal ? PERSONAL_USE_SOURCE : "OHLCV history";
      const label = `last close, ${ADJUSTMENT_LABELS[lastClose.mode]}${personal ? `, ${PERSONAL_USE_LABEL}` : ""}`;
      return { value: lastClose.close, ccy, source, label, knownAtUtc: lastClose.timeUtc };
    }
    return { value: null, ccy, source: "quote", label: "no price yet", knownAtUtc: null };
  };

  function updateDerived(force = false): void {
    if (disposed) return;
    const p = currentPrice();
    const key = `${p.value}|${p.ccy}|${p.source}|${p.label}|${p.knownAtUtc}`;
    if (!force && key === derivedKey) return;
    derivedKey = key;
    const cells = deriveRows(p, snapshot, snapshotFailed ? SNAPSHOT_UNAVAILABLE : NOT_REPORTED, b3Live() ? { shares_out: B3_SHARES_TIP } : {});
    const waiting = filingsLoading && !snapshotFailed && ![...snapshot.values()].some((r) => r.value !== null);
    const shown = (id: DerivedId): Cell => (waiting && cells[id].missing ? loadingCell() : cells[id]);
    for (const id of RAIL_DERIVED) rail.set(id, shown(id));
    stats.set("Market Cap", b3Live() ? missing(B3_SHARES_TIP) : shown("market_cap"));
    stats.set("Price", priceCell(p, priceDigits(p.value)));
  }

  /**
   * D5 for a security with no live quote: DES then shows end-of-day bars and filings, so its badge
   * is `*` (delayed / EOD) dated by the last close (else the profile's known_at), never STALE.
   */
  function eodFreshness(): FreshnessMeta | null {
    if (lastClose !== null) {
      const source = regionDemo.get("price") === true ? "demo" : "OHLCV history";
      return { code: "*", sourceProvider: source, updatedAtUtc: lastClose.timeUtc };
    }
    if (profile !== null && liveProfile) return { code: "*", sourceProvider: profile.source, updatedAtUtc: profile.knownAtUtc };
    return null;
  }

  function reportFreshness(): void {
    const metas: FreshnessMeta[] = [];
    // `S` belongs to a live quote that went silent; without one, DES is an end-of-day panel.
    if (quoteMeta !== null) metas.push(silent ? { ...quoteMeta, code: "S" } : quoteMeta);
    else {
      const eod = eodFreshness();
      if (eod !== null) metas.push(eod);
    }
    if (demo) metas.push(demoMeta());
    // D5: a price drawn from personal-use bars labels the panel (owner decision 2026-12-09).
    else if (quoteMeta === null && lastClose?.personalUse === true) {
      metas.push({ code: "*", sourceProvider: PERSONAL_USE_SOURCE, updatedAtUtc: lastClose.timeUtc, entitlementNote: PERSONAL_USE_NOTE });
    }
    const w = worstFreshness(metas);
    if (w === null) return;
    const key = `${w.code}|${w.sourceProvider}|${w.updatedAtUtc}|${w.entitlementNote ?? ""}`;
    if (key === reportedKey) return;
    reportedKey = key;
    ctx.onFreshnessChange(w);
  }

  /** A B3 listing served live: no share count yet (Shares Out, Market Cap and the ratios using it). */
  function b3Live(): boolean {
    return liveProfile && profile !== null && profile.cnpj !== null && profile.cnpj !== "";
  }

  // ------------------------------------------------------------------ per-region demo labelling

  const railHead = rail.el.querySelector<HTMLElement>(".des-rail__h") ?? rail.el;
  const labelHost = (r: DemoRegion): HTMLElement => {
    switch (r) {
      case "strip":
        return strip.el;
      case "profile":
        return identity.el;
      case "price":
        return price.card.head;
      case "stats":
        return stats.card.head;
      case "eps":
        return eps.card.head;
      case "ratings":
        return ratings.card.head;
      case "rail":
        return railHead;
    }
  };
  const regionShown = (r: DemoRegion): boolean => !(r === "eps" && eps.card.el.hidden) && !(r === "ratings" && ratings.card.el.hidden);

  function setPanelDemo(on: boolean): void {
    if (on === panelDemo) return;
    panelDemo = on;
    if (host !== undefined) host.setDemoData(on);
    else if (on) {
      const b = DemoBadge();
      b.el.classList.add("des__demo");
      root.append(b.el);
      demoBadge = b;
    } else {
      demoBadge?.destroy();
      demoBadge = null;
    }
  }

  /** Labels wait for the first load of every card, so a region resolved early (the demo quote
   *  ticks first) never flashes the panel label before the live datasets arrive. */
  let labelsArmed = false;

  /** The panel badge when every shown, resolved region is demo; else one label per demo region. */
  function updateDemoLabels(): void {
    if (disposed || !labelsArmed) return;
    const shown = DEMO_REGIONS.filter((r) => regionDemo.has(r) && regionShown(r));
    const all = shown.length > 0 && shown.every((r) => regionDemo.get(r) === true);
    setPanelDemo(all);
    for (const r of DEMO_REGIONS) {
      const want = !all && regionDemo.get(r) === true && regionShown(r) && !(r === "price" && priceSelfLabelled);
      const have = regionBadges.get(r);
      if (want && have === undefined) {
        const b = DemoBadge();
        b.el.classList.add("des-region-demo");
        b.el.dataset["demoRegion"] = r;
        labelHost(r).append(b.el);
        regionBadges.set(r, b);
      } else if (!want && have !== undefined) {
        have.destroy();
        regionBadges.delete(r);
      }
    }
    const any = shown.some((r) => regionDemo.get(r) === true);
    if (any !== demo) {
      demo = any;
      reportedKey = "";
      reportFreshness();
    }
  }

  function setRegion(r: DemoRegion, isDemo: boolean): void {
    if (disposed || regionDemo.get(r) === isDemo) return;
    regionDemo.set(r, isDemo);
    updateDemoLabels();
  }

  /** Stats and rail follow the datasets that feed them. */
  function updateDatasetRegions(): void {
    if (snapshotDemo !== null) setRegion("stats", snapshotDemo);
    const parts = [profileDemo, snapshotDemo].filter((d): d is boolean => d !== null);
    if (parts.length > 0) setRegion("rail", parts.some((d) => d));
  }

  // ------------------------------------------------------------------ live quotes (once per rAF)

  function flush(): void {
    frame = null;
    if (disposed || !visible || !dirty) return;
    dirty = false;
    if (pending !== null) {
      quote = pending;
      pending = null;
      strip.apply(quote);
    }
    if (silent) {
      silent = false;
      strip.setSilent(false);
    }
    updateDerived();
    reportFreshness();
  }

  function schedule(): void {
    if (disposed || !visible || frame !== null) return;
    frame = requestFrame(flush);
  }

  const onQuote = (buffer: ArrayBuffer, meta: FreshnessMeta): void => {
    if (disposed) return;
    let latest: QuoteRow | null;
    try {
      latest = decodeLatestQuote(buffer);
    } catch {
      log.warn("des quote frame could not be decoded");
      return;
    }
    if (latest === null) return;
    pending = latest;
    quoteMeta = meta;
    setRegion("strip", meta.sourceProvider === "demo");
    lastFrameAt = Date.now();
    dirty = true;
    schedule();
  };

  let unsub: (() => Promise<void>) | null = null;
  const release = (u: () => Promise<void>): void => {
    u().catch(() => log.warn("des quote unsubscribe failed"));
  };
  hub.subscribeTopic(`market:quote:${figi}`, onQuote).then(
    (u) => {
      if (disposed) release(u);
      else unsub = u;
    },
    () => {
      if (!disposed) log.warn("des quote subscription failed");
    },
  );

  const checkSilence = (): void => {
    checkSessionDay();
    if (disposed || silent) return;
    if (frozen && quoteMeta?.sourceProvider === "demo") return; // a frozen demo quote is deliberately still
    if (Date.now() - lastFrameAt <= QUOTE_SILENCE_MS) return;
    silent = true;
    strip.setSilent(true);
    reportFreshness();
  };
  const startSilence = (): void => {
    if (silenceTimer === undefined) silenceTimer = setInterval(checkSilence, SILENCE_CHECK_MS);
  };
  const stopSilence = (): void => {
    if (silenceTimer !== undefined) {
      clearInterval(silenceTimer);
      silenceTimer = undefined;
    }
  };
  startSilence();

  // ------------------------------------------------------------------ reference datasets

  const params: Readonly<Record<string, string>> = symbol !== undefined ? { symbol } : {};
  /** Every read asks as of the clock now: a re-read after a sync must see rows captured after mount. */
  const fetchDs = (dataset: string, key: string = figi): Promise<ArrayBuffer> => queryDataset(hub, dataset, key, params, new Date(clock()).toISOString());
  const failed = (dataset: string): void => {
    if (!disposed) log.warn("des dataset failed", { dataset });
  };
  const setCell = (id: string, cell: Cell): void => rail.set(id, cell);
  setCell("figi", { value: null, text: figi, tooltip: FIGI_FROM_PANEL, missing: false });

  /** ref.profile rejected or returned no row: every profile-sourced row says so. */
  const profileFailed = (): void => {
    identity.setError();
    for (const id of PROFILE_ROWS) setCell(id, missing(PROFILE_UNAVAILABLE_TIP));
    setCell("figi", { value: null, text: figi, tooltip: FIGI_FROM_PANEL, missing: false });
  };

  /** Shares Out from the snapshot, or the B3 statement (no share count captured yet). */
  const applySharesOut = (): void => {
    if (snapshotFailed) return;
    stats.set("Shares Out", b3Live() ? missing(B3_SHARES_TIP) : servedCell(snapshot.get("shares_out"), "compact"));
  };

  /** ref.snapshot rejected: the served rows, Shares Out and the derived inputs say so. */
  const snapshotUnavailable = (): void => {
    snapshotFailed = true;
    snapshot = new Map();
    rail.setSnapshotError(true);
    for (const [id] of SERVED_ROWS) setCell(id, missing(SNAPSHOT_UNAVAILABLE_TIP));
    stats.set("Shares Out", missing(SNAPSHOT_UNAVAILABLE_TIP));
    updateDerived(true);
  };

  /** EPS estimates and analyst ratings have no live source: hidden for a live profile (brief §7.2),
   *  and for non-equities. */
  const applyCardVisibility = (equity: boolean): void => {
    eps.card.el.hidden = !equity || liveProfile;
    ratings.card.el.hidden = !equity || liveProfile;
    updateDemoLabels();
  };

  const applyProfile = (p: ProfileRow): void => {
    profile = p;
    tz = micTimeZone(p.exchangeMic) ?? "UTC";
    strip.setIdentity(ctx.symbolDisplay ?? figi, p.exchangeMic);
    strip.setTimeZone(tz);
    identity.setProfile(p, liveProfile);
    setCell("exchange", profileCell(p, p.exchangeMic));
    setCell("currency", profileCell(p, p.currency));
    setCell("employees", profileCell(p, p.employees, "int"));
    setCell("figi", { value: null, text: figi, tooltip: `Canonical FIGI · source ${p.source}`, missing: false });
    setCell("isin", profileCell(p, p.isin));
    setCell("lei", profileCell(p, p.lei));
    setCell("cik_cnpj", profileCell(p, p.cik ?? p.cnpj));
    setCell("opendata", profileCell(p, p.opendataId));
    setCell("mic", profileCell(p, p.exchangeMic));
    rail.setNoParentBadge(p.lei !== null && p.lei !== "" && p.leiParentReported !== true);
    const equity = p.assetClass === "" || p.assetClass === "EQ";
    rail.setEquity(equity);
    applyCardVisibility(equity);
    equityNote.hidden = equity;
    if (!equity) {
      const st = EmptyState({ lead: EQUITY_ONLY_LEAD, rest: `Estimates, analyst ratings and company stats apply to equities; this security's asset class is ${p.assetClass}.` });
      parts.push(st);
      equityNote.replaceChildren(st.el);
    }
    applySharesOut();
    updateDerived(true);
    reportFreshness();
  };

  const loadProfile = (): Promise<void> =>
    fetchDs(DATASET_PROFILE)
      .then((buf) => {
        if (disposed) return;
        const p = decodeProfile(buf);
        // A re-read (after the sync) that returns nothing keeps the profile shown, with its label.
        if (p === null && profile !== null) return;
        profileDemo = p !== null && hub.isDemoBuffer(buf);
        liveProfile = p !== null && !profileDemo;
        if (p === null) profileFailed();
        else applyProfile(p);
        setRegion("profile", profileDemo);
        updateDatasetRegions();
      })
      .catch(() => {
        failed(DATASET_PROFILE);
        // A failed re-read keeps the profile already shown (and its demo label, D5).
        if (disposed || profile !== null) return;
        profileDemo = false;
        profileFailed();
        setRegion("profile", false);
        updateDatasetRegions();
      });

  const loadSnapshot = (): Promise<void> =>
    fetchDs(DATASET_SNAPSHOT)
      .then((buf) => {
        if (disposed) return;
        snapshotFailed = false;
        rail.setSnapshotError(false);
        snapshot = snapshotByField(decodeSnapshot(buf));
        snapshotDemo = hub.isDemoBuffer(buf);
        for (const [id, field, fmt] of SERVED_ROWS) setCell(id, servedCell(snapshot.get(field), fmt));
        applySharesOut();
        updateDerived(true);
        updateDatasetRegions();
      })
      .catch(() => {
        failed(DATASET_SNAPSHOT);
        if (disposed) return;
        snapshotDemo = false;
        snapshotUnavailable();
        updateDatasetRegions();
      });

  const pProfile = loadProfile();
  const pSnapshot = loadSnapshot();

  const pEps = Promise.all([fetchDs(DATASET_EPS), pProfile])
    .then(([buf]) => {
      if (disposed) return;
      eps.setRows(decodeEps(buf), profile?.fiscalYearEndMonth ?? null, asOfUtc);
      setRegion("eps", hub.isDemoBuffer(buf));
    })
    .catch(() => {
      failed(DATASET_EPS);
      if (disposed) return;
      eps.card.statement("Estimates unavailable.", "The data source did not return EPS estimates.");
      setRegion("eps", false);
    });

  const pRatings = Promise.all([fetchDs(DATASET_RATINGS), pProfile])
    .then(([buf]) => {
      if (disposed) return;
      ratings.setRows(decodeRatings(buf), tz);
      setRegion("ratings", hub.isDemoBuffer(buf));
    })
    .catch(() => {
      failed(DATASET_RATINGS);
      if (disposed) return;
      ratings.card.statement("Analyst ratings unavailable.", "The data source did not return rating actions.");
      setRegion("ratings", false);
    });

  // ------------------------------------------------------------------ fundamentals sync (slice 2)

  let syncSt: { destroy(): void } | null = null;
  const setSyncNote = (res: Extract<HostSyncResult, { kind: "error" }> | null): void => {
    syncSt?.destroy();
    syncSt = null;
    syncNote.hidden = res === null;
    if (res === null) return;
    const st = Statement({ lead: res.lead, rest: res.rest, size: "sm" });
    syncSt = st;
    syncNote.replaceChildren(st.el);
  };

  /** Outside demo mode, a US or B3 equity listing asks the host to sync its filings once per mount
   *  (a symbol change remounts) and re-reads ref.profile / ref.snapshot on `completed` / `fresh`. */
  const syncFilings = async (): Promise<void> => {
    try {
      if (disposed || isDemoStateMode(hub, frozen)) return;
      const listing = parseListing(ctx.symbolDisplay ?? "");
      if (listing === null || listing.exchange === null || !FUNDAMENTALS_EXCHANGES.includes(listing.exchange)) return;
      if (profile !== null && profile.assetClass !== "" && profile.assetClass !== "EQ") return;
      const res = await syncFundamentals(ctx.dataHub, figi, ctx.symbolDisplay ?? "", () => !disposed);
      if (disposed) return;
      if (res.kind === "reload") {
        setSyncNote(null);
        // The snapshot is read as soon as the host stored the filings: no polling in between.
        await Promise.allSettled([loadProfile(), loadSnapshot()]);
      } else if (res.kind === "error") {
        log.info("des fundamentals sync unavailable", { code: res.code });
        setSyncNote(res);
      }
    } finally {
      if (filingsLoading) {
        filingsLoading = false;
        updateDerived(true);
      }
    }
  };
  const pSync = pProfile.then(() => syncFilings());

  // mkt.session_ref (the strip's prev close) is asked again, as of the clock, whenever the
  // exchange-local day has changed since the last request (silence-check tick and setVisible(true)).
  const loadSessionRef = (): Promise<void> => {
    if (sessionLoad !== null) return sessionLoad;
    const at = clock();
    sessionAt = at;
    const p = queryDataset(hub, DATASET_SESSION_REF, figiListKey([figi]), params, new Date(at).toISOString())
      .then((buf) => {
        if (disposed) return;
        const ref = decodeSessionRef(buf).find((r) => r.instrument === figi);
        strip.setPrevClose(ref?.prevClose ?? null);
      })
      .catch(() => failed(DATASET_SESSION_REF))
      .finally(() => {
        if (sessionLoad === p) sessionLoad = null;
      });
    sessionLoad = p;
    return p;
  };
  /** Reloads `mkt.session_ref` when the exchange-local day changed since the last request. */
  const checkSessionDay = (): void => {
    if (disposed || frozen || sessionLoad !== null || sessionAt === null) return;
    if (exchangeDay(clock(), tz) !== exchangeDay(sessionAt, tz)) void loadSessionRef();
  };
  const pSession = loadSessionRef();

  void Promise.allSettled([pProfile, pSnapshot, pEps, pRatings, price.ready]).then(() => {
    labelsArmed = true;
    updateDemoLabels();
  });
  const ready = Promise.allSettled([pProfile, pSnapshot, pEps, pRatings, pSession, price.ready, pSync]).then(() => undefined);

  // ------------------------------------------------------------------ panel host, keyboard, layout

  const fileName = (ext: string): string => `DES-${(symbol ?? "security").replace(/[^A-Za-z0-9_-]/g, "_")}.${ext}`;
  host?.setExportHandler(async (format: ExportFormat): Promise<ExportResult> => {
    if (format === "csv") return { filename: fileName("csv"), mime: "text/csv", data: railCsv(rail.rows()) };
    const blob = await price.screenshot();
    if (blob === null || blob.size === 0) throw new Error("price chart capture failed");
    return { filename: fileName("png"), mime: "image/png", data: blob };
  }, ["csv", "png"]);

  const onKey = (ev: KeyboardEvent): void => {
    if (disposed || ev.defaultPrevented || ev.ctrlKey || ev.metaKey || ev.altKey) return;
    if (isEditableTarget(ev.target)) return;
    const consume = (): void => {
      ev.preventDefault();
      ev.stopPropagation();
    };
    if ((ev.key === "ArrowUp" || ev.key === "ArrowDown") && !ev.shiftKey) {
      const scroller = root.classList.contains("is-narrow") ? root : main;
      scroller.scrollTop += ev.key === "ArrowDown" ? SCROLL_STEP_PX : -SCROLL_STEP_PX;
      consume();
      return;
    }
    if (ev.key.length !== 1) return;
    const k = ev.key.toUpperCase();
    if (k === "S") {
      if (identity.toggleDescription()) consume();
      return;
    }
    const code = KEY_FUNCTIONS[k];
    const open = ctx.openFunction;
    if (code === undefined || open === undefined) return;
    open.call(ctx, code, {
      figi,
      ...(ctx.symbolDisplay !== undefined ? { symbolDisplay: ctx.symbolDisplay } : {}),
    });
    consume();
  };
  container.addEventListener("keydown", onKey);

  let ro: ResizeObserver | null = null;
  if (typeof ResizeObserver === "function") {
    ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width ?? root.clientWidth;
      root.classList.toggle("is-narrow", w > 0 && w < NARROW_WIDTH_PX);
    });
    ro.observe(root);
  }

  return {
    ready,
    setVisible(next) {
      if (disposed || next === visible) return;
      visible = next;
      hub.setVisible(next);
      price.setVisible(next);
      if (!next) {
        if (frame !== null) {
          cancelFrame(frame);
          frame = null;
        }
        stopSilence();
      } else {
        startSilence();
        checkSessionDay();
        if (dirty) schedule();
      }
    },
    unmount() {
      if (disposed) return;
      disposed = true;
      if (frame !== null) cancelFrame(frame);
      frame = null;
      stopSilence();
      ro?.disconnect();
      container.removeEventListener("keydown", onKey);
      for (const b of regionBadges.values()) b.destroy();
      regionBadges.clear();
      syncSt?.destroy();
      if (unsub !== null) release(unsub);
      unsub = null;
      hub.dispose();
      for (const s of shortcuts.splice(0)) s.destroy();
      price.destroy();
      strip.destroy();
      identity.destroy();
      stats.destroy();
      eps.destroy();
      ratings.destroy();
      rail.destroy();
      for (const p of parts.splice(0)) p.destroy();
      tips.dispose();
      demoBadge?.destroy();
      root.remove();
      if (host !== undefined) {
        host.setExportHandler(undefined);
        host.setHelp(undefined);
        host.setBusy(false);
        if (panelDemo) host.setDemoData(false);
      }
    },
  };
}
