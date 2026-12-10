// QNT panel: rules typed as `kind:p1,p2; …` (sma_cross, ema_cross, price_vs_sma, price_vs_ema, rsi, macd, boll_rev,
// boll_brk, donchian, mom), combined AND / OR, long / short / both. "Back-test" reads `qnt.equity` + `qnt.trades`;
// "Optimise" reads `qnt.opt` over a grid of the first rule's parameters with an in / out-of-sample split.
import type { WidgetMountContext } from "../../registry/contracts";
import { KeyValue, type KeyValueRow } from "../../ui/KeyValue";
import { block } from "../equities/shared";
import { jNum, line, type Json } from "../charts/data";
import { field, mountChartPanel, type Mounted } from "../charts/frame";
import { chartDrawn, lastDate, lastDateMs, note, pctOf, rawNote, seg, shareOf, toolbarOf } from "../charts/views";
import { grid } from "../quantq/views";

type Mode = "BT" | "OPT";
type Logic = "AND" | "OR";
type Side = "LONG" | "SHORT" | "LS";
type Freq = "D" | "W";
type Objective = "sharpe" | "sortino" | "calmar" | "total" | "cagr" | "min_dd";
const YEARS = ["3", "5", "10", "20", "MAX"] as const;
type Years = (typeof YEARS)[number];
const YEARS_LABELS = { "3": "3Y", "5": "5Y", "10": "10Y", "20": "20Y", MAX: "Max" };
const SIDE_LABELS = { LONG: "Long", SHORT: "Short", LS: "Long / short" };
const OBJ_LABELS = { sharpe: "Sharpe", sortino: "Sortino", calmar: "Calmar", total: "Total", cagr: "CAGR", min_dd: "Min DD" };

export const RULE_HELP =
  "Rules: sma_cross:fast,slow · ema_cross:fast,slow · price_vs_sma:n · price_vs_ema:n · rsi:n,low,high · macd:fast,slow,signal · boll_rev:n,k · boll_brk:n,k · donchian:n · mom:n. Separate with ';'.";

const obj = (x: unknown): Json => (typeof x === "object" && x !== null && !Array.isArray(x) ? (x as Json) : {});

export function mountQnt(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  let mode: Mode = "BT";
  let rules = ctx.modifier?.trim() || "sma_cross:50,200";
  let logic: Logic = "AND";
  let side: Side = "LONG";
  let cost = "10";
  let sl = "";
  let tp = "";
  let freq: Freq = "D";
  let years: Years = "10";
  let gridText = "fast=20:100:10,slow=100:250:25";
  let objective: Objective = "sharpe";
  let split = "70";
  return mountChartPanel(container, ctx, {
    className: "qq qq-qnt",
    noun: "Rule back-test",
    needsSecurity: true,
    emptyRest: "Too few stored sessions for the rules' look-back, or no valid grid point.",
    query(figi) {
      const params: Record<string, string> = { rules, logic, side, cost, freq, years };
      if (sl !== "") params["sl"] = sl;
      if (tp !== "") params["tp"] = tp;
      if (mode === "OPT") return [{ dataset: "qnt.opt", key: figi, params: { ...params, grid: gridText, objective, split } }];
      return [
        { dataset: "qnt.equity", key: figi, params },
        { dataset: "qnt.trades", key: figi, params },
      ];
    },
    toolbar(api) {
      const set = <T>(f: (v: T) => void) => (v: T) => (f(v), api.reread());
      const parts = [
        seg<Mode>(["BT", "OPT"], mode, set((x) => (mode = x)), { BT: "Back-test", OPT: "Optimise" }),
        field("Rules", rules, "sma_cross:50,200; rsi:14,30,70", set((v: string) => (rules = v.trim() || "sma_cross:50,200"))),
        seg<Logic>(["AND", "OR"], logic, set((x) => (logic = x))),
        seg<Side>(["LONG", "SHORT", "LS"], side, set((x) => (side = x)), SIDE_LABELS),
        field("Cost bps", cost, "10", set((v: string) => (cost = v.trim() || "0"))),
        field("Stop %", sl, "off", set((v: string) => (sl = v.trim()))),
        field("Target %", tp, "off", set((v: string) => (tp = v.trim()))),
        seg<Freq>(["D", "W"], freq, set((x) => (freq = x)), { D: "Daily", W: "Weekly" }),
        seg<Years>(YEARS, years, set((x) => (years = x)), YEARS_LABELS),
        // Optimiser settings (read only in "Optimise" mode; the grid walks the first rule's parameters).
        field("Grid", gridText, "fast=10:100:10,slow=50:300:25", set((v: string) => (gridText = v.trim()))),
        seg<Objective>(["sharpe", "sortino", "calmar", "total", "cagr", "min_dd"], objective, set((x) => (objective = x)), OBJ_LABELS),
        field("In-sample %", split, "70", set((v: string) => (split = v.trim() || "70"))),
      ];
      return toolbarOf(...parts);
    },
    draw([a, b], el) {
      if (a === undefined) return null;
      const st = a.status;
      if (mode === "OPT") {
        const t = grid(
          [
            ["rule", "Rule", "text"],
            ["is_obj", `IS ${OBJ_LABELS[objective]}`, "num"],
            ["oos_obj", `OOS ${OBJ_LABELS[objective]}`, "num"],
            ["is_sharpe", "IS Sharpe", "num"],
            ["oos_sharpe", "OOS Sharpe", "num"],
            ["total", "Total", "signedPct"],
            ["max_dd", "Max DD", "signedPct"],
            ["trades", "Trades", "int"],
          ],
          a.rows,
        );
        const head = note(`${jNum(st["trials"]) ?? 0} of ${jNum(st["asked"]) ?? 0} grid points · in-sample to ${String(st["split_date"] ?? "—")} · ranked by in-sample ${OBJ_LABELS[objective]}.`);
        el.append(head, block("Trials", t.el), note(caveats(st)), rawNote(st));
        return { teardown: () => t.destroy(), detail: `Optimiser · ${rules}`, knownAtMs: null };
      }
      const s = obj(st["stats"]);
      const row = (label: string, x: unknown): KeyValueRow => {
        const o = obj(x);
        return { key: label, value: `${pctOf(jNum(o["total"]))} · CAGR ${pctOf(jNum(o["cagr"]))} · Sharpe ${jNum(o["sharpe"])?.toFixed(2) ?? "—"} · DD ${pctOf(jNum(o["max_dd"]))}` };
      };
      const stats = KeyValue({
        dense: true,
        groups: [
          {
            rows: [
              row("Strategy", s["strategy"]),
              row("Buy and hold", s["hold"]),
              { key: "Trades / win rate", value: `${jNum(st["trades"]) ?? 0} / ${shareOf(jNum(st["win_rate"]))}` },
              { key: "Profit factor / avg trade", value: `${jNum(st["profit_factor"])?.toFixed(2) ?? "—"} / ${pctOf(jNum(st["avg_trade"]), 2)}` },
              { key: "Exposure / costs", value: `${shareOf(jNum(st["exposure"]))} / ${pctOf(jNum(st["costs"]), 2)}` },
            ],
          },
        ],
      });
      const trades = grid(
        [
          ["side", "Side", "text"],
          ["entry", "Entry", "text"],
          ["entry_px", "In", "num", 2],
          ["exit", "Exit", "text"],
          ["exit_px", "Out", "num", 2],
          ["bars", "Bars", "int"],
          ["ret", "Return", "signedPct"],
          ["reason", "Why", "text"],
        ],
        (b?.rows ?? []).slice(0, 100),
      );
      const series = [
        { spec: { id: "equity", title: "Strategy", token: "accent" as const, width: 2 as const, pane: 0 }, points: line(a.rows, "equity") },
        { spec: { id: "hold", title: "Buy and hold", token: "series-2" as const, pane: 0 }, points: line(a.rows, "hold") },
        { spec: { id: "dd", title: "Drawdown", token: "series-3" as const, pane: 1 }, points: line(a.rows, "drawdown", 100) },
      ];
      const extra = [stats.el, block("Trades (newest first)", trades.el), note(RULE_HELP), note(caveats(st)), rawNote(st)];
      const drawn = chartDrawn(el, series, extra, `${rules} · ${SIDE_LABELS[side]} · to ${lastDate(a.rows)}`, lastDateMs(a.rows));
      return { ...drawn, teardown: () => (drawn.teardown(), stats.destroy(), trades.destroy()) };
    },
  });
}

function caveats(st: Json): string {
  const c = Array.isArray(st["caveats"]) ? (st["caveats"] as unknown[]).map(String) : [];
  return c.join(" ");
}
