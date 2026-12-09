// Shared data-layer types and demo constants (SPEC-0008 §4.6).
import type { WidgetMountContext } from "../../../registry/contracts";

/** The shell's freshness meta, reached through the frozen contract (the pack never imports shell/**). */
export type FreshnessMeta = Parameters<WidgetMountContext["onFreshnessChange"]>[0];
export type FreshnessCode = FreshnessMeta["code"];

/** The single UI 2.0 demo instant (SPEC-0020 §4.14): NY 10:45:01. */
export const DEMO_INSTANT_ISO = "2026-12-07T15:45:01Z";
export const DEMO_INSTANT_MS = Date.parse(DEMO_INSTANT_ISO);

export const DEMO_ENTITLEMENT_NOTE = "Demo data: deterministic fixture, not market data";

/** Visible label of data served by a personal-use source (owner decision 2026-12-09). */
export const PERSONAL_USE_LABEL = "Personal use";
export const PERSONAL_USE_NOTE = "Personal use: unofficial source, never redistributed";
/** `sourceProvider` of stored bars served by a personal-use source (no vendor name in UI text). */
export const PERSONAL_USE_SOURCE = "personal use";

/** Freshness reported by every demo-served input (§4.6). */
export function demoMeta(): FreshnessMeta {
  return { code: "*", sourceProvider: "demo", updatedAtUtc: DEMO_INSTANT_ISO, entitlementNote: DEMO_ENTITLEMENT_NOTE };
}
