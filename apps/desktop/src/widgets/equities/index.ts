// Equities pack (equities batches C and H, SPEC-0011 amendments): security-scoped ANR, EE, EEG, ERN, DVD, HDS, SI,
// CF, RA, KPI, STAT, EM and EVT on the panel's linked security, and the global EQS screener and GICS sector
// tree. Discovered by registry/bootstrap.ts through the `widgets/*/index.ts` glob; no shared index is edited.
// `eq.*` datasets are host-served from personal-use sources only, so those panels say so plainly when the
// sources are off; CF/RA/KPI/STAT read the issuer's stored filings and the listing's stored daily bars.
import type { WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "./equities.css";
import { mountEqs } from "./eqs";
import { mountCf, mountKpi, mountRa, mountStat } from "./stored";
import { mountAnr, mountDvd, mountEe, mountEeg, mountErn, mountHds, mountSi } from "./views";
import { mountEm, mountEvt, mountGics } from "./views-h";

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
  // Batch H. CF/RA/KPI/STAT read stored filings and daily bars; EM/EVT/GICS are host-served.
  { codes: ["CF"], title: "Company filings", supportedAssetClasses: EQ, freshnessMode: "eod", mount: mountCf },
  { codes: ["RA"], title: "Research analytics", supportedAssetClasses: EQ, freshnessMode: "eod", mount: mountRa },
  { codes: ["KPI"], title: "Company KPIs", supportedAssetClasses: EQ, freshnessMode: "eod", mount: mountKpi },
  { codes: ["STAT"], title: "Statistics", supportedAssetClasses: ["EQ", "ETF", "IDX"], freshnessMode: "eod", mount: mountStat },
  { codes: ["EM"], title: "Earnings model", supportedAssetClasses: EQ, freshnessMode: "eod", mount: mountEm },
  { codes: ["EVT"], title: "Corporate events", supportedAssetClasses: EQ, freshnessMode: "eod", mount: mountEvt },
  { codes: ["GICS"], title: "Sector classification", supportedAssetClasses: [], freshnessMode: "eod", mount: mountGics },
];
