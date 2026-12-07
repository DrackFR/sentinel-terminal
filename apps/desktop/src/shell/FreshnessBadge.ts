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
