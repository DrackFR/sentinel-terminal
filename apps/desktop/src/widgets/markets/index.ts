// Markets batch D pack (SPEC-0021 A5): HP and BETA over stored daily bars, GC and WIRP over the host's
// `market.rates`. Discovered by registry/bootstrap.ts through the `widgets/*/index.ts` glob (SPEC-0011
// A1); no shared index is edited. GIP lives in the core chart widget, FOCUS in the macro pack.
import type { WidgetRegistration } from "../../registry/contracts";
import "./markets.css";
import { mountBeta, mountHp } from "./history";
import { mountRates } from "./rates";

/** Mirrors `PRICED` in command-bar/catalog.ts. */
const PRICED = ["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "CC", "PERP", "OPT"];

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  // Stored end-of-day bars: the badge is `*`, never STALE.
  { codes: ["HP"], title: "Historical prices", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountHp },
  { codes: ["BETA"], title: "Beta", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountBeta },
  // FRED end-of-day yields, delayed futures (personal use) and the weekly Focus survey.
  { codes: ["GC"], title: "Yield curves", supportedAssetClasses: [], freshnessMode: "eod", mount: mountRates },
  { codes: ["WIRP"], title: "Implied policy rates", supportedAssetClasses: [], freshnessMode: "eod", mount: mountRates },
];
