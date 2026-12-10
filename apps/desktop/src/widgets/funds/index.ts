// Funds and FII pack (PersonalBB parity batch L). Discovered by registry/bootstrap.ts through the
// `widgets/*/index.ts` glob (SPEC-0011 A1); no shared index is edited. Every code is one host-served board
// of `market.funds` (FII, FIIS, FIIM, FUND, FUNDS, FFLOW, FSCR, FCOMP, ICOMP, MEMB, CROWD).
import type { WidgetRegistration } from "../../registry/contracts";
import "../charts/charts.css";
import "./funds.css";
import { BOARD_SPECS } from "./data";
import { mountBoard } from "./views";

/** Asset classes of each code, mirroring `command-bar/catalog.ts` (empty = global board). */
const CLASSES: Readonly<Record<string, readonly string[]>> = { FII: ["EQ", "ETF"], FIIM: ["EQ", "ETF"], FUND: ["EQ", "ETF"], FCOMP: ["EQ", "ETF"], ICOMP: ["IDX"], MEMB: ["IDX"], CROWD: ["EQ"] };

export const WIDGET_REGISTRATIONS: readonly WidgetRegistration[] = BOARD_SPECS.map((spec) => ({
  codes: [spec.code],
  title: spec.title,
  supportedAssetClasses: CLASSES[spec.code] ?? [],
  freshnessMode: "eod",
  mount: (container, ctx) => mountBoard(container, ctx, spec),
}));
