// Derivatives / FX pack (SPEC-0021 Amendment A5, batch E). Discovered by registry/bootstrap.ts through the
// `widgets/*/index.ts` glob (SPEC-0011 A1). Every value comes from the host over `fetch_dataset_arrow` (S4);
// OVME's Black-Scholes-Merton maths is local and pure.
import type { WidgetMountContext, WidgetRegistration } from "../../registry/contracts";
import "../monitors/monitors.css";
import "../board/board.css";
import "./derivs.css";
import { mountBoard } from "../board/panel";
import { ALLQFX, fxPairOf } from "../boardt/specs";
import { mountAllq } from "./allq";
import { mountFx } from "./fx";
import { mountOmon } from "./omon";
import { mountOvd } from "./ovd";
import { mountOvme } from "./ovme";
import { mountDom, mountHype, mountTas } from "./perp";

const mountAllqFx = mountBoard(ALLQFX);

/** ALLQ: a currency pair (`EURUSD`, `USDBRL=X`) opens its FX contributors (batch T), anything else the venue quotes. */
export function mountAllqAny(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  return fxPairOf(ctx.symbolDisplay) !== null ? mountAllqFx(container, ctx) : mountAllq(container, ctx);
}

const OPT_LIKE = ["OPT", "EQ", "ETF", "IDX", "FUT"];
const PRICED = ["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "CC", "PERP", "OPT"];
const CRYPTO = ["PERP", "CC"];

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = [
  // Options are Yahoo personal-use (delayed) values: `*`, never STALE.
  { codes: ["OMON", "VOMON"], title: "Option monitor", supportedAssetClasses: OPT_LIKE, freshnessMode: "eod", mount: mountOmon },
  { codes: ["OVD"], title: "Option volatility overview", supportedAssetClasses: OPT_LIKE, freshnessMode: "eod", mount: mountOvd },
  { codes: ["OVME"], title: "Option valuation", supportedAssetClasses: OPT_LIKE, freshnessMode: "eod", mount: mountOvme },
  { codes: ["FX", "FXIP", "FXG"], title: "Foreign exchange", supportedAssetClasses: ["CUR"], freshnessMode: "eod", mount: mountFx },
  // Hyperliquid public REST, polled by the host every few seconds: live.
  { codes: ["HYPE", "PERP"], title: "Perpetuals", supportedAssetClasses: CRYPTO, freshnessMode: "live", mount: mountHype },
  { codes: ["DOM"], title: "Depth of market", supportedAssetClasses: PRICED, freshnessMode: "live", mount: mountDom },
  { codes: ["TAS"], title: "Time and sales", supportedAssetClasses: PRICED, freshnessMode: "live", mount: mountTas },
  { codes: ["ALLQ"], title: "All quotes", supportedAssetClasses: PRICED, freshnessMode: "live", mount: mountAllqAny },
];
