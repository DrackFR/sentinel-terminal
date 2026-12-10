// News / events / prediction pack (SPEC-0021 Amendment A7, batch G): KALSHI, POLY, IPO, HALT and TREND, plus
// PRED (SPEC-0036: the unified Polymarket + Kalshi board, same panel).
// Discovered by registry/bootstrap.ts through the `widgets/*/index.ts` glob (SPEC-0011 A1). Every value comes
// from the host over `fetch_dataset_arrow` (S4). `N` stays in the monitors pack (shared with TOP).
import type { WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "../derivs/derivs.css";
import "./events.css";
import { mountHalt, mountIpo, mountTrend } from "./lists";
import { mountPrediction } from "./prediction";

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  // Venue public REST polled while the panel asks: live.
  { codes: ["KALSHI"], title: "Kalshi", supportedAssetClasses: [], freshnessMode: "live", mount: mountPrediction("kalshi") },
  { codes: ["POLY"], title: "Polymarket", supportedAssetClasses: [], freshnessMode: "live", mount: mountPrediction("polymarket") },
  { codes: ["PRED"], title: "Prediction markets", supportedAssetClasses: [], freshnessMode: "live", mount: mountPrediction("all") },
  // A calendar and a personal-use list: delayed `*`, never STALE.
  { codes: ["IPO"], title: "IPO calendar", supportedAssetClasses: [], freshnessMode: "eod", mount: mountIpo },
  { codes: ["HALT"], title: "Trading halts", supportedAssetClasses: [], freshnessMode: "live", mount: mountHalt },
  { codes: ["TREND"], title: "Trending tickers", supportedAssetClasses: [], freshnessMode: "eod", mount: mountTrend },
];
