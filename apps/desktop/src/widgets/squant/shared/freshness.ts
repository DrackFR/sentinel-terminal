// Freshness of an app run from its output metadata (SPEC-0016 §4.5, Rule D5): demo → `*` with
// sourceProvider "demo"; fixed historical `as_of` → `*`; otherwise the age of `squant.max_known_at`
// through the shell's A/L/S thresholds (mirrored here: widgets never import the shell).
import { META } from "../apps/contracts";
import type { WidgetMountContext } from "../../../registry/contracts";

export type FreshnessMeta = Parameters<WidgetMountContext["onFreshnessChange"]>[0];

/** Shell thresholds (shell/FreshnessBadge.ts): A < 1 min, L ≤ 20 min, else S. */
export const LIVE_MAX_AGE_MS = 60_000;
export const RECENT_MAX_AGE_MS = 20 * 60_000;

export function runFreshness(metas: readonly ReadonlyMap<string, string>[], runAsOf: string, nowMs: number = Date.now()): FreshnessMeta {
  const demo = metas.length > 0 && metas.every((m) => m.get(META.demo) === "true");
  const asOf = metas.find((m) => m.has(META.asOf))?.get(META.asOf) ?? runAsOf;
  if (demo) return { code: "*", sourceProvider: "demo", updatedAtUtc: asOf };
  if (runAsOf !== "now") return { code: "*", sourceProvider: "squant", updatedAtUtc: runAsOf };
  const known = metas
    .map((m) => Date.parse(m.get(META.maxKnownAt) ?? ""))
    .filter((t) => Number.isFinite(t))
    .reduce((a, b) => Math.max(a, b), Number.NEGATIVE_INFINITY);
  if (!Number.isFinite(known)) return { code: "S", sourceProvider: "squant", updatedAtUtc: new Date(0).toISOString() };
  const age = Math.max(0, nowMs - known);
  const code = age < LIVE_MAX_AGE_MS ? "A" : age <= RECENT_MAX_AGE_MS ? "L" : "S";
  return { code, sourceProvider: "squant", updatedAtUtc: new Date(known).toISOString() };
}

/** Fixed demo freshness for demo surfaces that are not app runs (Studio, Help Center, gallery). */
export function demoFreshness(asOf: string): FreshnessMeta {
  return { code: "*", sourceProvider: "demo", updatedAtUtc: asOf };
}
