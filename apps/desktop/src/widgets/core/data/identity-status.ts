// What a security panel says when it has no FIGI (live QA pass A): never "no security selected"
// while the selector shows a ticker. `resolving` while the live lookup runs; `unresolved` when no
// listing matched what was typed.
import type { WidgetMountContext } from "../../../registry/contracts";

export interface MissingSecurityText {
  readonly lead: string;
  readonly rest: string;
}

/** The statement for a panel without a FIGI, or undefined when nothing was typed (keep the widget's own). */
export function missingSecurityText(ctx: Pick<WidgetMountContext, "symbolDisplay" | "identityStatus" | "commandCode">): MissingSecurityText | undefined {
  const sym = ctx.symbolDisplay?.trim() ?? "";
  if (sym === "") return undefined;
  const ticker = sym.split(/\s+/)[0] ?? sym;
  if (ctx.identityStatus === "resolving") {
    return { lead: `Looking up ${sym}…`, rest: "Matching the ticker to its listing." };
  }
  return {
    lead: `${sym}: no listing found.`,
    rest: `Check the ticker, or add the exchange: ${ticker} B3 ${ctx.commandCode} for Brazil, ${ticker} US ${ctx.commandCode} for the US.`,
  };
}
