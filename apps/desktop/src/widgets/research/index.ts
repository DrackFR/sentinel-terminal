// PersonalBB parity batch W pack (news signals and AI tools): NSIG, ALRT, AIOD, BRIEF and BI on the generic board
// panel (`market.board` over `fetch_dataset_arrow`), and NASK, RPT, WATCH and IB over the host's `ai.ask` with the
// owner's own LLM key (BYOK; "AI not configured" without one). Discovered by registry/bootstrap.ts through the
// `widgets/*/index.ts` glob. S4: every value and every AI call is the host's.
import type { WidgetMountContext, WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "../board/board.css";
import "./research.css";
import { mountBoard } from "../board/panel";
import { AI_SPECS, mountAiWith, mountIbWith } from "./ai";
import { createResearchApi } from "./api";
import { AIOD, ALRT, BI, BRIEF, NSIG } from "./specs";

const ai = (code: keyof typeof AI_SPECS): WidgetRegistration["mount"] => (container: HTMLElement, ctx: WidgetMountContext) => mountAiWith(container, ctx, createResearchApi(), AI_SPECS[code]);

// News is intraday (badge by age); filings, summaries and AI answers are point-in-time snapshots (`*`).
export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["NSIG"], title: "News signals", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(NSIG) },
  { codes: ["ALRT"], title: "Filing alerts", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(ALRT) },
  { codes: ["AIOD"], title: "Automated summary", supportedAssetClasses: ["EQ"], freshnessMode: "eod", mount: mountBoard(AIOD) },
  { codes: ["BRIEF"], title: "Daily brief", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(BRIEF) },
  { codes: ["BI"], title: "Industry research", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(BI) },
  { codes: ["NASK"], title: "AI copilot", supportedAssetClasses: [], freshnessMode: "eod", mount: ai("NASK") },
  { codes: ["RPT"], title: "Research reports", supportedAssetClasses: ["EQ"], freshnessMode: "eod", mount: ai("RPT") },
  { codes: ["WATCH"], title: "AI watchers", supportedAssetClasses: [], freshnessMode: "eod", mount: ai("WATCH") },
  { codes: ["IB"], title: "Chat rooms", supportedAssetClasses: [], freshnessMode: "eod", mount: (container, ctx) => mountIbWith(container, ctx, createResearchApi()) },
];
