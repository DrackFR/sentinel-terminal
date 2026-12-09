// Market monitors pack (SPEC-0021, UI 2.0). Discovered by registry/bootstrap.ts through the
// `widgets/*/index.ts` glob (SPEC-0011 A1); no shared index is edited. WEI/WEIF (A2), then CRYP, TOP/N and
// CENB (A3) ship on host-served data; the other monitors of §4.0.3 land in later slices.
import type { WidgetRegistration } from "../../registry/contracts";
import "./monitors.css";
import { mountCenb } from "./cenb/index";
import { mountCryp } from "./cryp/index";
import { mountNews } from "./news/index";
import { mountWei } from "./wei/index";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  // WEIF opens in Futures mode. Index levels are delayed or end-of-day, so the badge is `*`, never STALE.
  { codes: ["WEI", "WEIF"], title: "World equity indices", supportedAssetClasses: [], freshnessMode: "eod", mount: mountWei },
  { codes: ["CRYP"], title: "Crypto monitor", supportedAssetClasses: [], freshnessMode: "live", mount: mountCryp },
  // N stays Planned in the catalog (no ticker-resolved news source); its widget is the same feed filtered by FIGI.
  { codes: ["TOP", "N"], title: "News", supportedAssetClasses: [], freshnessMode: "live", mount: mountNews },
  { codes: ["CENB"], title: "Central banks", supportedAssetClasses: [], freshnessMode: "eod", mount: mountCenb },
];
