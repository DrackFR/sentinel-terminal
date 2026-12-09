// SPEC-0008 core widget pack: DES, G/GIP/GIP5 and QM, plus FA (vertical slice 2). Discovered by registry/bootstrap.ts through
// the `widgets/*/index.ts` glob (SPEC-0011 A1); this pack never edits a shared widgets index.
import type { WidgetRegistration } from "../../registry/contracts";
import { mountChart } from "./chart/widget";
import { mountDes } from "./des/index";
import { mountFa } from "./fa/index";
import { mountQm } from "./qm/index";

/** Mirrors `PRICED` in command-bar/catalog.ts (copied: the pack never imports command-bar/**). */
export const PRICED: readonly string[] = ["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "CC", "PERP", "OPT"];
/** Mirrors `ANY` (every asset class) in command-bar/catalog.ts. */
export const ANY: readonly string[] = ["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "CC", "PERP", "OPT", "PM", "MAC"];

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  // DES and FA show end-of-day bars and filings (live quotes only when a feed exists): `*`, never STALE.
  { codes: ["DES"], title: "Security description", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountDes },
  // The mode comes from ctx.invokedCode (G, GIP or GIP5).
  { codes: ["G", "GIP", "GIP5"], title: "Chart", supportedAssetClasses: ANY, mount: mountChart },
  { codes: ["QM"], title: "Quote monitor", supportedAssetClasses: PRICED, mount: mountQm },
  // Vertical slice 2: issuer statements (EDGAR / CVM filings), equities only.
  { codes: ["FA"], title: "Financial statements", supportedAssetClasses: ["EQ"], freshnessMode: "eod", mount: mountFa },
];
