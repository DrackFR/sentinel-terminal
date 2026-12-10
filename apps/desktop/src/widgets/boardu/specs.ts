// The batch U boards (PersonalBB parity, macro): CYCL, NOWC, WMA, ECFC, FEDM, FORM, WEIF and the BECO hub. The host
// fetches and computes every value (`market.board`, S4), FORM's formula included; these specs only name and format
// what it returns.
import type { BoardSpec, Choice, ColDef } from "../board/panel";

const c = (id: string, header: string, kind: ColDef["kind"] = "num", extra: Partial<ColDef> = {}): ColDef => ({ id, header, kind, ...extra });
const opts = (...xs: (string | [string, string])[]): Choice[] => xs.map((x) => (typeof x === "string" ? { value: x, label: x } : { value: x[0], label: x[1] }));

// ------------------------------------------------------------------------------------------------- CYCL

const CYCL_COUNTRIES = opts(
  ["BRA", "Brazil"],
  ["BRA-IBC", "Brazil (IBC-Br)"],
  ["USA", "United States"],
  ["CHN", "China"],
  ["DEU", "Germany"],
  ["JPN", "Japan"],
  ["GBR", "United Kingdom"],
  ["FRA", "France"],
  ["ITA", "Italy"],
  ["ESP", "Spain"],
  ["CAN", "Canada"],
  ["AUS", "Australia"],
  ["KOR", "South Korea"],
  ["IND", "India"],
  ["MEX", "Mexico"],
  ["IDN", "Indonesia"],
  ["TUR", "Turkey"],
  ["ZAF", "South Africa"],
  ["G7", "G7"],
);

export const CYCL: BoardSpec = {
  board: "cycl",
  className: "brd-cycl",
  label: "Global business cycles",
  what: "cycle phases",
  provider: "fred_alfred",
  live: false,
  everyMs: 21_600_000,
  key: { default: "BRA", label: "Country", options: CYCL_COUNTRIES },
  params: [
    { name: "trail", label: "Trail", default: "12", options: opts(["6", "6 months"], ["12", "12 months"], ["24", "24 months"], ["36", "36 months"]) },
    { name: "group", label: "Group", default: "ALL", options: opts(["ALL", "All"], ["DM", "Developed"], ["EM", "Emerging"]) },
  ],
  views: () => [
    {
      id: "countries",
      label: "Countries",
      table: "countries",
      columns: [
        c("code", "Code", "text"),
        c("name", "Country", "text", { width: "minmax(120px, 1.6fr)" }),
        c("group", "Group", "text"),
        c("phase", "Phase", "text"),
        c("months", "Months", "int"),
        c("prev_phase", "Previous", "text"),
        c("since", "Since", "text"),
        c("x", "Level − trend", "signed", { dp: 2, tone: true }),
        c("y", "6m momentum", "signed", { dp: 2, tone: true }),
        c("level", "Level", "num", { dp: 2 }),
        c("measure", "Measure", "text"),
        c("date", "Last", "text"),
      ],
    },
    {
      id: "trail",
      label: "Trail",
      table: "trail",
      columns: [c("date", "Month", "text"), c("phase", "Phase", "text"), c("x", "Level − trend", "signed", { dp: 2, tone: true }), c("y", "6m momentum", "signed", { dp: 2, tone: true }), c("level", "Level", "num", { dp: 2 })],
      chart: { y: "x", label: "Position vs trend" },
    },
  ],
  notes: [
    { key: "selected", label: "Country" },
    { key: "countries", label: "Countries" },
    { key: "trail", label: "Trail (months)" },
    { key: "method", label: "Method" },
  ],
  detail: (_a, rows) =>
    `${rows.length} rows · OECD composite leading indicators (FRED/ALFRED, values as first known; FRED key in KEYS) and the IBC-Br gap to a one-sided HP trend (BCB) · recovery, expansion, slowdown, recession by the signs of level and momentum`,
  drill: (row) => (typeof row["code"] === "string" ? row["code"] : null),
};

// ------------------------------------------------------------------------------------------------- NOWC

export const NOWC: BoardSpec = {
  board: "nowc",
  className: "brd-nowc",
  label: "Activity nowcast",
  what: "IBC-Br nowcast",
  provider: "bcb",
  live: false,
  everyMs: 21_600_000,
  key: { default: "*", label: "Target", options: opts(["*", "IBC-Br (SA)"]) },
  params: [{ name: "history", label: "History", default: "24", options: opts(["12", "12 months"], ["24", "24 months"], ["36", "36 months"], ["60", "60 months"]) }],
  views: () => [
    {
      id: "months",
      label: "Months",
      table: "months",
      columns: [
        c("date", "Month", "text"),
        c("kind", "Kind", "text"),
        c("actual", "Actual m/m %", "signed", { dp: 2, tone: true }),
        c("model", "Model m/m %", "signed", { dp: 2, tone: true }),
        c("lo", "Low", "signed", { dp: 2 }),
        c("hi", "High", "signed", { dp: 2 }),
        c("available", "Indicators", "int"),
      ],
      chart: { y: "model", label: "Model m/m %" },
    },
    {
      id: "contributions",
      label: "Contributions",
      table: "contributions",
      columns: [c("date", "Month", "text"), c("id", "ID", "text"), c("label", "Indicator", "text", { width: "minmax(160px, 2fr)" }), c("growth", "Growth %", "signed", { dp: 2, tone: true }), c("contribution", "Contribution", "signed", { dp: 3, tone: true })],
    },
    { id: "loadings", label: "Loadings", table: "loadings", columns: [c("id", "ID", "text"), c("label", "Indicator", "text", { width: "minmax(160px, 2fr)" }), c("loading", "Loading", "signed", { dp: 3 })] },
    {
      id: "oos",
      label: "Backtest",
      table: "oos",
      columns: [c("date", "Month", "text"), c("actual", "Actual", "signed", { dp: 2 }), c("model", "Model", "signed", { dp: 2 }), c("ar1", "AR(1)", "signed", { dp: 2 }), c("mean", "Mean", "signed", { dp: 2 })],
    },
  ],
  notes: [
    { key: "last_print", label: "Last IBC-Br" },
    { key: "nowcast_month", label: "Nowcast month" },
    { key: "nowcast", label: "Nowcast m/m %" },
    { key: "quarter", label: "Quarter" },
    { key: "quarter_qoq", label: "Quarter q/q %" },
    { key: "explained", label: "Factor R² %" },
    { key: "sigma", label: "σ" },
    { key: "n_obs", label: "Months fitted" },
    { key: "bridge", label: "Bridge" },
    { key: "rmse_model", label: "RMSE model" },
    { key: "rmse_ar1", label: "RMSE AR(1)" },
    { key: "rmse_mean", label: "RMSE mean" },
    { key: "indicators", label: "Indicators" },
    { key: "why", label: "Note" },
  ],
  detail: () =>
    "One-factor nowcast of the IBC-Br from industrial production, retail sales, heavy-vehicle toll traffic and CAGED jobs (BCB SGS) · 80 % interval · backtest on the last 36 months",
};

// -------------------------------------------------------------------------------------------------- WMA

export const WMA: BoardSpec = {
  board: "wma",
  className: "brd-wma",
  label: "Macro contributions",
  what: "group contributions",
  provider: "ibge",
  live: false,
  everyMs: 21_600_000,
  key: { default: "IPCA", label: "Index", options: opts(["IPCA", "IPCA"], ["IPCA15", "IPCA-15"], ["INPC", "INPC"]) },
  params: [
    { name: "horizon", label: "Horizon", default: "M", options: opts(["M", "Month"], ["12M", "12 months"]) },
    { name: "periods", label: "History", default: "24", options: opts(["12", "12 months"], ["24", "24 months"], ["36", "36 months"], ["60", "60 months"]) },
  ],
  views: () => [
    {
      id: "latest",
      label: "Latest",
      table: "latest",
      columns: [
        c("id", "ID", "text"),
        c("label", "Group", "text", { width: "minmax(180px, 2fr)" }),
        c("weight", "Weight %", "num", { dp: 2 }),
        c("change", "Change %", "signed", { dp: 2, tone: true }),
        c("contribution", "Contribution (pp)", "signed", { dp: 3, tone: true }),
      ],
    },
    {
      id: "history",
      label: "History",
      table: "history",
      columns: [c("date", "Month", "text"), c("id", "ID", "text"), c("label", "Group", "text", { width: "minmax(180px, 2fr)" }), c("change", "Change %", "signed", { dp: 2, tone: true }), c("contribution", "Contribution (pp)", "signed", { dp: 3, tone: true })],
    },
  ],
  notes: [
    { key: "title", label: "Index" },
    { key: "month", label: "Month" },
    { key: "horizon", label: "Horizon" },
    { key: "headline", label: "Headline %" },
    { key: "formula", label: "Formula" },
  ],
  detail: () => "IBGE SIDRA groups (classification 315) · contribution = weight × change / 100 · the residual closes the gap to the headline",
};

// ------------------------------------------------------------------------------------------------- ECFC

const ECFC_COUNTRIES = opts(
  ["BR", "Brazil"],
  ["US", "United States"],
  ["CN", "China"],
  ["DE", "Germany"],
  ["JP", "Japan"],
  ["GB", "United Kingdom"],
  ["FR", "France"],
  ["IT", "Italy"],
  ["ES", "Spain"],
  ["CA", "Canada"],
  ["MX", "Mexico"],
  ["IN", "India"],
  ["AR", "Argentina"],
  ["CL", "Chile"],
  ["CO", "Colombia"],
  ["ZA", "South Africa"],
  ["KR", "Korea"],
  ["AU", "Australia"],
);

export const ECFC: BoardSpec = {
  board: "ecfc",
  className: "brd-ecfc",
  label: "Economic forecasts",
  what: "forecasts",
  provider: "imf_weo",
  live: false,
  everyMs: 21_600_000,
  key: { default: "BR", label: "Country", options: ECFC_COUNTRIES },
  params: [],
  views: (key) => [
    {
      id: "composite",
      label: "Composite",
      table: "composite",
      columns: [
        c("label", "Indicator", "text", { width: "minmax(160px, 2fr)" }),
        c("period", "Year", "text"),
        c("median", "Composite", "num", { dp: 2 }),
        c("low", "Low", "num", { dp: 2 }),
        c("high", "High", "num", { dp: 2 }),
        c("count", "N", "int"),
        c("contributors", "Contributors", "text", { width: "minmax(140px, 2fr)" }),
        c("excluded", "Excluded (other basis)", "text", { width: "minmax(140px, 2fr)" }),
      ],
    },
    {
      id: "grid",
      label: "Contributors",
      table: "grid",
      columns: [
        c("label", "Indicator", "text", { width: "minmax(160px, 2fr)" }),
        c("period", "Year", "text"),
        c("contributor", "Contributor", "text", { width: "minmax(120px, 1.6fr)" }),
        c("class", "Class", "text"),
        c("value", "Value", "num", { dp: 2 }),
        c("basis", "Basis", "text"),
        c("edition", "Edition", "text"),
      ],
    },
    ...(key === "US"
      ? [
          {
            id: "recession",
            label: "Recession",
            table: "recession",
            columns: [c("date", "Month", "text"), c("probit", "Yield-curve probit %", "num", { dp: 1 }), c("smoothed", "Smoothed (Chauvet–Piger) %", "num", { dp: 1 })],
            chart: { y: "probit", label: "12-month recession probability %" },
          },
        ]
      : []),
  ],
  notes: [
    { key: "name", label: "Country" },
    { key: "contributors", label: "Contributors" },
    { key: "recession_month", label: "Recession month" },
    { key: "recession_probit", label: "Probit %" },
    { key: "recession_smoothed", label: "Smoothed %" },
  ],
  detail: () =>
    "IMF WEO (DBnomics), BCB Focus medians (Brazil), Fed SEP medians (US, FRED key) · composite = median of the values on the row's basis · probit: Estrella–Mishkin on the 10y − 3m spread",
};

// ------------------------------------------------------------------------------------------------- FEDM

export const FEDM: BoardSpec = {
  board: "fedm",
  className: "brd-fedm",
  label: "New York Fed markets",
  what: "NY Fed data",
  provider: "nyfed",
  live: false,
  everyMs: 3_600_000,
  key: { default: "RATES", label: "Group", options: opts(["RATES", "Reference rates"], ["RRP", "Reverse repo"], ["SOMA", "SOMA holdings"]) },
  params: [],
  views: (key) =>
    key === "RRP"
      ? [
          {
            id: "rrp",
            label: "Reverse repo",
            table: "rrp",
            columns: [
              c("date", "Date", "text"),
              c("id", "Operation", "text"),
              c("term", "Term", "text"),
              c("maturity", "Maturity", "text"),
              c("award_rate", "Award %", "num", { dp: 2 }),
              c("submitted_bn", "Submitted (bn)", "num", { dp: 1 }),
              c("accepted_bn", "Accepted (bn)", "num", { dp: 1 }),
              c("counterparties", "Cpty", "int"),
            ],
            chart: { y: "accepted_bn", label: "Accepted (USD bn)" },
          },
        ]
      : key === "SOMA"
        ? [
            {
              id: "soma",
              label: "SOMA",
              table: "soma",
              columns: [
                c("date", "As of", "text"),
                c("total", "Total (bn)", "num", { dp: 0 }),
                c("bills", "Bills", "num", { dp: 0 }),
                c("notesbonds", "Notes & bonds", "num", { dp: 0 }),
                c("tips", "TIPS", "num", { dp: 0 }),
                c("frn", "FRN", "num", { dp: 0 }),
                c("agencies", "Agencies", "num", { dp: 0 }),
                c("mbs", "MBS", "num", { dp: 0 }),
                c("cmbs", "CMBS", "num", { dp: 0 }),
              ],
            },
          ]
        : [
            {
              id: "rates",
              label: "Rates",
              table: "rates",
              columns: [
                c("name", "Rate", "text"),
                c("date", "Date", "text"),
                c("rate", "Rate %", "num", { dp: 2 }),
                c("p1", "1st pct", "num", { dp: 2 }),
                c("p25", "25th", "num", { dp: 2 }),
                c("p75", "75th", "num", { dp: 2 }),
                c("p99", "99th", "num", { dp: 2 }),
                c("volume_bn", "Volume (bn)", "num", { dp: 0 }),
              ],
            },
            { id: "history", label: "SOFR history", table: "history", columns: [c("date", "Date", "text"), c("rate", "SOFR %", "num", { dp: 2 }), c("volume_bn", "Volume (bn)", "num", { dp: 0 })], chart: { y: "rate", label: "SOFR %" } },
          ],
  notes: [
    { key: "sofr", label: "SOFR %" },
    { key: "date", label: "Date" },
  ],
  detail: () => "New York Fed Markets API (official, keyless) · USD bn · primary dealer statistics are not read",
};

// ------------------------------------------------------------------------------------------------- FORM

export const FORM_EXAMPLE = "YOY(SGS:24364)";

export const FORM: BoardSpec = {
  board: "form",
  className: "brd-form",
  label: "Macro formula workbench",
  what: "formula",
  provider: "fred_alfred+bcb",
  live: false,
  everyMs: 21_600_000,
  key: { default: FORM_EXAMPLE, label: "Formula", placeholder: "YOY(FRED:CPIAUCSL) - SGS:13522" },
  params: [{ name: "years", label: "History", default: "10", options: opts(["3", "3 years"], ["5", "5 years"], ["10", "10 years"], ["20", "20 years"], ["30", "30 years"]) }],
  views: () => [
    { id: "series", label: "Result", table: "series", columns: [c("date", "Date", "text"), c("value", "Value", "num", { dp: 4 })], chart: { y: "value", label: "Result" } },
    {
      id: "inputs",
      label: "Inputs",
      table: "inputs",
      columns: [c("series", "Series", "text"), c("freq", "Freq", "text"), c("points", "Points", "int"), c("first", "First", "text"), c("last", "Last", "text"), c("last_value", "Last value", "num", { dp: 4 }), c("error", "Error", "text")],
    },
  ],
  notes: [
    { key: "freq", label: "Frequency" },
    { key: "points", label: "Points" },
    { key: "last_date", label: "Last" },
    { key: "last", label: "Value" },
    { key: "error", label: "Error" },
  ],
  detail: () =>
    "Series: FRED:<id> (values as first known, FRED key in KEYS) or SGS:<code> (BCB catalog) · + − × / ^ and YOY MOM DIFF LAG MA ACC ANN LOG REBASE · evaluated by the host; mixed frequencies align on the lower one",
};

// ------------------------------------------------------------------------------------------------- WEIF

export const WEIF: BoardSpec = {
  board: "weif",
  className: "brd-weif",
  label: "World index futures",
  what: "index futures",
  provider: "yahoo",
  live: false,
  everyMs: 300_000,
  key: { default: "*", label: "Contracts", options: opts(["*", "CME equity index futures"]) },
  params: [],
  views: () => [
    {
      id: "futures",
      label: "Futures",
      table: "futures",
      columns: [
        c("symbol", "Future", "text"),
        c("name", "Name", "text", { width: "minmax(160px, 2fr)" }),
        c("region", "Region", "text"),
        c("last", "Last", "num", { dp: 2 }),
        c("chg", "Chg", "signed", { dp: 2, tone: true }),
        c("chg_pct", "Chg %", "signedPct", { tone: true }),
        c("cash", "Cash index", "text"),
        c("cash_last", "Cash", "num", { dp: 2 }),
        c("basis", "Basis", "signed", { dp: 2, tone: true }),
        c("date", "Session", "text"),
      ],
    },
  ],
  notes: [{ key: "note", label: "Note" }],
  detail: () => "Continuous front month, delayed · Personal use (Yahoo), off unless enabled in settings · basis = future − cash",
};

// ------------------------------------------------------------------------------------------------- BECO

export const BECO: BoardSpec = {
  board: "beco",
  className: "brd-beco",
  label: "Economics hub",
  what: "headline indicators",
  provider: "sentinel",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "Hub", options: opts(["*", "Economics"]) },
  params: [],
  views: () => [
    {
      id: "cards",
      label: "Headlines",
      table: "cards",
      columns: [
        c("code", "Function", "text"),
        c("label", "Indicator", "text", { width: "minmax(180px, 2.4fr)" }),
        c("display", "Value", "text", { width: "minmax(120px, 1.6fr)" }),
        c("unit", "Unit", "text"),
        c("date", "Date", "text"),
        c("state", "State", "text"),
      ],
    },
    { id: "functions", label: "Functions", table: "functions", columns: [c("code", "Code", "text"), c("title", "Title", "text", { width: "minmax(160px, 1.6fr)" }), c("what", "What", "text", { width: "minmax(240px, 3fr)" })] },
  ],
  notes: [{ key: "cards", label: "Cards" }],
  detail: () => "Headline values of CYCL, NOWC, ECFC and FEDM and the official Selic and IPCA prints, at the same as-of",
};
