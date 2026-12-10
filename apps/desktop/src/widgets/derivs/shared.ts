// Shared bits of the derivatives / FX pack (SPEC-0021 A5): symbol mapping from the panel's listing, the
// honest empty statements and the "still loading" test. The frame and poller are the monitors' ones.
import type { WidgetMountContext } from "../../registry/contracts";
import { classifyFreshness } from "../../shell/FreshnessBadge";
import { needsPersonalUse, NOT_KNOWN_AS_OF, reasonText } from "../monitors/shared/panel";

export const B3_EXCHANGES: readonly string[] = ["B3", "BZ", "BVMF", "SA"];
const B3_TICKER = /^[A-Z]{4}\d{1,2}$/;
const PLAIN = /^[A-Z0-9][A-Z0-9.\-=^]{0,23}$/;

/** `PETR4 B3` → `PETR4.SA`, `AAPL US` → `AAPL`, `vale3` → `VALE3.SA`; null when not a plain ticker. */
export function hostSymbol(text: string | undefined): string | null {
  const parts = (text ?? "").trim().toUpperCase().split(/\s+/);
  const ticker = parts[0] ?? "";
  if (!PLAIN.test(ticker)) return null;
  if (ticker.endsWith(".SA")) return ticker;
  const ex = parts[1];
  if ((ex !== undefined && B3_EXCHANGES.includes(ex)) || B3_TICKER.test(ticker)) return `${ticker}.SA`;
  return ticker;
}

const QUOTE_SUFFIXES = ["USDT", "USDC", "-USD", "USD", "-PERP", "PERP"];

/** A coin from the listing: `BTCUSDT` → `BTC`, `eth-usd` → `ETH`, `SOL PERP` → `SOL`. */
export function coinOf(text: string | undefined, fallback = "BTC"): string {
  let t = (text ?? "").trim().toUpperCase().split(/\s+/)[0] ?? "";
  for (const s of QUOTE_SUFFIXES) {
    if (t.length > s.length && t.endsWith(s)) {
      t = t.slice(0, -s.length);
      break;
    }
  }
  return /^[A-Z0-9]{1,12}$/.test(t) ? t : fallback;
}

/** The panel's ticker for an underlying, or `fallback`. */
export function symbolOf(ctx: WidgetMountContext, fallback: string): string {
  return hostSymbol(ctx.symbolDisplay) ?? fallback;
}

/** The host is still fetching (cold start, refresh, or a value captured after the request's cutoff). */
export function unsettled(state: string, reason: string | null, refreshing: boolean): boolean {
  return refreshing || state === "pending" || reason === NOT_KNOWN_AS_OF;
}

/** The statement shown instead of values for a host reason, or null when values are expected. */
export function reasonStatement(reason: string | null, what: string): { lead: string; rest: string } | null {
  if (reason === null) return null;
  if (reason === NOT_KNOWN_AS_OF) return { lead: `Loading ${what}…`, rest: "The first fetch is still running; the panel asks again on its own." };
  if (needsPersonalUse(reason))
    return { lead: `No source for ${what}.`, rest: "This panel's only source is personal use, switched off in SET. Turn personal-use sources back on in SET." };
  if (reason === "NOT_COVERED")
    return { lead: `${what[0]?.toUpperCase() ?? ""}${what.slice(1)} are not covered for this market.`, rest: "No wired source covers this market, so nothing is shown." };
  if (reason === "MISSING_CREDENTIAL" || reason === "VAULT_LOCKED")
    return { lead: `No key for ${what}.`, rest: reason === "VAULT_LOCKED" ? "Unlock the vault in Settings; this source needs a stored key." : "Add the provider key in Settings (B3 data comes from brapi Pro)." };
  if (reason === "NOT_LISTED") return { lead: `Not listed.`, rest: `The venue has no ${what} for this symbol.` };
  return { lead: `${what[0]?.toUpperCase() ?? ""}${what.slice(1)} are unavailable.`, rest: `The source answered: ${reasonText(reason)}.` };
}

/**
 * Yahoo stamps an expiry at 00:00 UTC of its date; US listed options stop trading at the 16:00 New York close,
 * 21:00 UTC (20:00 in daylight time, an hour that does not matter at this precision).
 */
export const EXPIRY_CLOSE_OFFSET_S = 21 * 3600;

/** Days from `nowMs` to the close of an expiry date given in unix seconds (fractional). */
export function daysTo(expiryS: number, nowMs: number): number {
  return ((expiryS + EXPIRY_CLOSE_OFFSET_S) * 1000 - nowMs) / 86_400_000;
}

/** `2026-12-18` from unix seconds. */
export function isoDay(expiryS: number): string {
  return new Date(expiryS * 1000).toISOString().slice(0, 10);
}

/** `14:03:05` (UTC) from epoch ms. */
export function hms(ms: number): string {
  return new Date(ms).toISOString().slice(11, 19);
}

/** OVME's modifier for a contract: `C180@1767916800` (side, strike, expiry in unix seconds). */
export function ovmeModifier(side: "call" | "put", strike: number, expiryS: number): string {
  return `${side === "call" ? "C" : "P"}${strike}@${expiryS}`;
}

export function parseOvmeModifier(text: string | undefined): { side: "call" | "put"; strike: number; expiry: number } | null {
  const m = /^([CP])(\d+(?:\.\d+)?)@(\d{9,11})$/i.exec((text ?? "").trim());
  if (m === null) return null;
  return { side: m[1]?.toUpperCase() === "C" ? "call" : "put", strike: Number(m[2]), expiry: Number(m[3]) };
}

export const pctOf = (fraction: number | null): number | null => (fraction === null ? null : fraction * 100);
export const toneOfSign = (v: number | null): "neutral" | "up" | "down" => (v === null || v === 0 ? "neutral" : v > 0 ? "up" : "down");

/**
 * The panel context with live freshness: the shared frame reports `*` (delayed), which is wrong for venue data
 * polled every few seconds; while `live()` holds, the badge is classified from the capture age (A / L / S).
 */
export function liveFreshnessCtx(ctx: WidgetMountContext, live: () => boolean = () => true): WidgetMountContext {
  return {
    ...ctx,
    onFreshnessChange: (meta) => {
      if (!live() || meta.code !== "*" || meta.sourceProvider === "demo") return ctx.onFreshnessChange(meta);
      const { entitlementNote: _note, ...rest } = meta;
      ctx.onFreshnessChange({ ...rest, code: classifyFreshness(Math.max(0, Date.now() - Date.parse(meta.updatedAtUtc))) });
    },
  };
}
