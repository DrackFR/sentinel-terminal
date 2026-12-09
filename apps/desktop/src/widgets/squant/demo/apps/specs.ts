// DotWidgetSpecs of the seven built-in sample apps (SPEC-0016 §4.13) and the `VOLARB` fixture user
// app. These are the JSON the M2 `studio.app.describe` op returns; the demo client serves them as-is.
import type { DotWidgetSpec, OutputSpec, ParamKind, ParamSpec } from "../../apps/contracts";

const num = (min: number, max: number, step: number): ParamKind => ({ Number: { min, max, step } });
const int = (min: number, max: number): ParamKind => ({ Integer: { min, max } });
const choice = (...choices: string[]): ParamKind => ({ Enum: { choices } });
const text = (max_len: number): ParamKind => ({ Text: { max_len } });

function p(id: string, label: string, kind: ParamKind, dflt: unknown, extra: { group?: string; required?: boolean } = {}): ParamSpec {
  return { id, label, kind, default_json: dflt === undefined || dflt === null ? null : JSON.stringify(dflt), required: extra.required ?? false, group: extra.group ?? null };
}

function o(id: string, kind: OutputSpec["kind"], title: string, extra: { tab?: string; select?: string } = {}): OutputSpec {
  return { id, kind, title, tab: extra.tab ?? null, select_param: extra.select ?? null };
}

const DATA = p("data", "Data", choice("auto", "real"), "auto");

export const FSCORE_SPEC: DotWidgetSpec = {
  name: "FSCORE",
  title: "Factor Scoring Dashboard",
  run_label: "Refresh",
  refresh: "Manual",
  params: [
    p("universe", "Universe", "Universe", 'members("IDX:DEMO50")', { required: true }),
    p("as_of", "As of", "AsOf", "2026-12-07T21:00:00Z", { required: true }),
    p("w_value", "Value weight", num(0, 1, 0.05), 0.3, { group: "Factor settings" }),
    p("w_quality", "Quality weight", num(0, 1, 0.05), 0.25, { group: "Factor settings" }),
    p("w_momentum", "Momentum weight", num(0, 1, 0.05), 0.25, { group: "Factor settings" }),
    p("w_growth", "Growth weight", num(0, 1, 0.05), 0.2, { group: "Factor settings" }),
    p("momentum_window", "Momentum window", choice("3M", "6M", "12M"), "6M", { group: "Factor settings" }),
    p("sector_neutral", "Sector neutral", "Bool", true, { group: "Factor settings" }),
    p("winsorize", "Winsorize", "Bool", true, { group: "Factor settings" }),
    p("security", "Security", "Figi", null),
    DATA,
  ],
  outputs: [
    o("final", "Table", "Final score", { tab: "Final score", select: "security" }),
    o("quant", "Table", "Quantitative score", { tab: "Quantitative score", select: "security" }),
    o("kpi", "Kpi", "Score summary", { tab: "Security detail" }),
    o("evolution", "Table", "Evolution of scores", { tab: "Security detail" }),
    o("peers", "Table", "Peer comparison", { tab: "Security detail" }),
    o("radar", "Radar", "Security vs peer median", { tab: "Security detail" }),
    o("dist", "Bar", "Score distribution", { tab: "Security detail" }),
  ],
};

export const OSCBT_SPEC: DotWidgetSpec = {
  name: "OSCBT",
  title: "Oscillator Backtest",
  run_label: "GO",
  refresh: "Manual",
  params: [
    p("benchmark", "Benchmark", "Figi", "FIGI:DMG00DIDX500", { required: true }),
    p("target", "Security / index", "Universe", 'members("IDX:DEMO50")', { required: true }),
    p("start", "Start", "Date", "2021-12-07", { required: true }),
    p("end", "End", "Date", "2026-12-07", { required: true }),
    p("periodicity", "Periodicity", choice("daily", "weekly"), "weekly"),
    p("period", "%R period", int(5, 60), 14, { group: "Rule" }),
    p("entry_level", "Entry level", num(-100, 0, 1), -80, { group: "Rule" }),
    p("exit_level", "Exit level", num(-100, 0, 1), -20, { group: "Rule" }),
    p("trailing_stop_pct", "Trailing stop %", num(0, 30, 0.5), 10, { group: "Rule" }),
    p("security_detail", "Detail security", "Figi", null),
    DATA,
  ],
  outputs: [
    o("kde", "Line", "Equity return distribution"),
    o("sector_vs_bench", "Bar", "Return by sector vs benchmark"),
    o("stock_metrics", "Table", "Stock metrics", { tab: "Stock analysis", select: "security_detail" }),
    o("equity_curve", "TimeSeries", "Equity curve vs benchmark", { tab: "Stock analysis" }),
    o("sector_metrics", "Table", "Sector metrics", { tab: "Sector analysis" }),
  ],
};

export const BONDRV_SPEC: DotWidgetSpec = {
  name: "BONDRV",
  title: "Bond Relative Value",
  run_label: "Run",
  refresh: "Manual",
  params: [
    p("bonds", "Bonds", "Universe", 'saved("demo-bonds")', { required: true }),
    p("metric", "Metric", choice("Z-spread", "G-spread", "OAS", "I-spread"), "Z-spread"),
    p("lookback_days", "Lookback (days)", int(20, 750), 90),
    p("pair", "Pair", text(64), null),
    DATA,
  ],
  outputs: [
    o("zmatrix", "Table", "Z-score of spread differential", { select: "pair" }),
    o("pair_spread", "TimeSeries", "Pair spreads"),
    o("pair_z", "TimeSeries", "Rolling z-score of the differential"),
  ],
};

export const EQRV_SPEC: DotWidgetSpec = {
  name: "EQRV",
  title: "Equity Relative Value",
  run_label: "Run",
  refresh: "Manual",
  params: [
    p("index", "Index", "Universe", 'members("IDX:DEMO50")', { required: true }),
    p("metric", "Metric", choice("P/E", "P/B", "EV/EBITDA"), "P/E"),
    p("history_years", "History (years)", int(1, 10), 5),
    p("security", "Security", "Figi", null),
    DATA,
  ],
  outputs: [o("members", "Table", "Index members", { select: "security" }), o("history", "TimeSeries", "Metric history")],
};

export const ECODASH_SPEC: DotWidgetSpec = {
  name: "ECODASH",
  title: "Economics Dashboard",
  run_label: "Run",
  refresh: "Manual",
  params: [
    p("indicator", "Indicator", choice("GDP growth", "CPI inflation", "Policy rate", "Unemployment"), "CPI inflation"),
    p("as_of", "As of", "AsOf", "2026-12-07T21:00:00Z", { required: true }),
    p("country", "Country", text(3), "BRA"),
    DATA,
  ],
  outputs: [o("map", "Choropleth", "Latest value", { select: "country" }), o("series", "TimeSeries", "Country history"), o("table", "Table", "Latest releases")],
};

export const TECHA_SPEC: DotWidgetSpec = {
  name: "TECHA",
  title: "Technical Analysis",
  run_label: "Run",
  refresh: "Manual",
  params: [
    p("security", "Security", "Figi", "FIGI:DMG00TECH011", { required: true }),
    p("start", "Start", "Date", "2023-12-07"),
    p("end", "End", "Date", "2026-12-07"),
    p("sma_fast", "Fast SMA", int(0, 400), 20, { group: "Indicators" }),
    p("sma_slow", "Slow SMA", int(0, 400), 50, { group: "Indicators" }),
    p("bollinger", "Bollinger bands", "Bool", true, { group: "Indicators" }),
    p("rsi_period", "RSI period", int(2, 50), 14, { group: "Indicators" }),
    p("macd", "MACD", "Bool", true, { group: "Indicators" }),
    DATA,
  ],
  outputs: [o("chart", "TimeSeries", "Price and indicators"), o("signals", "Table", "Signals")],
};

export const EARNMON_SPEC: DotWidgetSpec = {
  name: "EARNMON",
  title: "Earnings Season Factor Monitor",
  run_label: "Run",
  refresh: "Manual",
  params: [
    p("universe", "Universe", "Universe", 'members("IDX:DEMO50")', { required: true }),
    p("season", "Season", choice("2026Q3", "2026Q2", "2026Q1"), "2026Q3"),
    p("as_of", "As of", "AsOf", "2026-12-07T21:00:00Z", { required: true }),
    p("security", "Security", "Figi", null),
    DATA,
  ],
  outputs: [
    o("bubble", "Scatter", "Surprise vs reaction", { select: "security" }),
    o("reporters", "Table", "Reporters", { select: "security" }),
    o("by_sector", "Bar", "Median reaction by sector"),
  ],
};

/** Fixture user app (origin "local") used by the dot-app host tests and the `WIDGETS` gallery. */
export const VOLARB_SPEC: DotWidgetSpec = {
  name: "VOLARB",
  title: "Volatility arbitrage monitor",
  run_label: null,
  refresh: "Manual",
  params: [p("figi", "Security", "Figi", "FIGI:DMG00DEMO111", { required: true }), p("window", "Window", int(5, 120), 20), p("as_of", "As of", "AsOf", "now")],
  outputs: [o("summary", "Kpi", "Summary"), o("vols", "Table", "Realized vs implied"), o("history", "TimeSeries", "Spread history"), o("note", "Text", "Notes")],
};

/** Built-in sample codes in §4.12/§4.13 order (also the `app_index` for seeds). */
export const SAMPLE_SPECS: readonly DotWidgetSpec[] = [FSCORE_SPEC, OSCBT_SPEC, BONDRV_SPEC, EQRV_SPEC, ECODASH_SPEC, TECHA_SPEC, EARNMON_SPEC];
