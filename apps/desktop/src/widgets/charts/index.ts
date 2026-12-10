// Charts and market breadth pack (PersonalBB parity batch J). Discovered by registry/bootstrap.ts through the
// `widgets/*/index.ts` glob (SPEC-0011 A1); no shared index is edited. SEAS, HRH, GV, GG, GR, HMS and GN
// draw host kernels over the listing's stored raw daily bars; CIX builds a custom basket index; BRDTH, GMM
// and HOME are host-served market boards.
import type { WidgetRegistration } from "../../registry/contracts";
import { PRICED } from "../core/index";
import "./charts.css";
import { mountBrdth, mountGmm, mountHome } from "./markets";
import { mountCix, mountGg, mountGn, mountGr, mountGv, mountHms, mountHrh, mountSeas } from "./views";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["SEAS"], title: "Seasonality", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountSeas },
  { codes: ["HRH"], title: "Return histogram", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountHrh },
  { codes: ["GV"], title: "Volatility chart", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountGv },
  { codes: ["GG"], title: "Composite chart", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountGg },
  { codes: ["GR"], title: "Ratio chart", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountGr },
  { codes: ["HMS"], title: "Multi-security chart", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountHms },
  { codes: ["GN"], title: "News chart", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountGn },
  { codes: ["CIX"], title: "Custom index", supportedAssetClasses: [], freshnessMode: "eod", mount: mountCix },
  { codes: ["BRDTH"], title: "Market breadth", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBrdth },
  { codes: ["GMM"], title: "Global macro movers", supportedAssetClasses: [], freshnessMode: "eod", mount: mountGmm },
  { codes: ["HOME"], title: "Market home", supportedAssetClasses: [], freshnessMode: "eod", mount: mountHome },
];
