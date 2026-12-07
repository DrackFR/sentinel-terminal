// Mock dispatcher (Wave 2): turns a parsed command into a placeholder panel
// spec showing the parsed context, canonical FIGI placeholder and freshness badge.
import { pendingFreshness } from "../shell/FreshnessBadge";
import type { PanelSpec } from "../shell/layout";
import { getLogger } from "../telemetry/logger";
import { parseCommandInput, type ParsedCommand } from "./parser";
import { lookupSymbol, mockFigi } from "./symbols";

const log = getLogger("dispatcher");

export type DispatchPlan =
  | { ok: true; spec: PanelSpec; parsed: ParsedCommand }
  | { ok: false; error: string };

export function planFromParsed(parsed: ParsedCommand): PanelSpec {
  switch (parsed.kind) {
    case "security": {
      const known = lookupSymbol(parsed.symbol);
      const spec: PanelSpec = {
        commandCode: parsed.command.code,
        invokedCode: parsed.invokedCode,
        title: `${parsed.symbol} ${parsed.invokedCode}`,
        symbol: parsed.symbol,
        figi: known?.figi ?? mockFigi(parsed.symbol),
        freshness: pendingFreshness(),
      };
      const exchange = parsed.exchange ?? known?.exchange;
      const assetClass = parsed.assetClass ?? known?.assetClass;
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

export function planCommand(input: string): DispatchPlan {
  const result = parseCommandInput(input);
  if (!result.ok) {
    // Parser messages echo user input (S5): log only the stable error kind.
    log.debug("parse rejected", { code: result.code });
    return { ok: false, error: result.error };
  }
  return { ok: true, spec: planFromParsed(result.value), parsed: result.value };
}
