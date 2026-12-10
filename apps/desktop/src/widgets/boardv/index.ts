// PersonalBB parity batch V pack (maps, trade and pricers): YASQ, CDSW, SWPM, TRAN, GEO and MAP on the generic board
// panel, and the TV panel. Discovered by registry/bootstrap.ts through the `widgets/*/index.ts` glob (SPEC-0011 A1).
// Every value comes from the host's `market.board` over `fetch_dataset_arrow` (S4); the pricers run on the host.
import type { WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "../board/board.css";
import "./boardv.css";
import { mountBoard } from "../board/panel";
import { CDSW, GEO, MAP, SWPM, TRAN, YASQ } from "./specs";
import { mountTv } from "./tv";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["YASQ"], title: "Bond yield and spread", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(YASQ) },
  { codes: ["CDSW"], title: "CDS valuation", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(CDSW) },
  { codes: ["SWPM"], title: "Swap valuation", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(SWPM) },
  { codes: ["TRAN"], title: "Earnings-call filings", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(TRAN) },
  { codes: ["GEO"], title: "Geopolitical news flow", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(GEO) },
  { codes: ["MAP"], title: "Maritime chokepoints", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(MAP) },
  { codes: ["TV"], title: "Live TV", supportedAssetClasses: [], freshnessMode: "eod", mount: mountTv },
];
