// Macro widget pack (vertical slice 3): MECO (alias ECO) and ECAL. Discovered by registry/bootstrap.ts
// through the `widgets/*/index.ts` glob (SPEC-0011 A1); no shared index is edited. Both are global
// commands (no security) fed by end-of-day / release data, so their badge is `*`, never STALE.
import type { WidgetRegistration } from "../../registry/contracts";
import { mountEcal } from "./ecal/index";
import { mountMeco } from "./meco/index";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  // The alias ECO resolves to MECO; the modifier (BR | US) picks the region, plain ECO opens BR.
  { codes: ["MECO"], title: "Macro economics", supportedAssetClasses: [], freshnessMode: "eod", mount: mountMeco },
  // FOCUS: the BCB Focus screen (annual medians by year, history of the selected cell) = MECO BR Expectations.
  { codes: ["FOCUS"], title: "BCB Focus", supportedAssetClasses: [], freshnessMode: "eod", mount: mountMeco },
  { codes: ["ECAL"], title: "Economic calendar", supportedAssetClasses: [], freshnessMode: "eod", mount: mountEcal },
];
