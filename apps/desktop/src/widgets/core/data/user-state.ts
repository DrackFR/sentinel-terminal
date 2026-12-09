// C4 user state (SPEC-0008 §4.1 C4, §4.6): in demo mode a module-level in-memory store seeded with
// the fixture's 3 G drawings (never persisted, even when C4 exists); else the shell's SQLite store
// when present; otherwise a localStorage adapter under `sentinel.v1.<ns>.<key>`, behind the same interface.
import type { UserStateStore, WidgetMountContext } from "../../../registry/contracts";
import { getLogger } from "../../../telemetry/logger";
import type { Drawing, DrawingsDocV1 } from "../chart/drawings/types";
import type { PriceAdjustmentMode, ScopeClass } from "../chart/core/types";
import { demoDaily } from "./fixtures";

const log = getLogger("widgets.core");

export const DRAWINGS_NS = "chart.drawings";
export const LOCAL_STORAGE_PREFIX = "sentinel.v1.";

/** C4 key of a drawing set: `<FIGI>|<D|I>|<mode>` (§4.4, Q5). */
export function drawingsKey(figi: string, scope: ScopeClass, mode: PriceAdjustmentMode): string {
  return `${figi}|${scope}|${mode}`;
}

/** localStorage key of a C4 entry. */
export function localStorageKey(ns: string, key: string): string {
  return `${LOCAL_STORAGE_PREFIX}${ns}.${key}`;
}

const SEP = "\u0000";

/** A fresh in-memory store (optionally pre-filled). Never touches localStorage. */
export function createMemoryUserState(initial: Iterable<readonly [ns: string, key: string, json: string]> = []): UserStateStore {
  const map = new Map<string, string>();
  for (const [ns, key, json] of initial) map.set(`${ns}${SEP}${key}`, json);
  return {
    get: (ns, key) => Promise.resolve(map.get(`${ns}${SEP}${key}`)),
    put: (ns, key, json) => {
      map.set(`${ns}${SEP}${key}`, json);
      return Promise.resolve();
    },
    delete: (ns, key) => {
      map.delete(`${ns}${SEP}${key}`);
      return Promise.resolve();
    },
  };
}

function availableLocalStorage(): Storage | null {
  try {
    const s = (globalThis as { localStorage?: Storage }).localStorage;
    return s ?? null;
  } catch {
    return null;
  }
}

/**
 * localStorage adapter under `sentinel.v1.<ns>.<key>`. When localStorage is unavailable (no
 * window, privacy mode) it degrades to an in-memory map and logs one warning.
 */
export function createLocalStorageUserState(storage?: Storage): UserStateStore {
  let fallback: UserStateStore | undefined;
  const target = (): Storage | null => storage ?? availableLocalStorage();
  const mem = (): UserStateStore => {
    if (fallback === undefined) {
      fallback = createMemoryUserState();
      log.warn("localStorage unavailable; user state kept in memory for this session");
    }
    return fallback;
  };
  return {
    get(ns, key) {
      const s = target();
      if (s === null) return mem().get(ns, key);
      try {
        return Promise.resolve(s.getItem(localStorageKey(ns, key)) ?? undefined);
      } catch {
        return mem().get(ns, key);
      }
    },
    put(ns, key, json) {
      const s = target();
      if (s === null) return mem().put(ns, key, json);
      try {
        s.setItem(localStorageKey(ns, key), json);
        return Promise.resolve();
      } catch (err) {
        log.warn("localStorage write failed", { ns });
        return Promise.reject(err instanceof Error ? err : new Error("localStorage write failed"));
      }
    },
    delete(ns, key) {
      const s = target();
      if (s === null) return mem().delete(ns, key);
      try {
        s.removeItem(localStorageKey(ns, key));
      } catch {
        log.warn("localStorage delete failed", { ns });
      }
      return Promise.resolve();
    },
  };
}

// ---------------------------------------------------------------------------------------------
// Demo drawings

const YEAR_S = 365 * 86_400;

/** The fixture's 3 `G` drawings for a FIGI (trend line, Fib retracement, text note) over the last year. */
export function buildDemoDrawingsDoc(figi: string, symbol?: string): DrawingsDocV1 {
  const bars = demoDaily(figi, symbol);
  const L = bars.length - 1;
  const tEnd = bars.time[L] ?? 0;
  let first = L;
  while (first > 0 && (bars.time[first - 1] ?? 0) > tEnd - YEAR_S) first--;
  const span = L - first;
  const at = (i: number): number => Math.max(first, Math.min(L, i));
  const pt = (i: number, col: Float64Array): { t: number; p: number } => ({ t: bars.time[at(i)] ?? 0, p: col[at(i)] ?? 0 });

  // 1Y extremes for the retracement, in time order.
  let hiI = first;
  let loI = first;
  for (let i = first; i <= L; i++) {
    if ((bars.high[i] ?? -Infinity) > (bars.high[hiI] ?? -Infinity)) hiI = i;
    if ((bars.low[i] ?? Infinity) < (bars.low[loI] ?? Infinity)) loI = i;
  }
  const a = Math.min(hiI, loI);
  const b = Math.max(hiI, loI) === a ? Math.min(L, a + 1) : Math.max(hiI, loI);
  const noteI = at(first + Math.round(span * 0.75));
  const trendA = first + Math.round(span * 0.1);
  const trendB = first + Math.round(span * 0.9);

  const items: Drawing[] = [
    {
      id: "demo-trend-1",
      kind: "trend",
      points: [pt(trendA, bars.low), pt(trendB, bars.low)],
      style: { color: "series-1", width: 2, dash: "solid" },
      locked: false,
      hidden: false,
    },
    {
      id: "demo-fib-1",
      kind: "fib-retracement",
      points: [pt(a, a === hiI ? bars.high : bars.low), pt(b, b === hiI ? bars.high : bars.low)],
      style: { color: "accent", width: 1, dash: "solid" },
      locked: false,
      hidden: false,
    },
    {
      id: "demo-text-1",
      kind: "text",
      points: [{ t: bars.time[noteI] ?? 0, p: Math.round((bars.high[noteI] ?? 0) * 1.03 * 100) / 100 }],
      style: { color: "series-3", width: 1, dash: "solid" },
      text: "Demo note: synthetic annotation",
      locked: false,
      hidden: false,
    },
  ];
  return { v: 1, figi, scope: "D", mode: "SplitAdjusted", items };
}

const demoMap = new Map<string, string>();
const demoTouched = new Set<string>();
const SEEDED_KEY_RE = /^([^|]+)\|D\|SplitAdjusted$/;

function demoKey(ns: string, key: string): string {
  return `${ns}${SEP}${key}`;
}

/**
 * Seeds the demo store with the fixture drawings of a FIGI under `chart.drawings`,
 * `<FIGI>|D|SplitAdjusted` (unless that key was already written or deleted) and returns the doc.
 */
export function seedDemoDrawings(figi: string, symbol?: string): DrawingsDocV1 {
  const doc = buildDemoDrawingsDoc(figi, symbol);
  const k = demoKey(DRAWINGS_NS, drawingsKey(figi, "D", "SplitAdjusted"));
  if (!demoTouched.has(k)) {
    demoMap.set(k, JSON.stringify(doc));
    demoTouched.add(k);
  }
  return doc;
}

/** The module-level demo store: in memory only; a FIGI's seeded drawings appear on first read. */
const demoStore: UserStateStore = {
  get(ns, key) {
    const k = demoKey(ns, key);
    if (ns === DRAWINGS_NS && !demoTouched.has(k)) {
      const m = SEEDED_KEY_RE.exec(key);
      if (m?.[1] !== undefined) seedDemoDrawings(m[1]);
    }
    return Promise.resolve(demoMap.get(k));
  },
  put(ns, key, json) {
    const k = demoKey(ns, key);
    demoTouched.add(k);
    demoMap.set(k, json);
    return Promise.resolve();
  },
  delete(ns, key) {
    const k = demoKey(ns, key);
    demoTouched.add(k);
    demoMap.delete(k);
    return Promise.resolve();
  },
};

export function demoUserState(): UserStateStore {
  return demoStore;
}

/** Clears the demo store (tests). */
export function resetDemoUserState(): void {
  demoMap.clear();
  demoTouched.clear();
}

let localAdapter: UserStateStore | undefined;

/**
 * The demo memory store in demo mode (§4.6: in-memory, seeded, never persisted — even when the shell
 * provides C4); else the C4 store when the shell provides one; else localStorage. Decide `demo`
 * with `isDemoStateMode` (data/demo-hub.ts): the frozen demo workspace or a mock DataHub only.
 */
export function resolveUserState(ctx: WidgetMountContext, demo: boolean): UserStateStore {
  if (demo) {
    // Seed with the display symbol, so the fixture drawings sit on the same demo series the chart shows
    // when the FIGI is a placeholder (the shell's mock path). Idempotent; a touched key is never re-seeded.
    const figi = ctx.canonicalFigi;
    const symbol = ctx.symbolDisplay?.trim().split(/\s+/)[0];
    if (figi !== undefined && figi !== "" && symbol !== undefined && symbol !== "") seedDemoDrawings(figi, symbol);
    return demoStore;
  }
  if (ctx.userState !== undefined) return ctx.userState;
  localAdapter ??= createLocalStorageUserState();
  return localAdapter;
}
