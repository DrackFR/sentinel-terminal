// The batch Q factor-file boards (PersonalBB parity): NEFIN (NEFIN-USP daily Brazilian factors) and FAMA (Kenneth R.
// French library). The host computes every value (`market.board`, S4); these specs only name and format what it returns.
import type { BoardSpec, Choice, ColDef } from "../board/panel";

const c = (id: string, header: string, kind: ColDef["kind"] = "num", extra: Partial<ColDef> = {}): ColDef => ({ id, header, kind, ...extra });
const opts = (...xs: (string | [string, string])[]): Choice[] => xs.map((x) => (typeof x === "string" ? { value: x, label: x } : { value: x[0], label: x[1] }));

const STATS: ColDef[] = [
  c("factor", "Factor", "text"),
  c("n", "Periods", "int"),
  c("ann_mean", "Mean ann.", "pct"),
  c("vol", "Vol", "pct"),
  c("sharpe", "Sharpe", "num", { dp: 2 }),
  c("t", "t", "num", { dp: 2 }),
  c("p", "p", "num", { dp: 4 }),
  c("cum", "Cumulative", "pct"),
  c("cagr", "CAGR", "pct"),
  c("max_dd", "Max DD", "pct"),
  c("hit", "Hit", "pct"),
  c("best", "Best", "pct"),
  c("worst", "Worst", "pct"),
];

export const NEFIN: BoardSpec = {
  board: "nefin",
  className: "brd-nefin",
  label: "Brazil academic factors",
  what: "factor statistics",
  provider: "nefin_usp",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "File", options: opts(["*", "NEFIN-USP daily factors"]) },
  params: [
    { name: "window", label: "Window", default: "5Y", options: opts("1Y", "3Y", "5Y", "10Y", ["MAX", "Max"]) },
    { name: "roll", label: "Rolling", default: "252", options: opts(["63", "3 months"], ["126", "6 months"], ["252", "1 year"]) },
    { name: "factor", label: "Rolling factor", default: "MKT", options: opts("MKT", "SMB", "HML", "WML", "IML", "RF") },
  ],
  views: () => [
    { id: "stats", label: "Statistics", table: "stats", columns: STATS },
    { id: "growth", label: "Growth of 1", table: "growth", chart: { y: "mkt", label: "Market excess, growth of 1" } },
    { id: "corr", label: "Correlations", table: "corr" },
    { id: "years", label: "Calendar years", table: "years" },
    { id: "trailing", label: "Trailing", table: "trailing" },
    { id: "rolling", label: "Rolling", table: "rolling", columns: [c("time_ms", "Date", "date"), c("ret", "Return", "pct"), c("vol", "Vol", "pct")], chart: { y: "ret", label: "Rolling compounded return" } },
  ],
  notes: [
    { key: "attribution", label: "Source" },
    { key: "from", label: "From" },
    { key: "to", label: "To" },
    { key: "days", label: "Days" },
    { key: "file_to", label: "File to" },
  ],
  detail: (a) => `NEFIN-USP daily factors (MKT = market excess return; RF = daily risk-free) · ${a.notes["from"] ?? ""} to ${a.notes["to"] ?? ""}`,
};

export const FAMA: BoardSpec = {
  board: "fama",
  className: "brd-fama",
  label: "Fama-French factors",
  what: "factor returns",
  provider: "french_library",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "Library", options: opts(["*", "Kenneth R. French data library"]) },
  params: [
    { name: "region", label: "Region", default: "US", options: opts(["US", "United States"], ["DEV", "Developed"], ["EM", "Emerging"]) },
    { name: "model", label: "Model", default: "5F", options: opts(["3F", "3 factors"], ["5F", "5 factors"], ["MOM", "Momentum"]) },
    { name: "freq", label: "Frequency", default: "D", options: opts(["D", "Daily"], ["M", "Monthly"]) },
  ],
  views: () => [
    { id: "factors", label: "Returns", table: "factors" },
    { id: "growth", label: "Growth of 1", table: "growth", chart: { y: "mkt", label: "Market excess, growth of 1" } },
    { id: "stats", label: "Statistics", table: "stats", columns: STATS },
  ],
  notes: [
    { key: "file", label: "File" },
    { key: "region", label: "Region" },
    { key: "model", label: "Model" },
    { key: "freq", label: "Frequency" },
    { key: "from", label: "From" },
    { key: "to", label: "To" },
  ],
  detail: (a) => `Kenneth R. French data library (returns as decimals; Developed is daily only, Emerging monthly only) · ${a.notes["file"] ?? ""}`,
};
