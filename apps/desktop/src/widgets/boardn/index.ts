// PersonalBB parity batch N pack: SETOR, MNA, RATG, BANKS, GOVC, CO2 and ATTN, on the generic board panel. Discovered
// by registry/bootstrap.ts through the `widgets/*/index.ts` glob (SPEC-0011 A1). Every value comes from the host's
// `market.board` over `fetch_dataset_arrow` (S4).
import type { WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "../board/board.css";
import { mountBoard } from "../board/panel";
import { ATTN, BANKS, CO2, GOVC, MNA, RATG, SETOR } from "./specs";

// Official files and daily/quarterly sources: `*` freshness.
export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["SETOR"], title: "Sector panel", supportedAssetClasses: ["EQ"], freshnessMode: "eod", mount: mountBoard(SETOR) },
  { codes: ["MNA"], title: "M&A deal scanner", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(MNA) },
  { codes: ["RATG"], title: "Company credit ratings", supportedAssetClasses: ["EQ"], freshnessMode: "eod", mount: mountBoard(RATG) },
  { codes: ["BANKS"], title: "Brazilian banks", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(BANKS) },
  { codes: ["GOVC"], title: "Government contracts", supportedAssetClasses: ["EQ"], freshnessMode: "eod", mount: mountBoard(GOVC) },
  { codes: ["CO2"], title: "Emissions by asset", supportedAssetClasses: ["EQ"], freshnessMode: "eod", mount: mountBoard(CO2) },
  { codes: ["ATTN"], title: "Public attention", supportedAssetClasses: ["EQ"], freshnessMode: "eod", mount: mountBoard(ATTN) },
];
