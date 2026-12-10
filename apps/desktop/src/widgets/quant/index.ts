// Quant I statistics pack (PersonalBB parity batch P). Discovered by registry/bootstrap.ts through the
// `widgets/*/index.ts` glob (SPEC-0011 A1); no shared index is edited. Every panel draws host kernels
// (`sentinel_core::quant`) over stored raw daily bars; the UI does no maths (S4).
import type { WidgetRegistration } from "../../registry/contracts";
import { PRICED } from "../core/index";
import "./quant.css";
import { mountAnom, mountCorm, mountCorr, mountDraw, mountEvts, mountFcst, mountReg, mountSdiag, mountVols } from "./views";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  { codes: ["CORR"], title: "Correlation", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountCorr },
  { codes: ["CORM"], title: "Correlation matrix", supportedAssetClasses: [], freshnessMode: "eod", mount: mountCorm },
  { codes: ["REG"], title: "Regression", supportedAssetClasses: [], freshnessMode: "eod", mount: mountReg },
  { codes: ["SDIAG"], title: "Statistical diagnostics", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountSdiag },
  { codes: ["VOLS"], title: "Volatility state", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountVols },
  { codes: ["DRAW"], title: "Drawdown stress signal", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountDraw },
  { codes: ["ANOM"], title: "Abnormal moves", supportedAssetClasses: [], freshnessMode: "eod", mount: mountAnom },
  { codes: ["EVTS"], title: "Event study", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountEvts },
  { codes: ["FCST"], title: "Forecast", supportedAssetClasses: PRICED, freshnessMode: "eod", mount: mountFcst },
];
