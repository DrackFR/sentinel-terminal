// Quant II pack (PersonalBB parity batch Q). Discovered by registry/bootstrap.ts through the `widgets/*/index.ts` glob
// (SPEC-0011 A1); no shared index is edited. Chart panels draw host kernels (`sentinel_core::quant`) over stored raw
// daily bars; NEFIN and FAMA are generic board panels over the host's `market.board`. The UI does no maths (S4).
import type { WidgetRegistration } from "../../registry/contracts";
import { PRICED } from "../core/index";
import "../monitors/monitors.css";
import "../board/board.css";
import "./quantq.css";
import { mountBoard } from "../board/panel";
import { FAMA, NEFIN } from "./specs";
import { mountBench, mountFctr, mountHypo, mountObt, mountPair, mountRegm, mountRmap, mountRrg, mountTscr } from "./views";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["BENCH"], title: "Factor bench", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBench },
  { codes: ["NEFIN"], title: "Brazil academic factors", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(NEFIN) },
  { codes: ["FAMA"], title: "Fama-French factors", supportedAssetClasses: [], freshnessMode: "eod", mount: mountBoard(FAMA) },
  { codes: ["FCTR"], title: "Brazil factors", supportedAssetClasses: [], freshnessMode: "eod", mount: mountFctr },
  { codes: ["TSCR"], title: "Technical screen", supportedAssetClasses: [], freshnessMode: "eod", mount: mountTscr },
  { codes: ["RRG"], title: "Relative rotation graph", supportedAssetClasses: [], freshnessMode: "eod", mount: mountRrg },
  { codes: ["RMAP"], title: "Multi-asset regime map", supportedAssetClasses: [], freshnessMode: "eod", mount: mountRmap },
  { codes: ["REGM"], title: "Market regimes", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountRegm },
  { codes: ["PAIR"], title: "Pairs and cointegration", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountPair },
  { codes: ["HYPO"], title: "Hypothesis tester", supportedAssetClasses: [], freshnessMode: "eod", mount: mountHypo },
  { codes: ["OBT"], title: "Option strategy back-test", supportedAssetClasses: ["EQ", "ETF"], freshnessMode: "eod", mount: mountObt },
];
