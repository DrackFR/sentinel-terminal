// PersonalBB parity batch U pack (macro): CYCL, NOWC, WMA, ECFC, FEDM, FORM, WEIF and BECO, on the generic board
// panel. Discovered by registry/bootstrap.ts through the `widgets/*/index.ts` glob (SPEC-0011 A1). Every value comes
// from the host's `market.board` over `fetch_dataset_arrow` (S4); FORM's formula is evaluated by the host.
import type { WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "../board/board.css";
import { mountBoard } from "../board/panel";
import { BECO, CYCL, ECFC, FEDM, FORM, NOWC, WEIF, WMA } from "./specs";

// Official statistics and delayed (personal-use) quotes: `*` freshness.
export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["BECO"], title: "Economics hub", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(BECO) },
  { codes: ["CYCL"], title: "Global business cycles", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(CYCL) },
  { codes: ["NOWC"], title: "Activity nowcast", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(NOWC) },
  { codes: ["WMA"], title: "Macro contributions", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(WMA) },
  { codes: ["ECFC"], title: "Economic forecasts", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(ECFC) },
  { codes: ["FEDM"], title: "New York Fed markets", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(FEDM) },
  { codes: ["FORM"], title: "Macro formula workbench", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(FORM) },
  { codes: ["WEIF"], title: "World index futures", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(WEIF) },
];
