// Mock dispatcher (Wave 2): turns a parsed command into a placeholder panel
// spec showing the parsed context, canonical FIGI placeholder and freshness badge.
import { mockFreshness } from "../registry/mock-datahub";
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
        title: `${parsed.symbol} ${parsed.command.code}`,
        symbol: parsed.symbol,
        figi: known?.figi ?? mockFigi(parsed.symbol),
        freshness: mockFreshness("A"),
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
        title: parsed.command.code,
        freshness: mockFreshness("L"),
      };
      if (parsed.modifier !== undefined) spec.modifier = parsed.modifier;
      return spec;
    }
    case "dot":
      return {
        commandCode: `.${parsed.name}`,
        title: `.${parsed.name}`,
        ...(parsed.args.length > 0 ? { modifier: parsed.args.join(" ") } : {}),
        freshness: mockFreshness("*"),
      };
    case "copilot":
      return {
        commandCode: "NASK",
        title: `NASK ${parsed.prefix}`,
        modifier: parsed.query,
        freshness: mockFreshness("L"),
      };
  }
}

export function planCommand(input: string): DispatchPlan {
  const result = parseCommandInput(input);
  if (!result.ok) {
    log.debug("parse rejected", { error: result.error });
    return { ok: false, error: result.error };
  }
  return { ok: true, spec: planFromParsed(result.value), parsed: result.value };
}
