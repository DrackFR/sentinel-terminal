// QM — Quote monitor (SPEC-0008 §4.5, §4.5.1). Perspective on the shared SPEC-0020 M2 engine: one
// acquirePerspective() lease per mount, released on unmount (A3.2). Quote Arrow buffers from
// "market:quote:<FIGI>" go to table.update(buffer) unchanged; reference data comes from the C1
// dataset mkt.session_ref. Lists live in C4 namespace qm.lists (qm/lists/doc.ts). If the engine
// rejects, or the lease's `lost` rejects later (SPEC-0020 M2.1, A6.4), the grid area shows the "Grid
// engine unavailable" statement and nothing retries (A3.4). The pack never styles the grid (A6.2):
// the selection is named in the footer, and the freshness code fills the blank-headed last column.
import "./qm.css";
import type { QuoteListDocV1, WidgetMountContext } from "../../../registry/contracts";
import { getLogger } from "../../../telemetry/logger";
import type { PerspectiveLease } from "../../../ui/engines/perspective";
import { loadPerspectiveEngine } from "./engine";
import { DemoBadge, EmptyState, getPanelHost, type UiComponent } from "../../../ui";
import { datasetQuery, decodeSessionRef, DATASET_SESSION_REF, figiListKey, isNotReady, queryDataset } from "../data/datasets";
import { rowCount } from "../data/arrow";
import { parseListing, syncDailyBars, type HostSyncResult } from "../data/host-sync";
import { createPool, eodMeta, eodQuoteBuffer, MAX_SYNC_CONCURRENCY, readEod, type EodRow } from "./eod";
import { withDemoFallback, isDemoFrozen, isDemoStateMode } from "../data/demo-hub";
import { DEMO_QM_LIST, demoSecurityByFigi } from "../data/demo-securities";
import { DEMO_ENTITLEMENT_NOTE, DEMO_INSTANT_ISO, DEMO_INSTANT_MS, PERSONAL_USE_LABEL, PERSONAL_USE_SOURCE, type FreshnessMeta } from "../data/types";
import { createMemoryUserState, resolveUserState } from "../data/user-state";
import { createListsStore, DEFAULT_LIST_NAME, type ListsStore } from "./lists/doc";
import { addItems, emptyList, removeItem, type QuoteListItem } from "./lists/items";
import { exportJson, exportText, parseImport } from "./lists/io";
import { resolvePaste, tokenize } from "./lists/paste";
import { createListHistory, type ListHistory } from "./lists/undo";
import { nextSort, type SortState } from "./lists/sort";
import { columnByKey, PERFORMANCE_COLUMNS, QUOTE_COLUMNS } from "./lists/columns";
import { createQmGrid, type QmGrid, type SortGesture } from "./grid";
import { displayLabels, exchangeClock, FRESH_TABLE_COLUMN, LOCAL_DAY_COLUMN, sanitizeReference, TZ_OFFSET_COLUMN, type QmViewMode } from "./grid-columns";
import { createQmToolbar, type QmToolbar } from "./toolbar";
import { renderQmSettings } from "./settings";

export { QUOTE_COLUMNS, PERFORMANCE_COLUMNS };
export { buildViewConfig, viewHeaders, viewKeys, GRID_COLUMNS } from "./grid-columns";

const log = getLogger("widgets.core");

export const QM_EMPTY_LEAD = "This list is empty.";
export const QM_EMPTY_REST = "Add a security with the field above.";
export const QM_ENGINE_LEAD = "Grid engine unavailable.";
export const QM_ENGINE_REST = "Other panels keep working; restart Sentinel to retry.";
export const QM_LISTS_LEAD = "Lists could not be loaded.";
export const QM_LISTS_REST = "Changes to this list are kept for this session only.";
/** Exact §4.5 header sets (the freshness dot has an empty header). */
export const QM_QUOTE_HEADERS: readonly string[] = QUOTE_COLUMNS.map((c) => c.header);
export const QM_PERFORMANCE_HEADERS: readonly string[] = PERFORMANCE_COLUMNS.map((c) => c.header);
/** A quote topic silent this long reports "S" (D5). */
export const QUOTE_SILENCE_MS = 30_000;
const SILENCE_POLL_MS = 5_000;
/**
 * F3: a row whose `mkt.session_ref` session date is older than its market-local day is reloaded at
 * once when that day starts, then at most this often until the provider rolls (weekends, holidays).
 */
export const SESSION_REF_RETRY_MS = 5 * 60_000;
const DAY_MS = 86_400_000;
/** F5: identity re-resolution on load runs this many resolver calls at a time. */
const RESOLVE_BATCH = 16;
/** Day number (days since 1970-01-01) of a `YYYY-MM-DD` session date; undefined when unreadable. */
const sessionDay = (iso: string): number | undefined => {
  const ms = /^\d{4}-\d{2}-\d{2}/.test(iso) ? Date.parse(`${iso.slice(0, 10)}T00:00:00Z`) : Number.NaN;
  return Number.isFinite(ms) ? Math.floor(ms / DAY_MS) : undefined;
};
export type RowFreshness = FreshnessMeta["code"];
const quoteTopic = (figi: string): string => `market:quote:${figi}`;

interface ListState {
  readonly name: string;
  readonly items: readonly QuoteListItem[];
  readonly cols: readonly string[] | null;
}

const RANK: Readonly<Record<FreshnessMeta["code"], number>> = { A: 0, L: 1, "*": 2, S: 3, STALE: 4 };

let tableSeq = 0;

function isTextInput(t: EventTarget | null): boolean {
  if (!(t instanceof HTMLElement)) return false;
  if (t instanceof HTMLTextAreaElement || t.isContentEditable) return true;
  if (t instanceof HTMLInputElement) return !["checkbox", "radio", "button", "submit", "range"].includes(t.type);
  return false;
}

function stateOf(doc: QuoteListDocV1): ListState {
  return { name: doc.name, items: doc.items.map((i) => ({ figi: i.figi, symbol: i.symbol })), cols: doc.cols === null ? null : [...doc.cols] };
}

export function mountQm(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const host = getPanelHost(container);
  const root = document.createElement("div");
  root.className = "qm";
  const note = document.createElement("div");
  note.className = "qm__note";
  note.setAttribute("role", "status");
  note.hidden = true;
  const body = document.createElement("div");
  body.className = "qm__body";
  const gridHost = document.createElement("div");
  gridHost.className = "qm__grid";
  gridHost.tabIndex = 0;
  gridHost.setAttribute("aria-label", "Quote list");
  const overlay = document.createElement("div");
  overlay.className = "qm__overlay";
  overlay.hidden = true;
  const foot = document.createElement("div");
  foot.className = "qm__foot";
  body.append(gridHost, overlay);

  const frozen = isDemoFrozen();
  const hub = withDemoFallback(ctx.dataHub, { frozen });

  let unmounted = false;
  let visible = true;
  let engineDown = false;
  let lease: PerspectiveLease | undefined;
  let grid: QmGrid | undefined;
  let store: ListsStore | undefined;
  let doc: QuoteListDocV1 = emptyList(DEFAULT_LIST_NAME);
  let listNames: string[] = [DEFAULT_LIST_NAME];
  let mode: QmViewMode = "quote";
  let sort: SortState = null;
  let filterText = "";
  /** §4.6 demo mode for user state: the frozen demo workspace or a mock hub (never a not_ready fallback). */
  let demo = isDemoStateMode(hub, frozen);
  /** The lists store failed to load: an in-memory MAIN is used and the statement stays shown. */
  let listsDown = false;
  /** A real session_ref buffer fetched while deciding the store, reused by the first reference load. */
  let primedRef: { readonly key: string; readonly buffer: ArrayBuffer } | undefined;
  let history: ListHistory<ListState> = createListHistory<ListState>();
  let overlayPart: UiComponent<never> | undefined;
  let demoBadge: UiComponent<Record<string, never>> | undefined;
  let silenceTimer: ReturnType<typeof setInterval> | undefined;
  let queue: Promise<void> = Promise.resolve();
  let lastFreshness = "";
  let refDemo = false;
  let selected: string | null = null;
  const rows = new Set<string>();
  const freshWritten = new Map<string, RowFreshness | null>();
  const clockWritten = new Map<string, string>();
  const subs = new Map<string, { closed: boolean; unsub: (() => Promise<void>) | undefined }>();
  const metas = new Map<string, FreshnessMeta>();
  const arrivals = new Map<string, number>();
  const pending = new Map<string, ArrayBuffer>();
  const identities = new Map<string, { assetClass?: string; exchange?: string }>();
  /** v0.1 live EOD: the `*` freshness of rows drawn from stored daily bars (no live quote yet). */
  const eod = new Map<string, FreshnessMeta>();
  /** Rows whose host sync was asked on this mount (once per row, like G's once per mount). */
  const syncAsked = new Set<string>();
  /** The last failed sync of a row; shown in the note only while the row has no stored bars. */
  const syncFailures = new Map<string, Extract<HostSyncResult, { kind: "error" }>>();
  const syncPool = createPool(MAX_SYNC_CONCURRENCY);
  let failureNote: string | null = null;
  /** F5: FIGIs whose identity is being re-resolved after a load (one resolver call each at a time). */
  const resolving = new Set<string>();
  /** F3: day number of each row's `mkt.session_ref` session date. */
  const refSessionDay = new Map<string, number>();
  /** F3: the market-local day and the time of each row's last reference load attempt. */
  const refTried = new Map<string, { readonly day: number; readonly at: number }>();
  /** F3: the market-local day each row's clock was last computed for. */
  const localDay = new Map<string, number>();
  /** F3: a reference refresh is queued or running (no overlapping loads). */
  let refRefreshing = false;

  // QM-ENGINE-1: resolved once the engine is lost. A serial job that was running at that moment can be
  // awaiting a call on the lost client that never settles; it is raced against this gate so the queue
  // moves on and the settings list actions complete. Jobs started after the loss run plainly (the grid
  // is gone, so they make no client call).
  let signalLost: () => void = () => undefined;
  const lostGate = new Promise<void>((resolve) => {
    signalLost = resolve;
  });

  /** Serialises list/grid mutations so restores and upserts never interleave. */
  const serial = (fn: () => Promise<void>): Promise<void> => {
    queue = queue
      .then(() => (engineDown ? fn() : Promise.race([fn(), lostGate])))
      .catch(() => {
        log.warn("qm update failed");
      });
    return queue;
  };

  // ---- statements -------------------------------------------------------------------------
  /** The last paste/list statement; the live-EOD sync failures (failureNote) are appended to it. */
  let statement: string | null = null;
  const say = (text: string | null): void => {
    statement = text;
    const base = text ?? (listsDown ? `${QM_LISTS_LEAD} ${QM_LISTS_REST}` : null);
    const shown = [base, failureNote].filter((t): t is string => t !== null && t !== "").join(" ");
    note.textContent = shown;
    note.hidden = shown === "";
  };
  const showOverlay = (lead: string | null, rest = ""): void => {
    overlayPart?.destroy();
    overlayPart = undefined;
    overlay.hidden = lead === null;
    if (lead === null) return;
    const part = EmptyState({ lead, rest });
    overlayPart = part as unknown as UiComponent<never>;
    overlay.append(part.el);
  };
  const markDemo = (): void => {
    if (unmounted) return;
    if (host !== undefined) host.setDemoData(true);
    else if (demoBadge === undefined) {
      demoBadge = DemoBadge();
      demoBadge.el.classList.add("qm__demo");
      body.append(demoBadge.el);
    }
  };
  const offDemo = hub.onDemoChange((served) => {
    if (served) markDemo();
  });

  // ---- toolbar ----------------------------------------------------------------------------
  const toolbar: QmToolbar = createQmToolbar({
    lists: listNames,
    active: doc.name,
    mode,
    onSelectList: (name) => void serial(() => switchList(name)),
    onAdd: (text) => void serial(() => addText(text)),
    onMode: (m) => {
      mode = m;
      void serial(configure);
    },
    onFilter: (t) => {
      filterText = t;
      void serial(configure);
    },
  });
  // Disabled until the grid exists (a security added earlier would be lost); the A3.4 path keeps it so.
  toolbar.setDisabled(true);
  root.append(toolbar.el, note, body, foot);
  container.append(root);

  const footText = (): void => {
    const n = doc.items.length;
    const col = sort === null ? undefined : columnByKey(sort.key);
    const by =
      sort === null || col === undefined
        ? "list order"
        : `sorted by ${col.header === "" ? col.title : col.header} ${sort.dir === "desc" ? "descending" : "ascending"}`;
    const label = selected === null ? undefined : (grid?.labelOf(selected) ?? doc.items.find((i) => i.figi === selected)?.symbol);
    // A6.2: the pack may not draw a selection inside the grid, so the footer names it.
    // D5: rows served by a personal-use source are labelled in the footer (owner decision 2026-12-09).
    const personal = [...eod.values()].some((m) => m.sourceProvider === PERSONAL_USE_SOURCE) ? ` · ${PERSONAL_USE_LABEL} data` : "";
    foot.textContent = `${n} ${n === 1 ? "security" : "securities"} · ${by}${label === undefined ? "" : ` · selected ${label}`}${personal}`;
  };
  const select = (figi: string | null): void => {
    selected = figi;
    footText();
  };

  // ---- freshness (D5: panel = worst of its live inputs) -----------------------------------
  const rowFreshness = (figi: string): RowFreshness | null => {
    const m = metas.get(figi);
    // An EOD row from stored bars stays `*` (end of day): it is not a silent live quote.
    if (m === undefined) return eod.get(figi)?.code ?? null;
    const at = arrivals.get(figi) ?? 0;
    const frozenDemo = m.sourceProvider === "demo" && frozen;
    if (!frozenDemo && Date.now() - at > QUOTE_SILENCE_MS && RANK[m.code] < RANK.S) return "S";
    return m.code;
  };
  const reportFreshness = (): void => {
    let worst: FreshnessMeta | undefined;
    for (const figi of rows) {
      const m = metas.get(figi) ?? eod.get(figi);
      if (m === undefined) continue;
      const code = rowFreshness(figi) ?? m.code;
      const cand: FreshnessMeta = code === m.code ? m : { ...m, code };
      if (worst === undefined || RANK[cand.code] > RANK[worst.code]) worst = cand;
    }
    if (refDemo && (worst === undefined || RANK[worst.code] < RANK["*"])) {
      worst = { code: "*", sourceProvider: "demo", updatedAtUtc: DEMO_INSTANT_ISO, entitlementNote: DEMO_ENTITLEMENT_NOTE };
    }
    if (worst === undefined) return;
    const sig = `${worst.code}|${worst.sourceProvider}|${worst.updatedAtUtc}`;
    if (sig === lastFreshness) return;
    lastFreshness = sig;
    ctx.onFreshnessChange(worst);
  };
  /** Writes changed per-row freshness codes to the table (§4.5 per-row stale, D5), while visible. */
  const writeFreshness = (figis: Iterable<string>): void => {
    const g = grid;
    if (g === undefined || !visible || engineDown) return;
    const f: string[] = [];
    const codes: (RowFreshness | null)[] = [];
    for (const figi of figis) {
      if (!rows.has(figi)) continue;
      const code = rowFreshness(figi);
      if (freshWritten.has(figi) && freshWritten.get(figi) === code) continue;
      freshWritten.set(figi, code);
      f.push(figi);
      codes.push(code);
    }
    if (f.length > 0) g.upsert({ figi: f, [FRESH_TABLE_COLUMN]: codes }).catch(() => log.warn("qm freshness update failed"));
  };
  /** Writes changed exchange clocks (zone offset, today's local day) for the `Time` column (§4.5.1). */
  const writeClock = (figis: Iterable<string>): void => {
    const g = grid;
    if (g === undefined || !visible || engineDown) return;
    // Only frozen ticks are stamped at the demo instant; live demo ticks carry the real now.
    const now = frozen ? DEMO_INSTANT_MS : Date.now();
    const f: string[] = [];
    const offsets: number[] = [];
    const days: number[] = [];
    for (const figi of figis) {
      if (!rows.has(figi)) continue;
      const c = exchangeClock(micOf(figi), now);
      localDay.set(figi, c.day);
      const sig = `${c.offsetMs}|${c.day}`;
      if (clockWritten.get(figi) === sig) continue;
      clockWritten.set(figi, sig);
      f.push(figi);
      offsets.push(c.offsetMs);
      days.push(c.day);
    }
    if (f.length > 0) g.upsert({ figi: f, [TZ_OFFSET_COLUMN]: offsets, [LOCAL_DAY_COLUMN]: days }).catch(() => log.warn("qm clock update failed"));
  };
  const startSilencePoll = (): void => {
    if (silenceTimer !== undefined || !visible || unmounted || engineDown || grid === undefined) return;
    silenceTimer = setInterval(() => {
      reportFreshness();
      writeFreshness(rows);
      writeClock(rows);
      refreshReferences();
    }, SILENCE_POLL_MS);
  };
  const stopSilencePoll = (): void => {
    if (silenceTimer !== undefined) clearInterval(silenceTimer);
    silenceTimer = undefined;
  };

  // ---- subscriptions ----------------------------------------------------------------------
  const onQuote = (figi: string, buffer: ArrayBuffer, meta: FreshnessMeta): void => {
    if (unmounted || subs.get(figi)?.closed !== false) return;
    // A frame without a quote (the hub's initial status of a never-fed topic: STALE, epoch time)
    // carries no price; it must not turn an EOD row STALE (G and DES do the same).
    if (!demo && rowCount(buffer) === 0) return;
    arrivals.set(figi, Date.now());
    metas.set(figi, meta);
    if (visible && grid !== undefined) {
      grid.updateQuotes(buffer).catch(() => log.warn("qm quote update failed"));
      writeFreshness([figi]);
    } else {
      // Hidden (§4.2): only mark dirty; the newest buffer per topic is applied on setVisible(true).
      pending.set(figi, buffer);
    }
    reportFreshness();
  };
  const subscribe = (figi: string): void => {
    if (unmounted || engineDown || subs.has(figi)) return;
    const entry: { closed: boolean; unsub: (() => Promise<void>) | undefined } = { closed: false, unsub: undefined };
    subs.set(figi, entry);
    // Outside demo mode the real hub only: no demo quote may stand in for a live row.
    (demo ? hub : ctx.dataHub).subscribeTopic(quoteTopic(figi), (buf, meta) => onQuote(figi, buf, meta)).then(
      (u) => {
        if (entry.closed || unmounted) void u().catch(() => undefined);
        else entry.unsub = u;
      },
      (err: unknown) => {
        if (isNotReady(err) || (err as { kind?: unknown } | null)?.kind === "invalid_topic") log.debug("qm quote feed not available yet");
        else log.warn("qm quote subscription failed");
      },
    );
  };
  const unsubscribe = (figi: string): void => {
    const entry = subs.get(figi);
    if (entry === undefined) return;
    subs.delete(figi);
    entry.closed = true;
    pending.delete(figi);
    metas.delete(figi);
    arrivals.delete(figi);
    freshWritten.delete(figi);
    clockWritten.delete(figi);
    localDay.delete(figi);
    refSessionDay.delete(figi);
    refTried.delete(figi);
    eod.delete(figi);
    syncAsked.delete(figi);
    syncFailures.delete(figi);
    if (entry.unsub !== undefined) void entry.unsub().catch(() => undefined);
  };

  // ---- reference data (mkt.session_ref, C1) -----------------------------------------------
  const asOf = (): string => (demo ? DEMO_INSTANT_ISO : new Date().toISOString());
  /**
   * `params.symbol` names the security of a single-FIGI key only (§4.6), so it is that row's own list
   * label, never the panel's symbol; a list key carries no params.
   */
  const paramsFor = (figis: readonly string[], items: readonly QuoteListItem[] = doc.items): Record<string, string> => {
    if (figis.length !== 1) return {};
    const item = items.find((i) => i.figi === figis[0]);
    return item !== undefined && item.symbol !== item.figi ? { symbol: item.symbol } : {};
  };
  const loadReference = async (figis: readonly string[]): Promise<void> => {
    if (figis.length === 0 || grid === undefined) return;
    const triedAt = Date.now();
    for (const f of figis) refTried.set(f, { day: dayOf(f, triedAt), at: triedAt });
    const key = figiListKey(figis);
    const primed = primedRef;
    primedRef = undefined;
    let buffer: ArrayBuffer;
    if (primed !== undefined && primed.key === key) {
      buffer = primed.buffer;
    } else {
      try {
        // Outside demo mode the real hub only: no demo reference (prev close, 52W) for a live row.
        buffer = await queryDataset(demo ? hub : ctx.dataHub, DATASET_SESSION_REF, key, paramsFor(figis), asOf());
      } catch (err) {
        // v0.1 has no C1 dataset backend yet: expected, not a warning; EOD rows carry their own prev close.
        if (isNotReady(err)) log.debug("qm session reference not available yet");
        else log.warn("qm session reference unavailable");
        return;
      }
    }
    if (unmounted || grid === undefined) return;
    if (hub.demoServed) refDemo = true;
    const refs = decodeSessionRef(buffer).filter((r) => rows.has(r.instrument));
    for (const r of refs) {
      const d = sessionDay(r.sessionDate);
      if (d === undefined) refSessionDay.delete(r.instrument);
      else refSessionDay.set(r.instrument, d);
    }
    if (refs.length > 0) {
      const cols: Record<string, unknown[]> = { figi: refs.map((r) => r.instrument) };
      for (const r of refs) {
        for (const [k, v] of Object.entries(sanitizeReference(r))) (cols[k] ??= []).push(v);
      }
      await grid.upsert(cols);
    }
    reportFreshness();
  };

  /** The market-local day number of `figi` at `nowMs` (the clock's own value when already computed). */
  const dayOf = (figi: string, nowMs: number): number => exchangeClock(micOf(figi), nowMs).day;
  /**
   * F3: rows whose reference is older than their market-local day: the session date is missing or
   * before that day, and the row was not already tried on that day within SESSION_REF_RETRY_MS.
   */
  const staleReferences = (): string[] => {
    const now = Date.now();
    const out: string[] = [];
    for (const figi of rows) {
      const day = localDay.get(figi) ?? dayOf(figi, now);
      const s = refSessionDay.get(figi);
      if (s !== undefined && s >= day) continue;
      const t = refTried.get(figi);
      if (t !== undefined && t.day === day && now - t.at < SESSION_REF_RETRY_MS) continue;
      out.push(figi);
    }
    return out;
  };
  /**
   * F3: reloads `mkt.session_ref` for the rows whose session rolled over (prev close and the 5D/1M/YTD
   * bases change with the session), `asOf()` re-evaluated. Runs on the visible poll tick and on
   * setVisible(true); never in demo mode (a pinned instant) and never twice at once.
   */
  const refreshReferences = (): void => {
    if (refRefreshing || demo || frozen || unmounted || engineDown || !visible || grid === undefined) return;
    refRefreshing = true;
    void serial(async () => {
      try {
        const figis = staleReferences();
        if (figis.length > 0) await loadReference(figis);
      } finally {
        refRefreshing = false;
      }
    });
  };

  // ---- live end-of-day rows (v0.1, outside demo mode) ---------------------------------------
  /** The listing the host syncs for a row: its label when it names the exchange (`PETR4 B3`), else
   *  the label's ticker with the row's exchange MIC (`PETR4 BVMF`); null when neither is known. */
  const listingOf = (figi: string): string | null => {
    const label = doc.items.find((i) => i.figi === figi)?.symbol ?? "";
    const parsed = parseListing(label);
    if (parsed === null || label === figi) return null;
    if (parsed.exchange !== null) return label;
    const mic = micOf(figi);
    return mic === null ? null : `${parsed.ticker} ${mic}`;
  };
  /** One sentence per failure kind, naming its rows, for rows that still show no stored bar. */
  const sayFailures = (): void => {
    const byText = new Map<string, string[]>();
    for (const [figi, f] of syncFailures) {
      if (!rows.has(figi) || eod.has(figi)) continue;
      const text = `${f.lead} ${f.rest}`;
      const list = byText.get(text) ?? [];
      list.push(symbolOf(figi));
      byText.set(text, list);
    }
    const next = byText.size === 0 ? null : [...byText].map(([text, syms]) => `${syms.join(", ")}: ${text}`).join(" ");
    if (next === failureNote) return;
    failureNote = next;
    say(statement);
  };
  /** Re-reads a row's stored daily bars (as_of = now, D3) and writes last, change, volume and `*`. */
  const refreshEod = async (figi: string, g: QmGrid): Promise<void> => {
    let row: EodRow | null;
    try {
      row = await readEod(ctx.dataHub, figi, Date.now());
    } catch (err) {
      if (!unmounted && !isNotReady(err)) log.warn("qm stored bars unavailable");
      return;
    }
    if (row === null) return; // nothing stored: the row keeps its typed missing cells
    const r = row;
    await serial(async () => {
      if (unmounted || engineDown || grid !== g || !rows.has(figi) || metas.has(figi)) return;
      await g.updateQuotes(eodQuoteBuffer([r]));
      await g.upsert({ figi: [figi], prev_close: [r.prevClose] });
      eod.set(figi, eodMeta(r));
      footText();
      writeFreshness([figi]);
      reportFreshness();
      sayFailures();
    });
  };
  /** Reads the stored bars of `figis`, then asks the host to sync each once (bounded pool) and re-reads
   *  on `completed`/`fresh`. Never in demo mode: demo rows keep their fixtures. */
  const liveEod = (figis: readonly string[], g: QmGrid): void => {
    if (demo || frozen || unmounted) return;
    for (const figi of figis) {
      void refreshEod(figi, g);
      const listing = listingOf(figi);
      if (listing === null || syncAsked.has(figi)) continue;
      syncAsked.add(figi);
      const alive = (): boolean => !unmounted && grid === g && rows.has(figi);
      void syncPool
        .run(() => (alive() ? syncDailyBars(ctx.dataHub, figi, listing, alive) : Promise.resolve<HostSyncResult>({ kind: "none" })))
        .then((res) => {
          if (!alive()) return;
          if (res.kind === "reload") {
            syncFailures.delete(figi);
            void refreshEod(figi, g);
          } else if (res.kind === "error") {
            log.info("qm host sync unavailable", { code: res.code });
            // Not an IPC error (no host bridge at all, e.g. outside the desktop): nothing to tell the user.
            if (res.code === "UNKNOWN") return;
            syncFailures.set(figi, res);
            sayFailures();
          }
        });
    }
  };

  // ---- list document ----------------------------------------------------------------------
  // F5: in demo mode the demo directory (by FIGI) is the source; otherwise the resolved identity (from
  // a paste, or re-resolved on load), with the synthetic demo directory as the fallback.
  const classOf = (figi: string): string | null => {
    const d = demoSecurityByFigi(figi)?.assetClass;
    return (demo ? (d ?? identities.get(figi)?.assetClass) : (identities.get(figi)?.assetClass ?? d)) ?? null;
  };
  const micOf = (figi: string): string | null => {
    const d = demoSecurityByFigi(figi)?.exchangeMic;
    return (demo ? (d ?? identities.get(figi)?.exchange) : (identities.get(figi)?.exchange ?? d)) ?? null;
  };

  /**
   * F5: the exchange and asset class of a row are not part of the list document, so after a reload they
   * are resolved again (canonical-input path, `{ symbol: figi }`) for the rows that have none. The
   * result fills `Class` and re-writes the row's exchange clock (`Time` in the exchange zone), only
   * while the mount and the grid live and the row is still listed.
   */
  const resolveIdentities = async (figis: readonly string[], g: QmGrid): Promise<void> => {
    const resolver = ctx.resolveIdentity;
    if (resolver === undefined || demo) return;
    const todo = figis.filter((f) => !identities.has(f) && !resolving.has(f));
    if (todo.length === 0) return;
    for (const f of todo) resolving.add(f);
    const changed: string[] = [];
    try {
      // A few resolver calls at a time, so a 500-row list does not flood the identity service on load.
      for (let i = 0; i < todo.length && !unmounted; i += RESOLVE_BATCH) {
        const batch = todo.slice(i, i + RESOLVE_BATCH);
        const results = await Promise.allSettled(batch.map((f) => resolver({ symbol: f })));
        results.forEach((r, j) => {
          const figi = batch[j];
          if (figi === undefined || r.status !== "fulfilled" || r.value === undefined || r.value.figi !== figi) return;
          const info: { assetClass?: string; exchange?: string } = {};
          if (r.value.assetClass !== undefined) info.assetClass = r.value.assetClass;
          if (r.value.exchange !== undefined) info.exchange = r.value.exchange;
          identities.set(figi, info);
          changed.push(figi);
        });
      }
    } finally {
      for (const f of todo) resolving.delete(f);
    }
    if (changed.length === 0) return;
    await serial(async () => {
      if (unmounted || engineDown || grid !== g) return;
      const live = changed.filter((f) => rows.has(f));
      if (live.length === 0) return;
      await g.upsert({ figi: live, class: live.map((f) => classOf(f)) });
      if (unmounted || engineDown || grid !== g) return;
      for (const f of live) clockWritten.delete(f);
      writeClock(live);
    });
  };

  const applyDoc = async (): Promise<void> => {
    const g = grid;
    if (g === undefined) return;
    // Each await can outlive the mount (or the grid, A6.4): nothing is subscribed or shown after it.
    const live = (): boolean => !unmounted && !engineDown && grid === g;
    const next = doc.items.map((i) => i.figi);
    const nextSet = new Set(next);
    const removed = [...rows].filter((f) => !nextSet.has(f));
    const added = next.filter((f) => !rows.has(f));
    for (const f of removed) {
      rows.delete(f);
      unsubscribe(f);
    }
    if (selected !== null && !nextSet.has(selected)) selected = null;
    await g.remove(removed);
    if (!live()) return;
    for (const f of added) rows.add(f);
    if (doc.items.length > 0) {
      await g.upsert({
        figi: doc.items.map((i) => i.figi),
        symbol: displayLabels(doc.items),
        class: doc.items.map((i) => classOf(i.figi)),
        list_index: doc.items.map((_, i) => i),
      });
      if (!live()) return;
    }
    writeClock(added);
    for (const f of added) subscribe(f);
    // Not awaited: it queues its own grid write behind this job (awaiting it here would deadlock the queue).
    void resolveIdentities(added, g).catch(() => log.warn("qm identity resolution failed"));
    showOverlay(doc.items.length === 0 ? QM_EMPTY_LEAD : null, QM_EMPTY_REST);
    footText();
    host?.setTitleSuffix(doc.name);
    await loadReference(added);
    // Not awaited: each read and sync queues its own grid write behind this job.
    liveEod(added, g);
  };

  const save = async (): Promise<void> => {
    if (store === undefined) return;
    try {
      await store.save(doc);
    } catch {
      log.warn("qm list save failed");
    }
  };

  const commit = async (next: QuoteListDocV1): Promise<void> => {
    doc = next;
    history.track(stateOf(doc));
    await save();
    await applyDoc();
  };

  async function configure(): Promise<void> {
    if (grid === undefined) return;
    await grid.configure({ mode, cols: doc.cols, sort, filter: filterText });
    footText();
  }

  const loadList = async (name: string): Promise<void> => {
    if (store === undefined) return;
    doc = (await store.load(name)) ?? emptyList(name);
    history = createListHistory<ListState>(stateOf(doc));
    toolbar.setLists(listNames, doc.name);
    selected = null;
    await applyDoc();
    await configure();
  };

  const switchList = async (name: string): Promise<void> => {
    if (name !== doc.name) await loadList(name);
  };

  const refreshNames = async (): Promise<void> => {
    if (store === undefined) return;
    listNames = await store.names();
    if (!listNames.includes(doc.name)) await loadList(listNames[0] ?? DEFAULT_LIST_NAME);
    toolbar.setLists(listNames, doc.name);
  };

  const addText = async (text: string): Promise<void> => {
    const tokens = tokenize(text);
    if (tokens.length === 0) {
      say(`Not found: ${text.trim().slice(0, 40)}`);
      return;
    }
    const resolver = ctx.resolveIdentity;
    const capture =
      resolver === undefined
        ? undefined
        : async (q: { readonly symbol: string }) => {
            const id = await resolver(q);
            if (id !== undefined) {
              const info: { assetClass?: string; exchange?: string } = {};
              if (id.assetClass !== undefined) info.assetClass = id.assetClass;
              if (id.exchange !== undefined) info.exchange = id.exchange;
              identities.set(id.figi, info);
            }
            return id;
          };
    const res = await resolvePaste(tokens, capture);
    if (unmounted) return;
    const items = res.items.map((i) => (i.symbol === i.figi ? { figi: i.figi, symbol: demoSecurityByFigi(i.figi)?.symbol ?? i.figi } : i));
    const out = addItems(doc, items);
    const statement = [res.statement, out.statement ?? null].filter((s): s is string => s !== null && s !== "").join(" ");
    say(statement === "" ? null : statement);
    if (out.added > 0) await commit(out.doc);
  };

  const removeFigi = async (figi: string): Promise<void> => {
    const next = removeItem(doc, figi);
    if (next !== doc) await commit(next);
  };

  const restoreState = async (s: ListState): Promise<void> => {
    if (store === undefined) return;
    // QM-LISTS-2: the store may pick another free name (e.g. MAIN_2 when MAIN was taken meanwhile); the
    // list keeps that name, so save() writes only the key the rename created, never another list's.
    let name = doc.name;
    if (s.name !== doc.name) {
      const r = await store.rename(doc.name, s.name);
      if (!r.ok) return;
      name = r.name;
    }
    doc = { v: 1, name, items: s.items.map((i) => ({ ...i })), cols: s.cols === null ? null : [...s.cols] };
    // The history's current state names the list as stored, so a later undo/redo never starts from a stale name.
    if (name !== s.name) history.track(stateOf(doc));
    await save();
    listNames = await store.names();
    toolbar.setLists(listNames, doc.name);
    await applyDoc();
    await configure();
  };

  // ---- keyboard (§4.5 Interaction, §4.5.1 Undo/redo; only these keys are consumed) --------
  const consume = (ev: KeyboardEvent): void => {
    ev.preventDefault();
    ev.stopPropagation();
  };
  const moveSelection = async (dir: 1 | -1): Promise<void> => {
    const g = grid;
    if (g === undefined) return;
    const order = await g.figisInViewOrder();
    if (order.length === 0 || unmounted || engineDown) return;
    const cur = selected === null ? -1 : order.indexOf(selected);
    const nextIndex = cur < 0 ? (dir > 0 ? 0 : order.length - 1) : Math.min(order.length - 1, Math.max(0, cur + dir));
    select(order[nextIndex] ?? null);
  };
  const symbolOf = (figi: string): string => doc.items.find((i) => i.figi === figi)?.symbol ?? figi;
  const onKeyDown = (ev: KeyboardEvent): void => {
    const g = grid;
    if (engineDown || g === undefined) return;
    const t = ev.target;
    const inText = isTextInput(t);
    const inGrid = t instanceof Node && gridHost.contains(t);
    const inToolbar = t instanceof Node && toolbar.el.contains(t);
    const ctrl = ev.ctrlKey || ev.metaKey;
    if (ctrl && !ev.altKey) {
      const k = ev.key.toLowerCase();
      const isUndo = k === "z" && !ev.shiftKey;
      const isRedo = (k === "z" && ev.shiftKey) || (k === "y" && !ev.shiftKey);
      if (!(isUndo || isRedo) || inText || !(inGrid || inToolbar)) return;
      if (isUndo ? !history.canUndo : !history.canRedo) return;
      consume(ev);
      const s = isUndo ? history.undo() : history.redo();
      if (s !== null) void serial(() => restoreState(s));
      return;
    }
    if (ev.altKey || ctrl) return;
    if (ev.key === "/" && !inText) {
      consume(ev);
      toolbar.focusFilter();
      return;
    }
    if (!inGrid || inText || ev.shiftKey) return;
    if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
      consume(ev);
      void serial(() => moveSelection(ev.key === "ArrowDown" ? 1 : -1));
    } else if (ev.key === "Enter" && selected !== null) {
      consume(ev);
      ctx.onNavigateSymbol(selected, symbolOf(selected));
    } else if (ev.key === "Delete" && selected !== null) {
      consume(ev);
      const figi = selected;
      void serial(() => removeFigi(figi));
    }
  };
  root.addEventListener("keydown", onKeyDown);

  // ---- panel host -------------------------------------------------------------------------
  const wireHost = (): void => {
    if (host === undefined) return;
    host.setTitleSuffix(doc.name);
    host.setExportHandler(
      async (format) => {
        const g = grid;
        if (format !== "csv" || g === undefined) throw new Error("export format not offered");
        const data = await g.exportCsv();
        return { filename: `qm-${doc.name.toLowerCase()}.csv`, mime: "text/csv", data };
      },
      ["csv"],
    );
    host.setSettingsRenderer((c) =>
      renderQmSettings(c, {
        getCols: () => doc.cols,
        setCols: (cols) => {
          // The settings list redraws from getCols() at once, so the document changes now; only the
          // save and the grid configure are queued.
          doc = { ...doc, cols };
          history.track(stateOf(doc));
          void serial(async () => {
            await save();
            await configure();
          });
        },
        listName: () => doc.name,
        createList: async (raw) => {
          const s = store;
          if (s === undefined) return null;
          const r = await s.create(raw);
          if (!r.ok) return r.statement;
          await serial(async () => {
            listNames = await s.names();
            await loadList(r.doc.name);
          });
          return null;
        },
        renameList: async (raw) => {
          if (store === undefined) return null;
          const r = await store.rename(doc.name, raw);
          if (!r.ok) return r.statement;
          await serial(async () => {
            doc = { ...doc, name: r.name };
            history.track(stateOf(doc));
            await refreshNames();
            if (!unmounted) host.setTitleSuffix(doc.name);
          });
          return null;
        },
        deleteList: async () => {
          const s = store;
          if (s === undefined) return null;
          // QM-LISTS-1: always reload after the delete, inside the queue. Deleting the only list re-seeds an
          // empty MAIN under the same name, so a name check would keep the deleted rows on screen and the
          // next edit would save them back.
          await serial(async () => {
            await s.delete(doc.name);
            listNames = await s.names();
            await loadList(listNames[0] ?? DEFAULT_LIST_NAME);
          });
          return null;
        },
        exportJson: async () => {
          if (store === undefined) return exportJson([doc], new Date());
          const all: QuoteListDocV1[] = [];
          for (const n of await store.names()) {
            const d = n === doc.name ? doc : await store.load(n);
            if (d !== null) all.push(d);
          }
          return exportJson(all, new Date());
        },
        exportText: () => exportText(doc),
        importText: async (text) => {
          const s = store;
          if (s === undefined) return null;
          const res = parseImport(text, new Set(await s.names()));
          let notFound: string[] = [];
          for (const l of res.lists) {
            const pasted = await resolvePaste(l.tokens, ctx.resolveIdentity);
            notFound = notFound.concat(pasted.notFound);
            const merged = addItems({ v: 1, name: l.name, items: [], cols: l.cols }, [...l.items, ...pasted.items]);
            await s.save(merged.doc);
          }
          await serial(refreshNames);
          const parts: string[] = [];
          if (res.statement !== undefined) parts.push(res.statement);
          if (notFound.length > 0) parts.push(`Not found: ${notFound.join(", ")}`);
          if (res.lists.length === 0 && res.statement === undefined) parts.push("Nothing imported.");
          return parts.length > 0 ? parts.join(" ") : null;
        },
      }),
    );
  };

  // ---- start ------------------------------------------------------------------------------
  const engineUnavailable = (): void => {
    engineDown = true;
    toolbar.setDisabled(true);
    showOverlay(QM_ENGINE_LEAD, QM_ENGINE_REST);
    log.warn("perspective engine unavailable", { panel: ctx.panelId });
  };

  /**
   * SPEC-0020 A6.4: the worker was lost after a successful start. Removes the viewer without awaiting
   * any viewer or client call (calls on a lost client can hang), unsubscribes, releases the lease
   * and shows the A3.4 statement. The error text is never logged or shown. A no-op after unmount.
   */
  const onLost = (): void => {
    if (unmounted || engineDown) return;
    stopSilencePoll();
    signalLost(); // QM-ENGINE-1: a job hung on the lost client no longer blocks the queue
    const g = grid;
    grid = undefined;
    g?.abandon();
    gridHost.replaceChildren(); // also a viewer whose first restore is still pending
    for (const f of [...subs.keys()]) unsubscribe(f);
    pending.clear();
    if (host !== undefined) {
      host.setExportHandler(undefined);
      host.setBusy(false);
    }
    lease?.release();
    lease = undefined;
    selected = null;
    engineUnavailable();
  };

  const onHeaderSort = (gesture: SortGesture): void => {
    if (gesture.kind === "column") sort = nextSort(sort, gesture.key);
    else if (gesture.kind === "clear") sort = sort === null ? null : nextSort(sort, sort.key);
    void serial(configure);
  };

  /**
   * Is the hub the mock (§4.6 (a))? Asked once, of the hub itself (not through the DEMO fallback, so
   * nothing is marked demo-served), with the reference query of the stored first list, keyed by its
   * own FIGIs (an empty key when there is none). A zero-length answer is the mock; a real answer is
   * kept for the first reference load; a rejection (not_ready today) leaves the hub real.
   */
  const probeMock = async (first: QuoteListDocV1 | null): Promise<boolean> => {
    const items = first?.items ?? [];
    const figis = items.map((i) => i.figi);
    const key = figiListKey(figis);
    let buffer: ArrayBuffer;
    try {
      buffer = await ctx.dataHub.queryArrowBatch(datasetQuery(DATASET_SESSION_REF, key, paramsFor(figis, items), asOf()));
    } catch {
      return false;
    }
    if (buffer.byteLength === 0) return true;
    if (figis.length > 0) primedRef = { key, buffer };
    return false;
  };

  /**
   * Picks the lists store (§4.6 demo mode: the in-memory demo list; else C4 or localStorage, §4.1)
   * and loads the first list. A store failure is not an engine failure: the grid keeps running on an
   * in-memory MAIN and the statement stays shown.
   */
  const openLists = async (): Promise<void> => {
    try {
      if (!demo) {
        const real = createListsStore(resolveUserState(ctx, false));
        const mock = await probeMock(await real.peek());
        demo = mock || isDemoStateMode(hub, frozen);
        if (!demo) store = real;
      }
      if (unmounted || engineDown) return;
      if (demo) {
        primedRef = undefined;
        const seed: QuoteListDocV1 = { v: 1, name: DEFAULT_LIST_NAME, items: DEMO_QM_LIST.map((i) => ({ ...i })), cols: null };
        store = createListsStore(resolveUserState(ctx, true), { seed });
      }
      if (store === undefined) return;
      listNames = await store.names();
      const first = listNames[0] ?? DEFAULT_LIST_NAME;
      doc = (await store.load(first)) ?? emptyList(first);
    } catch {
      log.warn("qm lists unavailable");
      listsDown = true;
      primedRef = undefined;
      store = createListsStore(createMemoryUserState());
      listNames = [DEFAULT_LIST_NAME];
      doc = emptyList(DEFAULT_LIST_NAME);
    }
    history = createListHistory<ListState>(stateOf(doc));
  };

  const start = async (): Promise<void> => {
    let leased: PerspectiveLease;
    try {
      leased = await (await loadPerspectiveEngine()).acquirePerspective();
    } catch {
      // A3.4: handled here (never unhandled), one warning without the error text, no retry.
      if (!unmounted) engineUnavailable();
      return;
    }
    if (unmounted) {
      leased.release();
      return;
    }
    lease = leased;
    // A6.4: the handler is attached at once, so a loss is never an unhandled rejection.
    leased.lost.then(undefined, onLost);
    host?.setBusy(true);
    try {
      await openLists();
      if (unmounted || engineDown) return;
      toolbar.setLists(listNames, doc.name);
      const created = await createQmGrid(
        {
          host: gridHost,
          lease: leased,
          tableName: `qm-${ctx.panelId}-${++tableSeq}`,
          onRowClick: (figi) => {
            gridHost.focus({ preventScroll: true });
            select(figi);
            ctx.onNavigateSymbol(figi, symbolOf(figi));
          },
          onRowDoubleClick: () => {
            if (selected !== null) ctx.openFunction?.("DES", { figi: selected, symbolDisplay: symbolOf(selected) });
          },
          onHeaderSort,
          onWidthChange: () => void serial(configure),
        },
        { mode, cols: doc.cols, sort, filter: filterText },
      );
      if (engineDown) {
        created.abandon();
        return;
      }
      if (unmounted) {
        await created.dispose();
        return;
      }
      grid = created;
      toolbar.setDisabled(false);
      say(null);
      wireHost();
      await serial(applyDoc);
      startSilencePoll();
    } catch {
      if (unmounted || engineDown) return;
      // A start failure after the lease: the same A3.4 statement; the viewer is already removed.
      log.warn("qm grid start failed");
      lease?.release();
      lease = undefined;
      engineUnavailable();
    } finally {
      if (!unmounted) host?.setBusy(false);
    }
  };
  void start();

  return {
    setVisible(next: boolean): void {
      if (unmounted || next === visible) return;
      visible = next;
      hub.setVisible(next);
      if (!next) {
        stopSilencePoll();
        return;
      }
      const g = grid;
      if (g !== undefined) {
        for (const [figi, buffer] of pending) {
          if (subs.has(figi)) g.updateQuotes(buffer).catch(() => log.warn("qm quote update failed"));
        }
      }
      pending.clear();
      reportFreshness();
      writeFreshness(rows);
      writeClock(rows);
      refreshReferences();
      startSilencePoll();
    },
    unmount(): void {
      if (unmounted) return;
      unmounted = true;
      root.removeEventListener("keydown", onKeyDown);
      stopSilencePoll();
      for (const f of [...subs.keys()]) unsubscribe(f);
      offDemo();
      hub.dispose();
      const g = grid;
      grid = undefined;
      if (g !== undefined) void g.dispose().catch(() => log.warn("qm grid dispose failed"));
      // A6.1: the viewer leaves the DOM before its lease is released (also one still being restored).
      gridHost.replaceChildren();
      lease?.release();
      lease = undefined;
      if (host !== undefined) {
        host.setExportHandler(undefined);
        host.setSettingsRenderer(undefined);
        host.setTitleSuffix(undefined);
        host.setDemoData(false);
        host.setBusy(false);
      }
      overlayPart?.destroy();
      demoBadge?.destroy();
      toolbar.destroy();
      root.remove();
    },
  };
}
