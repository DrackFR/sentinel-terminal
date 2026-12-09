// Market monitors pack (SPEC-0021, UI 2.0). Discovered by registry/bootstrap.ts through the
// `widgets/*/index.ts` glob (SPEC-0011 A1); no shared index is edited. Vertical slice 4 ships WEI/WEIF on
// host-served data (SPEC-0021 A2); the other monitors of §4.0.3 land in later slices.
import type { WidgetRegistration } from "../../registry/contracts";
import "./monitors.css";
import { mountWei } from "./wei/index";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  // WEIF opens in Futures mode. Index levels are delayed or end-of-day, so the badge is `*`, never STALE.
  { codes: ["WEI", "WEIF"], title: "World equity indices", supportedAssetClasses: [], freshnessMode: "eod", mount: mountWei },
];
