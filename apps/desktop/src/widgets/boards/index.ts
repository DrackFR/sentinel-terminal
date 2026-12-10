// PersonalBB parity batch S pack (Brazil rates and credit): SWAP, BOND, TD, DEB, AUCT, CRED, CRPR, TERMP and TRACE,
// on the generic board panel. Discovered by registry/bootstrap.ts through the `widgets/*/index.ts` glob (SPEC-0011
// A1). Every value comes from the host's `market.board` over `fetch_dataset_arrow` (S4).
import type { WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "../board/board.css";
import { mountBoard } from "../board/panel";
import { AUCT, BOND, CRED, CRPR, DEB, SWAP, TD, TERMP, TRACE } from "./specs";

// Daily official files, monthly reports and a calculation: `*` freshness.
export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["SWAP"], title: "Swap rates", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(SWAP) },
  { codes: ["BOND"], title: "Government bond pricer", supportedAssetClasses: ["BND"], freshnessMode: "eod", mount: mountBoard(BOND) },
  { codes: ["TD"], title: "Retail treasuries", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(TD) },
  { codes: ["DEB"], title: "Corporate debentures", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(DEB) },
  { codes: ["AUCT"], title: "Government bond auctions", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(AUCT) },
  { codes: ["CRED"], title: "Credit spreads", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(CRED) },
  { codes: ["CRPR"], title: "Sovereign credit ratings", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(CRPR) },
  { codes: ["TERMP"], title: "Term premium and real rates", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(TERMP) },
  { codes: ["TRACE"], title: "Bond market volumes", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(TRACE) },
];
