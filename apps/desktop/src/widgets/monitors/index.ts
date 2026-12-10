// Market monitors pack (SPEC-0021, UI 2.0). Discovered by registry/bootstrap.ts through the
// `widgets/*/index.ts` glob (SPEC-0011 A1); no shared index is edited. Vertical slice 4 ships WEI/WEIF on
// host-served data (SPEC-0021 A2); batch A ships GLCO, MOST, IMAP and GRID (A3); batch B ships CRYP, TOP/N
// and CENB (A4).
import type { WidgetRegistration } from "../../registry/contracts";
import "./monitors.css";
import { mountBas } from "./bas/index";
import { mountCenb } from "./cenb/index";
import { mountCryp } from "./cryp/index";
import { mountGlco } from "./glco/index";
import { mountGrid } from "./grid/index";
import { mountHeatmap } from "./heatmap/index";
import { mountMost } from "./most/index";
import { mountNews } from "./news/index";
import { mountWei } from "./wei/index";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  // Index levels are delayed or end-of-day, so the badge is `*`, never STALE. WEIF (the futures board) is in the
  // batch U pack (widgets/boardu) since PersonalBB parity batch U.
  { codes: ["WEI"], title: "World equity indices", supportedAssetClasses: [], freshnessMode: "eod", mount: mountWei },
  // Batch A: delayed (personal use) or end-of-day values, so the badge is `*` as for WEI.
  { codes: ["GLCO", "CO"], title: "Global commodities", supportedAssetClasses: [], freshnessMode: "eod", mount: mountGlco },
  { codes: ["MOST", "MOV"], title: "Market movers", supportedAssetClasses: [], freshnessMode: "eod", mount: mountMost },
  { codes: ["IMAP", "HMAP"], title: "Index heatmap", supportedAssetClasses: [], freshnessMode: "eod", mount: mountHeatmap },
  { codes: ["GRID"], title: "Chart grid", supportedAssetClasses: [], freshnessMode: "eod", mount: mountGrid },
  { codes: ["CRYP"], title: "Crypto monitor", supportedAssetClasses: [], freshnessMode: "live", mount: mountCryp },
  // N stays Planned in the catalog (no ticker-resolved news source); its widget is the same feed filtered by FIGI.
  { codes: ["TOP", "N"], title: "News", supportedAssetClasses: [], freshnessMode: "live", mount: mountNews },
  { codes: ["CENB"], title: "Central banks", supportedAssetClasses: [], freshnessMode: "eod", mount: mountCenb },
  // BAS (A8): B3 investor-type flow is a delayed bulletin; per-broker views are DEMO-only (licensed data).
  { codes: ["BAS"], title: "Broker activity summary", supportedAssetClasses: ["EQ", "ETF", "FUT"], freshnessMode: "eod", mount: mountBas },
];
