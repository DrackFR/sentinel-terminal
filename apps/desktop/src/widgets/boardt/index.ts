// PersonalBB parity batch T pack (FX and global flows): USD, LIQ, FLOW, FRD, FXFM, FXFC, BRMFX, SDRV and FEDS on the
// generic board panel. Discovered by registry/bootstrap.ts through the `widgets/*/index.ts` glob (SPEC-0011 A1). Every
// value comes from the host's `market.board` over `fetch_dataset_arrow` (S4). ALLQ's FX contributors (`allqfx`) are
// mounted by the ALLQ widget (widgets/derivs) for a currency pair.
import type { WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "../board/board.css";
import { mountBoard } from "../board/panel";
import { BRMFX, FEDS, FLOW, FRD, FXFC, FXFM, LIQ, SDRV, USD } from "./specs";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["USD"], title: "Dollar monitor", supportedAssetClasses: ["CUR"], freshnessMode: "eod", mount: mountBoard(USD) },
  { codes: ["LIQ"], title: "Global liquidity", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(LIQ) },
  { codes: ["FLOW"], title: "Flows: B3 investors and FX", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(FLOW) },
  { codes: ["FRD"], title: "FX forwards", supportedAssetClasses: ["CUR"], freshnessMode: "eod", mount: mountBoard(FRD) },
  { codes: ["FXFM"], title: "FX probability ranges", supportedAssetClasses: ["CUR"], freshnessMode: "eod", mount: mountBoard(FXFM) },
  { codes: ["FXFC"], title: "FX forecasts", supportedAssetClasses: ["CUR"], freshnessMode: "eod", mount: mountBoard(FXFC) },
  { codes: ["BRMFX"], title: "brapi FX, crypto and macro", supportedAssetClasses: ["CUR", "CC"], freshnessMode: "live", mount: mountBoard(BRMFX) },
  { codes: ["SDRV"], title: "Swap data repository", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(SDRV) },
  { codes: ["FEDS"], title: "Fed sentiment", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(FEDS) },
];
