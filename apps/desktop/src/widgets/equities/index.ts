// Equities pack (equities batch C, SPEC-0011 amendment): security-scoped ANR, EE, EEG, ERN, DVD, HDS and SI
// on the panel's linked security, and the global EQS screener. Discovered by registry/bootstrap.ts through
// the `widgets/*/index.ts` glob; no shared index is edited. Data is host-served (`eq.*` datasets) from
// personal-use sources only, so every panel says so plainly when those sources are off.
import type { WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "./equities.css";
import { mountEqs } from "./eqs";
import { mountAnr, mountDvd, mountEe, mountEeg, mountErn, mountHds, mountSi } from "./views";

const EQ: readonly string[] = ["EQ"];
const EQ_ETF: readonly string[] = ["EQ", "ETF"];

// Delayed or end-of-day values: the badge is `*` (reported by the widget), never STALE.
export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["ANR"], title: "Analyst recommendations", supportedAssetClasses: EQ, freshnessMode: "eod", mount: mountAnr },
  { codes: ["EE"], title: "Earnings estimates", supportedAssetClasses: EQ, freshnessMode: "eod", mount: mountEe },
  { codes: ["EEG"], title: "Earnings estimate revisions", supportedAssetClasses: EQ, freshnessMode: "eod", mount: mountEeg },
  { codes: ["ERN"], title: "Earnings", supportedAssetClasses: EQ, freshnessMode: "eod", mount: mountErn },
  { codes: ["DVD", "DIV"], title: "Dividends", supportedAssetClasses: EQ_ETF, freshnessMode: "eod", mount: mountDvd },
  { codes: ["HDS", "OWN"], title: "Holders", supportedAssetClasses: EQ_ETF, freshnessMode: "eod", mount: mountHds },
  { codes: ["SI"], title: "Short interest", supportedAssetClasses: EQ_ETF, freshnessMode: "eod", mount: mountSi },
  { codes: ["EQS"], title: "Equity screener", supportedAssetClasses: [], freshnessMode: "eod", mount: mountEqs },
];
