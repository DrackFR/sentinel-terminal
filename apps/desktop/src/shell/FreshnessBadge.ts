// Freshness badge (Rule D5). Colors come exclusively from design tokens.

export type FreshnessCode = "A" | "L" | "S" | "STALE" | "*";

export interface FreshnessMeta {
  code: FreshnessCode;
  sourceProvider: string;
  updatedAtUtc: string;
  entitlementNote?: string;
}

/** Token backing each badge state (spec 4.3). */
export const FRESHNESS_COLOR_TOKEN: Readonly<Record<FreshnessCode, string>> = {
  A: "--semantic-up",
  L: "--text-primary",
  S: "--semantic-warn",
  STALE: "--semantic-warn",
  "*": "--semantic-warn",
};

export const FRESHNESS_DESCRIPTION: Readonly<Record<FreshnessCode, string>> = {
  A: "Live (< 1 min)",
  L: "Recent (1-20 min)",
  S: "Stale (obsolete)",
  STALE: "Stale (obsolete)",
  "*": "Delayed / end-of-day",
};

export const LIVE_MAX_AGE_MS = 60_000;
export const RECENT_MAX_AGE_MS = 20 * 60_000;

/** Classifies a quote age. `delayed` marks vendor-delayed or EOD surfaces. */
export function classifyFreshness(ageMs: number, delayed = false): FreshnessCode {
  if (delayed) {
    return "*";
  }
  if (ageMs < LIVE_MAX_AGE_MS) {
    return "A";
  }
  if (ageMs <= RECENT_MAX_AGE_MS) {
    return "L";
  }
  return "S";
}

export const EPOCH_UTC = new Date(0).toISOString();
const PLAUSIBLE_AFTER_MS = Date.UTC(2000, 0, 1);
/** Clock-skew tolerance: anything further in the future is invalid (never fresh). */
export const FUTURE_SKEW_MS = 5_000;

/** Placeholder freshness for data that has not arrived yet: never `A`. */
export function pendingFreshness(): FreshnessMeta {
  return { code: "STALE", sourceProvider: "pending", updatedAtUtc: EPOCH_UTC };
}

/** Epoch-dated, unparsable, pre-2000 or future timestamps are implausible. */
export function isPlausibleTimestamp(iso: string, nowMs: number = Date.now()): boolean {
  const t = Date.parse(iso);
  return Number.isFinite(t) && t >= PLAUSIBLE_AFTER_MS && t <= nowMs + FUTURE_SKEW_MS;
}

/**
 * Rule D5 guard: an implausible timestamp can never present as fresh, and a
 * claimed `A`/`L` is re-checked against its actual age. `*` and `S`/`STALE` pass through.
 */
export function normalizeFreshness(meta: FreshnessMeta, nowMs: number = Date.now()): FreshnessMeta {
  if (!isPlausibleTimestamp(meta.updatedAtUtc, nowMs)) {
    return { ...meta, code: "STALE" };
  }
  if (meta.code === "A" || meta.code === "L") {
    const code = classifyFreshness(Math.max(0, nowMs - Date.parse(meta.updatedAtUtc)));
    return code === meta.code ? meta : { ...meta, code };
  }
  return meta;
}

/**
 * Milliseconds until `meta` crosses its next age threshold (A -> L at 1 min,
 * L -> S past 20 min), or undefined when no time-based transition applies.
 */
export function msUntilNextThreshold(meta: FreshnessMeta, nowMs: number = Date.now()): number | undefined {
  if (!isPlausibleTimestamp(meta.updatedAtUtc, nowMs)) {
    return undefined;
  }
  const age = Math.max(0, nowMs - Date.parse(meta.updatedAtUtc));
  if (meta.code === "A") {
    return Math.max(1, LIVE_MAX_AGE_MS - age);
  }
  if (meta.code === "L") {
    return Math.max(1, RECENT_MAX_AGE_MS - age + 1);
  }
  return undefined;
}

export function createFreshnessBadge(meta: FreshnessMeta): HTMLElement {
  const el = document.createElement("span");
  el.className = "freshness-badge";
  updateFreshnessBadge(el, meta);
  return el;
}

export function updateFreshnessBadge(el: HTMLElement, meta: FreshnessMeta): void {
  el.dataset["code"] = meta.code;
  el.dataset["token"] = FRESHNESS_COLOR_TOKEN[meta.code];
  el.style.setProperty("color", `var(${FRESHNESS_COLOR_TOKEN[meta.code]})`);
  el.textContent = meta.code;
  const parts = [
    FRESHNESS_DESCRIPTION[meta.code],
    `source ${meta.sourceProvider}`,
    `updated ${meta.updatedAtUtc}`,
  ];
  if (meta.entitlementNote !== undefined) {
    parts.push(meta.entitlementNote);
  }
  el.title = parts.join(" | ");
  el.setAttribute("aria-label", `Data freshness ${meta.code}: ${FRESHNESS_DESCRIPTION[meta.code]}`);
}
