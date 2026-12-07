// Mock dispatcher (Wave 2): turns a parsed command into a placeholder panel
// spec showing the parsed context, canonical FIGI placeholder and freshness badge.
import { pendingFreshness } from "../shell/FreshnessBadge";
import type { PanelSpec } from "../shell/layout";
import { getLogger } from "../telemetry/logger";
import type { AssetClass } from "./catalog";
import { parseCommandInput, type ParsedCommand } from "./parser";
import { lookupSymbol, mockFigi } from "./symbols";

const log = getLogger("dispatcher");

export type DispatchPlan =
  | { ok: true; spec: PanelSpec; parsed: ParsedCommand }
  | { ok: false; error: string };

/** Canonical identity for a typed symbol (Rule D1). */
export interface ResolvedIdentity {
  figi: string;
  exchange?: string;
  assetClass?: AssetClass;
}

/** Maps a typed (ASCII upper-cased) symbol to its canonical identity, or undefined when unverified. */
export type IdentityResolver = (symbol: string) => ResolvedIdentity | undefined;

/**
 * Mock path ONLY (Wave 2 mock DataHub): deterministic placeholder FIGIs from the
 * mock directory, and synthetic ones for unknown tickers. Never used with a live
 * DataHub, where a synthetic FIGI would become a live `market:quote:<FIGI>` topic (S4/D2).
 */
export const mockIdentityResolver: IdentityResolver = (symbol) => {
  const known = lookupSymbol(symbol);
  if (known === undefined) {
    return { figi: mockFigi(symbol) };
  }
  return { figi: known.figi, exchange: known.exchange, assetClass: known.assetClass };
};

/**
 * Live path: the frozen contracts (registry/contracts.ts, A2) define no verified
 * identity-resolution call, so nothing is resolved here and no FIGI is ever invented.
 * The panel stays pending until a canonical identity is supplied (deferred to SPEC-0006).
 */
export const unresolvedIdentity: IdentityResolver = () => undefined;

export function planFromParsed(parsed: ParsedCommand, resolveIdentity: IdentityResolver = unresolvedIdentity): PanelSpec {
  switch (parsed.kind) {
    case "security": {
      const identity = resolveIdentity(parsed.symbol);
      const spec: PanelSpec = {
        commandCode: parsed.command.code,
        invokedCode: parsed.invokedCode,
        title: `${parsed.symbol} ${parsed.invokedCode}`,
        symbol: parsed.symbol,
        freshness: pendingFreshness(),
      };
      if (identity !== undefined) spec.figi = identity.figi;
      const exchange = parsed.exchange ?? identity?.exchange;
      const assetClass = parsed.assetClass ?? identity?.assetClass;
      if (exchange !== undefined) spec.exchange = exchange;
      if (assetClass !== undefined) spec.assetClass = assetClass;
      if (parsed.modifier !== undefined) spec.modifier = parsed.modifier;
      return spec;
    }
    case "global": {
      const spec: PanelSpec = {
        commandCode: parsed.command.code,
        invokedCode: parsed.invokedCode,
        title: parsed.invokedCode,
        freshness: pendingFreshness(),
      };
      if (parsed.modifier !== undefined) spec.modifier = parsed.modifier;
      return spec;
    }
    case "dot":
      return {
        commandCode: `.${parsed.name}`,
        invokedCode: `.${parsed.name}`,
        title: `.${parsed.name}`,
        ...(parsed.args.length > 0 ? { modifier: parsed.args.join(" ") } : {}),
        freshness: pendingFreshness(),
      };
    case "copilot":
      return {
        commandCode: "NASK",
        invokedCode: "NASK",
        title: `NASK ${parsed.prefix}`,
        modifier: parsed.query,
        freshness: pendingFreshness(),
      };
  }
}

/**
 * Parses and plans one command line. `resolveIdentity` defaults to the live-safe
 * resolver (no FIGI); the shell passes `mockIdentityResolver` only on the mock path.
 */
export function planCommand(input: string, resolveIdentity: IdentityResolver = unresolvedIdentity): DispatchPlan {
  const result = parseCommandInput(input);
  if (!result.ok) {
    // Parser messages echo user input (S5): log only the stable error kind.
    log.debug("parse rejected", { code: result.code });
    return { ok: false, error: result.error };
  }
  return { ok: true, spec: planFromParsed(result.value, resolveIdentity), parsed: result.value };
}
