// PersonalBB parity batch K pack: COMM, CT, CFVL, FUTOPT, OPTA, VXC, DSET, DEFI, COT and FG, plus OPOS (SPEC-0036). Discovered by
// registry/bootstrap.ts through the `widgets/*/index.ts` glob (SPEC-0011 A1). Every value comes from the host's
// `market.board` over `fetch_dataset_arrow` (S4). B3 options in OMON/OVD/OVME stay in the derivs pack.
import type { WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "./board.css";
import { mountBoard } from "./panel";
import { CFVL, COMM, COT, CT, DEFI, DSET, FG, FUTOPT, OPOS, OPTA, VXC } from "./specs";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  // Delayed month quotes (personal use) and B3 settlements: badge by age.
  { codes: ["COMM"], title: "Commodities", supportedAssetClasses: [], freshnessMode: "live", mount: mountBoard(COMM) },
  { codes: ["CT"], title: "Contract table", supportedAssetClasses: [], freshnessMode: "live", mount: mountBoard(CT) },
  { codes: ["CFVL"], title: "Futures swaps matrix", supportedAssetClasses: [], freshnessMode: "live", mount: mountBoard(CFVL) },
  // End-of-day, weekly or official files: `*`.
  { codes: ["FUTOPT"], title: "Options on B3 futures", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(FUTOPT) },
  { codes: ["OPTA"], title: "Options analysis", supportedAssetClasses: ["EQ", "ETF", "IDX", "OPT"], freshnessMode: "eod", mount: mountBoard(OPTA) },
  // SPEC-0036: positioning (GEX/DEX, flip, walls) from the OPTA chain snapshots.
  { codes: ["OPOS"], title: "Options positioning", supportedAssetClasses: ["EQ", "ETF", "IDX", "CC"], freshnessMode: "eod", mount: mountBoard(OPOS) },
  { codes: ["VXC"], title: "VIX futures curve", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(VXC) },
  { codes: ["DSET"], title: "Dataset library", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(DSET) },
  { codes: ["DEFI"], title: "DeFi monitor", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(DEFI) },
  { codes: ["COT"], title: "Commitments of Traders", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(COT) },
  { codes: ["FG"], title: "Crypto Fear & Greed", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(FG) },
];
