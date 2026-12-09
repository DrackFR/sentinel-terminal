// Freshness badge (Rule D5). Colors come exclusively from design tokens; the semantics are those of
// SPEC-0005/0011, only the visuals are UI 2.0 (SPEC-0020 §4.7).
import { attachTooltip } from "../ui/Tooltip";

export type FreshnessCode = "A" | "L" | "S" | "STALE" | "*";

export interface FreshnessMeta {
  code: FreshnessCode;
  sourceProvider: string;
  updatedAtUtc: string;
  entitlementNote?: string;
}

/** Token backing each badge state (SPEC-0020 §4.7). */
export const FRESHNESS_COLOR_TOKEN: Readonly<Record<FreshnessCode, string>> = {
  A: "--accent",
  L: "--text-muted",
  S: "--warn",
  STALE: "--warn",
  "*": "--warn",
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

/** `sourceProvider` of the placeholder below. */
export const PENDING_SOURCE = "pending";

/** Placeholder freshness for data that has not arrived yet: never `A`. */
export function pendingFreshness(): FreshnessMeta {
  return { code: "STALE", sourceProvider: PENDING_SOURCE, updatedAtUtc: EPOCH_UTC };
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

/** SPEC-0005 tooltip wording: description | source | updated | entitlement note. */
export function freshnessTooltip(meta: FreshnessMeta): string {
  const parts = [FRESHNESS_DESCRIPTION[meta.code], `source ${meta.sourceProvider}`, `updated ${meta.updatedAtUtc}`];
  if (meta.entitlementNote !== undefined) {
    parts.push(meta.entitlementNote);
  }
  return parts.join(" | ");
}

/**
 * The badge: a button holding a 5px dot and the code letter (its textContent is the code alone).
 * The kit tooltip reads `data-tip`; the panel wires the A1 popover on activation.
 */
export function createFreshnessBadge(meta: FreshnessMeta): HTMLButtonElement {
  const el = document.createElement("button");
  el.type = "button";
  el.className = "freshness-badge";
  el.setAttribute("aria-haspopup", "dialog");
  el.setAttribute("aria-expanded", "false");
  const dot = document.createElement("span");
  dot.className = "freshness-badge__dot";
  dot.setAttribute("aria-hidden", "true");
  el.append(dot, document.createTextNode(""));
  updateFreshnessBadge(el, meta);
  attachTooltip(el, () => el.dataset["tip"] ?? "");
  return el;
}

export function updateFreshnessBadge(el: HTMLElement, meta: FreshnessMeta): void {
  el.dataset["code"] = meta.code;
  el.dataset["token"] = FRESHNESS_COLOR_TOKEN[meta.code];
  el.style.setProperty("color", `var(${FRESHNESS_COLOR_TOKEN[meta.code]})`);
  const text = el.lastChild;
  if (text !== null && text.nodeType === Node.TEXT_NODE) {
    text.textContent = meta.code;
  } else {
    el.append(document.createTextNode(meta.code));
  }
  el.dataset["tip"] = freshnessTooltip(meta);
  el.setAttribute("aria-label", `Data freshness ${meta.code}: ${FRESHNESS_DESCRIPTION[meta.code]}`);
}
