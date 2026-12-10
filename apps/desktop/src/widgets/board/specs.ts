// The ten batch K boards (PersonalBB parity): subject, options, views, columns and notes of each. The host computes
// every value (`market.board`); these specs only name and format what it returns.
import { hostSymbol } from "../derivs/shared";
import { pivotLong, type BoardRow } from "./data";
import type { BoardSpec, Choice, ColDef } from "./panel";

const c = (id: string, header: string, kind: ColDef["kind"] = "num", extra: Partial<ColDef> = {}): ColDef => ({ id, header, kind, ...extra });
const opts = (...xs: (string | [string, string])[]): Choice[] => xs.map((x) => (typeof x === "string" ? { value: x, label: x } : { value: x[0], label: x[1] }));
const one = (id: string, label: string, table: string, columns?: readonly ColDef[], chart?: { y: string; label: string }) => [
  { id, label, table, ...(columns !== undefined ? { columns } : {}), ...(chart !== undefined ? { chart } : {}) },
];

// ------------------------------------------------------------------------------------------------- COMM

export const COMM: BoardSpec = {
  board: "comm",
  className: "brd-comm",
  label: "Commodities",
  what: "commodity products",
  provider: "yahoo",
  live: true,
  everyMs: 60_000,
  key: { default: "*", label: "Root or alias" },
  params: [
    { name: "cls", label: "Class", default: "", options: opts(["", "All classes"], "ENERGY", "AGRI", "METALS", "ENV", "CRUDE", "PRODUCTS", "GAS", "PRECIOUS", "BASE", "GRAINS", "OILSEEDS", "SOFTS", "LIVESTOCK", "INDEX") },
    { name: "type", label: "Type", default: "", options: opts(["", "All types"], "OUTRIGHT", "SPREAD") },
    { name: "loc", label: "Location", default: "", options: opts(["", "All locations"], ["NA", "North America"], ["EU", "Europe"], ["BR", "Brazil"], ["GL", "Global"]) },
    { name: "q", label: "Search", default: "", placeholder: "Search" },
  ],
  views: () =>
    one("products", "Products", "products", [
      c("id", "ID", "text", { width: "minmax(56px, 0.6fr)" }),
      c("name", "Name", "text", { width: "minmax(180px, 3fr)" }),
      c("class", "Class", "text"),
      c("type", "Type", "text"),
      c("exchange", "Exchange", "text"),
      c("unit", "Unit", "text"),
      c("contract", "Contract", "text"),
      c("last", "Last", "num", { dp: 3 }),
      c("chg", "Chg", "signed", { dp: 3, tone: true }),
      c("chg_pct", "Chg %", "signedPct", { tone: true }),
      c("date", "Date", "text"),
    ]),
  notes: [
    { key: "rows", label: "Rows" },
    { key: "b3", label: "B3 (brapi)" },
  ],
  detail: (a, rows) => `${rows.length} products · US/EU months: Yahoo (personal use, delayed) · B3: brapi Pro settlements · ICE-only roots show —${a.notes["b3"] !== undefined && a.notes["b3"] !== "LIVE" ? ` · B3 ${a.notes["b3"].toLowerCase()}` : ""}`,
};

// --------------------------------------------------------------------------------------------------- CT

export const CT: BoardSpec = {
  board: "ct",
  className: "brd-ct",
  label: "Contract table",
  what: "listed contracts",
  provider: "yahoo",
  live: true,
  everyMs: 60_000,
  key: { default: "CL", label: "Root", placeholder: "Root (CL, NG, DOL, DI1, CCM…)" },
  params: [],
  views: () =>
    one(
      "contracts",
      "Contracts",
      "contracts",
      [
        c("symbol", "Contract", "text"),
        c("month", "Month", "text"),
        c("value", "Last / settle", "num", { dp: 4 }),
        c("kind", "Kind", "text"),
        c("chg", "Chg", "signed", { dp: 4, tone: true }),
        c("chg_pct", "Chg %", "signedPct", { tone: true }),
        c("open", "Open", "num", { dp: 4 }),
        c("high", "High", "num", { dp: 4 }),
        c("low", "Low", "num", { dp: 4 }),
        c("volume", "Volume", "compact"),
        c("open_interest", "Open int.", "compact"),
        c("to_front", "vs front", "signed", { dp: 4, tone: true }),
        c("expiry", "Expiry", "text"),
        c("date", "Session", "text"),
      ],
      { y: "value", label: "Curve" },
    ),
  notes: [
    { key: "name", label: "Name" },
    { key: "exchange", label: "Exchange" },
    { key: "unit", label: "Unit" },
    { key: "size", label: "Size" },
    { key: "tick", label: "Tick" },
    { key: "contracts", label: "Contracts" },
    { key: "volume", label: "Volume" },
    { key: "open_interest", label: "Open int." },
    { key: "slope", label: "Slope (12 m)" },
    { key: "why", label: "Note" },
  ],
  detail: (a, rows) => `${rows.length} contracts of ${a.notes["root"] ?? "—"} · expiries from the exchange rule unless the source gives them`,
};

// ------------------------------------------------------------------------------------------------- CFVL

export const CFVL: BoardSpec = {
  board: "cfvl",
  className: "brd-cfvl",
  label: "Futures swaps matrix",
  what: "the swaps matrix",
  provider: "yahoo",
  live: true,
  everyMs: 60_000,
  key: {
    default: "OIL",
    label: "Family",
    options: opts(["OIL", "Crude & products"], ["GAS", "Natural gas"], ["METALS", "Metals"], ["GRAINS", "Grains & oilseeds"], ["SOFTS", "Softs"], ["LIVESTOCK", "Livestock & dairy"], ["B3", "B3 agriculture"]),
  },
  params: [
    { name: "tenor", label: "Tenors", default: "SPECIFIC", options: opts(["SPECIFIC", "Specific"], ["ROLLING", "Rolling"], ["HYBRID", "Hybrid"]) },
    { name: "fx", label: "Currency", default: "DEFAULT", options: opts(["DEFAULT", "Native"], "USD", "EUR", "BRL") },
  ],
  views: () => [
    {
      id: "matrix",
      label: "Matrix",
      table: "matrix",
      // Value columns `c0…cN` (their labels ride the `columns` table; ids are shown with the family's order).
      columns: (a) => [
        c("tenor", "Tenor", "text", { width: "minmax(72px, 0.8fr)" }),
        ...a.columns.filter((x) => /^c\d+$/.test(x)).map((x) => c(x, a.notes[`label_${x}`] ?? x.toUpperCase(), "num", { dp: 3 })),
      ],
    },
    { id: "moves", label: "Top moves", table: "moves", columns: [c("column", "Column", "text"), c("tenor", "Tenor", "text"), c("contract", "Contract", "text"), c("prev", "Prev", "num", { dp: 3 }), c("value", "Now", "num", { dp: 3 }), c("pct", "Chg %", "signedPct", { tone: true })] },
    { id: "columns", label: "Columns", table: "columns", columns: [c("id", "ID", "text"), c("code", "Code", "text"), c("label", "Column", "text"), c("unit", "Unit", "text"), c("roots", "Legs", "text")] },
  ],
  notes: [
    { key: "family_name", label: "Family" },
    { key: "tenor", label: "Tenors" },
    { key: "fx", label: "Currency" },
    { key: "eurusd", label: "EURUSD" },
    { key: "usdbrl", label: "USDBRL" },
  ],
  detail: (a) => `Average of the reference contract over each tenor's weekdays; spreads, cracks and ratios from those averages · ${a.notes["method"] !== undefined ? "no model" : ""}`,
};

// ------------------------------------------------------------------------------------------------ FUTOPT

const chainCols: ColDef[] = [
  c("call_oi", "C OI", "compact"),
  c("call_volume", "C vol", "compact"),
  c("call_iv", "C IV", "num", { dp: 3 }),
  c("call_delta", "C Δ", "num", { dp: 2 }),
  c("call_bid", "C bid", "num", { dp: 2 }),
  c("call_ask", "C ask", "num", { dp: 2 }),
  c("call_last", "C last", "num", { dp: 2 }),
  c("strike", "Strike", "num", { dp: 2 }),
  c("put_last", "P last", "num", { dp: 2 }),
  c("put_bid", "P bid", "num", { dp: 2 }),
  c("put_ask", "P ask", "num", { dp: 2 }),
  c("put_delta", "P Δ", "num", { dp: 2 }),
  c("put_iv", "P IV", "num", { dp: 3 }),
  c("put_volume", "P vol", "compact"),
  c("put_oi", "P OI", "compact"),
  c("gamma", "Γ", "num", { dp: 4 }),
];

export const FUTOPT: BoardSpec = {
  board: "futopt",
  className: "brd-futopt",
  label: "Options on B3 futures",
  what: "futures options",
  provider: "brapi",
  live: false,
  everyMs: 900_000,
  key: { default: "CCM", label: "Futures root", placeholder: "Root (CCM, BGI, ICF, SJC…)" },
  params: [{ name: "expiry", label: "Expiry", default: "", placeholder: "Expiry YYYY-MM-DD (nearest)" }],
  views: () => [
    { id: "chain", label: "Chain", table: "chain", columns: chainCols },
    { id: "expiries", label: "Expiries", table: "expiries", columns: [c("expiry", "Listed expiry", "text")] },
  ],
  notes: [
    { key: "expiry", label: "Expiry" },
    { key: "underlying_price", label: "Underlying" },
    { key: "business_days", label: "Business days" },
    { key: "multiplier", label: "Multiplier" },
    { key: "iv_mode", label: "IV" },
    { key: "why", label: "Note" },
  ],
  detail: (a, rows) => `${rows.length} strikes · brapi Pro end-of-day · IV ${a.notes["iv_mode"] === "own" ? "solved by the host (Black-76)" : "from the source"}`,
};

// -------------------------------------------------------------------------------------------------- OPTA

export const OPTA: BoardSpec = {
  board: "opta",
  className: "brd-opta",
  label: "Options analysis",
  what: "options aggregates",
  provider: "brapi",
  live: false,
  everyMs: 900_000,
  key: {
    default: "PETR4",
    label: "Underlying",
    placeholder: "Underlying (PETR4, VALE3, SPY…)",
    fromCtx: (ctx) => {
      const s = hostSymbol(ctx.symbolDisplay);
      return s === null ? null : s.endsWith(".SA") ? s.slice(0, -3) : s;
    },
  },
  params: [
    { name: "expiry", label: "Expiry", default: "ALL", placeholder: "ALL or YYYY-MM-DD" },
    { name: "n", label: "Expiries", default: "4", options: opts(["1", "1 expiry"], ["2", "2 expiries"], ["4", "4 expiries"], ["8", "8 expiries"]) },
  ],
  views: () => [
    {
      id: "strikes",
      label: "By strike",
      table: "strikes",
      columns: [
        c("strike", "Strike", "num"),
        c("call_oi", "OI calls", "compact"),
        c("put_oi", "OI puts", "compact"),
        c("call_volume", "Vol calls", "compact"),
        c("put_volume", "Vol puts", "compact"),
        c("call_gex", "GEX calls", "compact", { tone: true }),
        c("put_gex", "GEX puts", "compact", { tone: true }),
        c("net_gex", "Net GEX", "compact", { tone: true }),
      ],
      chart: { y: "net_gex", label: "Net GEX by strike" },
    },
    {
      id: "expiries",
      label: "By expiry",
      table: "expiries",
      columns: [
        c("expiry", "Expiry", "text"),
        c("years", "Years", "num", { dp: 3 }),
        c("call_oi", "OI calls", "compact"),
        c("put_oi", "OI puts", "compact"),
        c("call_volume", "Vol calls", "compact"),
        c("put_volume", "Vol puts", "compact"),
        c("pcr_oi", "PCR OI", "num", { dp: 3 }),
        c("pcr_volume", "PCR vol", "num", { dp: 3 }),
        c("max_pain", "Max pain", "num"),
      ],
    },
    { id: "listed", label: "Listed", table: "listed", columns: [c("expiry", "Listed expiry", "text")] },
  ],
  notes: [
    { key: "spot", label: "Spot" },
    { key: "pcr_oi", label: "PCR OI" },
    { key: "pcr_volume", label: "PCR vol" },
    { key: "max_pain", label: "Max pain" },
    { key: "oi_call_wall", label: "OI call wall" },
    { key: "oi_put_wall", label: "OI put wall" },
    { key: "net_gex", label: "Net GEX" },
    { key: "gamma_flip", label: "Gamma flip" },
    { key: "gamma_call_wall", label: "Γ call wall" },
    { key: "gamma_put_wall", label: "Γ put wall" },
    { key: "iv_mode", label: "IV" },
    { key: "multiplier", label: "Multiplier" },
  ],
  detail: (a) => `Expiries ${a.notes["expiries"] ?? "—"} · ${a.notes["hypothesis"] ?? ""}`,
};

// -------------------------------------------------------------------------------------------------- OPOS

/** OPOS (SPEC-0036): options positioning per underlying, from the same chain snapshots as OPTA. */
export const OPOS: BoardSpec = {
  board: "opos",
  className: "brd-opos",
  label: "Options positioning",
  what: "options positioning",
  provider: "brapi",
  live: false,
  everyMs: 900_000,
  key: OPTA.key,
  params: [
    { name: "expiry", label: "Expiry", default: "ALL", placeholder: "ALL or YYYY-MM-DD" },
    { name: "n", label: "Expiries", default: "4", options: opts(["1", "1 expiry"], ["2", "2 expiries"], ["4", "4 expiries"], ["8", "8 expiries"]) },
    { name: "band", label: "Strikes", default: "20", options: opts(["5", "±5 %"], ["10", "±10 %"], ["20", "±20 %"], ["50", "±50 %"], ["ALL", "All strikes"]) },
  ],
  views: () => [
    {
      id: "gamma",
      label: "Gamma",
      table: "strikes",
      columns: [
        c("strike", "Strike", "num"),
        c("dist_pct", "vs spot", "signedPct", { tone: true }),
        c("call_gex", "GEX calls", "compact", { tone: true }),
        c("put_gex", "GEX puts", "compact", { tone: true }),
        c("net_gex", "Net GEX", "compact", { tone: true }),
        c("cum_gex", "Cum. GEX", "compact", { tone: true }),
        c("net_dex", "Net DEX", "compact", { tone: true }),
      ],
      chart: { y: "net_gex", label: "Net GEX by strike" },
    },
    {
      id: "oi",
      label: "Open interest",
      table: "strikes",
      columns: [
        c("strike", "Strike", "num"),
        c("dist_pct", "vs spot", "signedPct", { tone: true }),
        c("call_oi", "OI calls", "compact"),
        c("put_oi", "OI puts", "compact"),
        c("net_oi", "OI calls − puts", "compact", { tone: true }),
        c("call_volume", "Vol calls", "compact"),
        c("put_volume", "Vol puts", "compact"),
      ],
      chart: { y: "net_oi", label: "Call minus put open interest by strike" },
    },
    {
      id: "walls",
      label: "Walls",
      table: "walls",
      columns: [c("kind", "Wall", "text"), c("rank", "#", "int"), c("strike", "Strike", "num"), c("value", "Size", "compact", { tone: true }), c("dist_pct", "vs spot", "signedPct", { tone: true })],
    },
    {
      id: "expiries",
      label: "By expiry",
      table: "expiries",
      columns: [
        c("expiry", "Expiry", "text"),
        c("call_oi", "OI calls", "compact"),
        c("put_oi", "OI puts", "compact"),
        c("pcr_oi", "PCR OI", "num", { dp: 3 }),
        c("pcr_volume", "PCR vol", "num", { dp: 3 }),
        c("max_pain", "Max pain", "num"),
        c("net_gex", "Net GEX", "compact", { tone: true }),
        c("net_dex", "Net DEX", "compact", { tone: true }),
      ],
    },
  ],
  notes: [
    { key: "spot", label: "Spot" },
    { key: "regime", label: "Regime" },
    { key: "net_gex", label: "Net GEX" },
    { key: "gamma_flip", label: "Gamma flip" },
    { key: "gamma_flip_dist", label: "Flip vs spot %" },
    { key: "net_dex", label: "Net DEX" },
    { key: "pcr_oi", label: "PCR OI" },
    { key: "pcr_volume", label: "PCR vol" },
    { key: "max_pain", label: "Max pain" },
    { key: "max_pain_dist", label: "Max pain vs spot %" },
    { key: "oi_call_wall", label: "OI call wall" },
    { key: "oi_put_wall", label: "OI put wall" },
    { key: "gamma_call_wall", label: "+Γ wall" },
    { key: "gamma_put_wall", label: "−Γ wall" },
    { key: "iv_mode", label: "IV" },
    { key: "multiplier", label: "Multiplier" },
    { key: "why", label: "Note" },
  ],
  detail: (a) =>
    `Expiries ${a.notes["expiries"] ?? "—"}${a.notes["snapshot"] !== undefined ? ` · chain captured ${a.notes["snapshot"].slice(0, 16).replace("T", " ")} UTC` : ""} · ${a.notes["hypothesis"] ?? ""}`,
};

// --------------------------------------------------------------------------------------------------- VXC

export const VXC: BoardSpec = {
  board: "vxc",
  className: "brd-vxc",
  label: "VIX futures curve",
  what: "VIX futures settlements",
  provider: "cboe",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "Curve", options: opts(["*", "VX settlements"]) },
  params: [{ name: "months", label: "History", default: "12", options: opts(["3", "3 months"], ["6", "6 months"], ["12", "1 year"], ["24", "2 years"], ["60", "5 years"]) }],
  views: () => [
    {
      id: "curve",
      label: "Curve",
      table: "curve",
      columns: [c("contract", "Contract", "text"), c("expiry", "Expiry", "text"), c("days", "Days", "int"), c("settle", "Settle", "num", { dp: 3 }), c("change", "Chg", "signed", { dp: 3, tone: true }), c("volume", "Volume", "compact"), c("open_interest", "Open int.", "compact")],
      chart: { y: "settle", label: "Term structure" },
    },
    { id: "indexes", label: "VIX family", table: "indexes", columns: [c("symbol", "Index", "text"), c("days", "Horizon (d)", "int"), c("close", "Close", "num"), c("date", "Date", "text")] },
    {
      id: "history",
      label: "History",
      table: "history",
      columns: [c("time_ms", "Session", "date"), c("m1", "M1", "num", { dp: 3 }), c("m2", "M2", "num", { dp: 3 }), c("spread", "M2−M1", "signed", { dp: 3, tone: true }), c("contango_pct", "Contango %", "signedPct", { tone: true }), c("vix", "VIX", "num")],
      chart: { y: "contango_pct", label: "M1/M2 contango %" },
    },
  ],
  notes: [
    { key: "as_of", label: "Session" },
    { key: "state", label: "Shape" },
    { key: "m1", label: "M1" },
    { key: "m2", label: "M2" },
    { key: "contango_pct", label: "Contango %" },
    { key: "vix", label: "VIX" },
    { key: "front_premium_pct", label: "M1 vs VIX %" },
    { key: "vx30", label: "VX30" },
    { key: "roll30_pct", label: "30d roll %" },
    { key: "backwardation_share_pct", label: "Backwardation %" },
  ],
  detail: () => "Cboe CFE daily settlements (official); a session is known from the next morning",
};

// -------------------------------------------------------------------------------------------------- DSET

const DSET_IDS: Choice[] = opts(
  ["*", "Catalogue"],
  ["OILPX", "Energy spot prices (STEO)"],
  ["OILPROD", "Crude oil production (STEO)"],
  ["COMMPX", "Primary commodity prices"],
  ["EUGAS", "EU natural gas supply"],
  ["EUOIL", "EU crude oil balance"],
  ["EUPOW", "EU electricity balance"],
  ["POLICY", "Central bank policy rates"],
  ["USD", "Dollar indexes and FX (H.10)"],
  ["WEO", "WEO real GDP growth"],
  ["WEOCPI", "WEO inflation"],
);

export const DSET: BoardSpec = {
  board: "dset",
  className: "brd-dset",
  label: "Dataset library",
  what: "dataset values",
  provider: "dbnomics",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "Dataset", options: DSET_IDS },
  params: [{ name: "periods", label: "Periods", default: "24", options: opts(["12", "12 periods"], ["24", "24 periods"], ["60", "60 periods"]) }],
  views: (key) =>
    key === "*"
      ? one("catalog", "Catalogue", "catalog", [c("id", "ID", "text"), c("title", "Title", "text", { width: "minmax(180px, 2fr)" }), c("category", "Category", "text"), c("publisher", "Publisher", "text"), c("dataset", "Dataset", "text"), c("about", "About", "text", { width: "minmax(240px, 3fr)" })])
      : [
          {
            id: "pivot",
            label: "Series × period",
            table: "pivot",
            transform: (a) => {
              const p = pivotLong(a.rows, 12);
              return {
                rows: p.rows,
                columns: [c("label", "Series", "text", { width: "minmax(220px, 3fr)" }), ...p.periods.map((x) => c(`p:${x}`, p.forecast.has(x) ? `${x} (f)` : x, "num"))],
              };
            },
          },
          { id: "long", label: "Long form", table: "pivot", columns: [c("series", "Code", "text"), c("label", "Series", "text"), c("period", "Period", "text"), c("value", "Value", "num"), c("forecast", "Projection", "int")] },
        ],
  notes: [
    { key: "title", label: "Dataset" },
    { key: "publisher", label: "Publisher" },
    { key: "dataset", label: "Source id" },
    { key: "series", label: "Series" },
  ],
  detail: (a) => (a.table === "catalog" ? "Curated official datasets read through DBnomics" : "Official publisher data via DBnomics · (f) = the publisher's projection"),
  drill: (row: BoardRow) => (typeof row["id"] === "string" ? row["id"] : null),
};

// -------------------------------------------------------------------------------------------------- DEFI

const llamaCols = {
  chains: [c("name", "Chain", "text"), c("token", "Token", "text"), c("tvl", "TVL $", "compact"), c("share_pct", "Share", "pct", { dp: 1 })],
  protocols: [c("name", "Protocol", "text"), c("symbol", "Token", "text"), c("category", "Category", "text"), c("chains", "Chains", "text"), c("tvl", "TVL $", "compact"), c("change_1d", "Δ1D %", "signedPct", { tone: true }), c("change_7d", "Δ7D %", "signedPct", { tone: true }), c("mcap", "Mcap", "compact"), c("mcap_tvl", "Mcap/TVL", "num")],
  stables: [c("name", "Stablecoin", "text"), c("symbol", "Symbol", "text"), c("peg", "Peg", "text"), c("mechanism", "Mechanism", "text"), c("circulating", "Supply $", "compact"), c("change_1d", "Δ1D %", "signedPct", { tone: true }), c("change_7d", "Δ7D %", "signedPct", { tone: true }), c("change_30d", "Δ30D %", "signedPct", { tone: true }), c("price", "Price", "num", { dp: 4 }), c("depeg_pct", "Depeg %", "signedPct", { dp: 3, tone: true })],
  volumes: [c("name", "Protocol", "text"), c("category", "Category", "text"), c("chains", "Chains", "text"), c("total_24h", "24h $", "compact"), c("total_7d", "7d $", "compact"), c("total_30d", "30d $", "compact"), c("change_1d", "Δ1D %", "signedPct", { tone: true }), c("change_7d", "Δ7D %", "signedPct", { tone: true })],
  yields: [c("chain", "Chain", "text"), c("project", "Project", "text"), c("symbol", "Pool", "text"), c("tvl", "TVL $", "compact"), c("apy", "APY %", "num"), c("apy_base", "Base %", "num"), c("apy_reward", "Reward %", "num"), c("stable", "Stable", "text"), c("il_risk", "IL", "text")],
};

export const DEFI: BoardSpec = {
  board: "defi",
  className: "brd-defi",
  label: "DeFi monitor",
  what: "DeFi data",
  provider: "defillama",
  live: false,
  everyMs: 900_000,
  key: { default: "OVERVIEW", label: "View", options: opts(["OVERVIEW", "Overview"], ["CHAINS", "Chains"], ["PROTOCOLS", "Protocols"], ["STABLE", "Stablecoins"], ["DEX", "DEX volume"], ["FEES", "Fees"], ["YIELDS", "Yields"]) },
  params: [
    { name: "chain", label: "Chain", default: "", placeholder: "Chain filter" },
    { name: "category", label: "Category", default: "", placeholder: "Category filter" },
    { name: "stable", label: "Pools", default: "", options: opts(["", "All pools"], ["1", "Stablecoin pools"]) },
  ],
  views: (key) => {
    switch (key) {
      case "CHAINS":
        return one("chains", "Chains", "chains", llamaCols.chains);
      case "PROTOCOLS":
        return one("protocols", "Protocols", "protocols", llamaCols.protocols);
      case "STABLE":
        return one("stables", "Stablecoins", "stables", llamaCols.stables);
      case "DEX":
        return one("dexs", "DEX", "dexs", llamaCols.volumes);
      case "FEES":
        return one("fees", "Fees", "fees", llamaCols.volumes);
      case "YIELDS":
        return one("yields", "Yields", "yields", llamaCols.yields);
      default:
        return [
          { id: "chains", label: "Top chains", table: "chains", columns: llamaCols.chains },
          { id: "tvl", label: "Total TVL", table: "tvl", columns: [c("time_ms", "Date", "date"), c("tvl", "TVL $", "compact")], chart: { y: "tvl", label: "Total DeFi TVL" } },
        ];
    }
  },
  notes: [
    { key: "total_tvl", label: "Total TVL $" },
    { key: "change_1d_pct", label: "Δ1D %" },
    { key: "change_7d_pct", label: "Δ7D %" },
    { key: "change_30d_pct", label: "Δ30D %" },
    { key: "total_supply", label: "Stablecoin supply $" },
    { key: "total_24h", label: "Total 24h $" },
  ],
  detail: (_a, rows) => `${rows.length} rows · DefiLlama (free public API)`,
};

// --------------------------------------------------------------------------------------------------- COT

const COT_CLASSES = opts(["SPEC", "Speculators"], ["NONCOMM", "Non-commercial"], ["COMM", "Commercial"], ["NONREPT", "Non-reportable"], ["MM", "Managed money"], ["PM", "Producers"], ["SWAP", "Swap dealers"], ["OTHER", "Other reportables"], ["LEV", "Leveraged funds"], ["AM", "Asset managers"], ["DEALER", "Dealers"]);

export const COT: BoardSpec = {
  board: "cot",
  className: "brd-cot",
  label: "Commitments of Traders",
  what: "COT positions",
  provider: "cftc",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "Contract code", placeholder: "CFTC code (blank = screen)" },
  params: [
    { name: "class", label: "Class", default: "SPEC", options: COT_CLASSES },
    { name: "window", label: "Window", default: "3Y", options: opts(["1Y", "1 year"], ["3Y", "3 years"], ["5Y", "5 years"]) },
  ],
  views: (key) =>
    key === "*"
      ? one("screen", "Screen", "screen", [
          c("code", "Code", "text", { width: "minmax(64px, 0.6fr)" }),
          c("name", "Contract", "text", { width: "minmax(200px, 3fr)" }),
          c("group", "Group", "text"),
          c("class", "Class", "text"),
          c("as_of", "As of", "text"),
          c("open_interest", "OI", "compact"),
          c("oi_change", "ΔOI", "compact", { tone: true }),
          c("net", "Net", "compact", { tone: true }),
          c("net_change", "ΔNet", "compact", { tone: true }),
          c("net_pct_oi", "% OI", "num", { dp: 1, tone: true }),
          c("percentile", "Pctile", "int"),
          c("cot_index", "COT idx", "int"),
          c("z_score", "z", "num", { tone: true }),
        ])
      : one(
          "history",
          "History",
          "history",
          [
            c("as_of", "As of", "text"),
            c("open_interest", "OI", "compact"),
            c("net", "Net", "compact", { tone: true }),
            c("long", "Long", "compact"),
            c("short", "Short", "compact"),
            c("net_noncomm", "Net non-comm.", "compact", { tone: true }),
            c("net_comm", "Net comm.", "compact", { tone: true }),
            c("net_nonrept", "Net non-rept.", "compact", { tone: true }),
            c("net_mm", "Net MM", "compact", { tone: true }),
          ],
          { y: "net", label: "Net position" },
        ),
  notes: [
    { key: "name", label: "Contract" },
    { key: "units", label: "Units" },
    { key: "resolved_class", label: "Class" },
    { key: "net", label: "Net" },
    { key: "percentile", label: "Percentile" },
    { key: "cot_index", label: "COT index" },
    { key: "z_score", label: "z-score" },
    { key: "window", label: "Window" },
  ],
  detail: (a, rows) => `${rows.length} ${a.table === "screen" ? "contracts by open interest (activate a row for its history)" : "weeks"} · CFTC, positions as of Tuesday, known from the Friday release`,
  drill: (row: BoardRow) => (typeof row["code"] === "string" ? row["code"] : null),
};

// ---------------------------------------------------------------------------------------------------- FG

export const FG: BoardSpec = {
  board: "fg",
  className: "brd-fg",
  label: "Crypto Fear & Greed",
  what: "Fear & Greed readings",
  provider: "alternative_me",
  live: false,
  everyMs: 3_600_000,
  key: { default: "*", label: "Index", options: opts(["*", "Crypto Fear & Greed"]) },
  params: [{ name: "days", label: "History", default: "365", options: opts(["30", "30 days"], ["90", "90 days"], ["365", "1 year"], ["2000", "Max"]) }],
  views: () => one("history", "History", "history", [c("time_ms", "Date", "date"), c("value", "Value", "int"), c("label", "Reading", "text")], { y: "value", label: "Fear & Greed (0–100)" }),
  notes: [
    { key: "value", label: "Now" },
    { key: "label", label: "Reading" },
    { key: "date", label: "Date" },
    { key: "prev_day", label: "Yesterday" },
    { key: "week_ago", label: "Week ago" },
    { key: "month_ago", label: "Month ago" },
    { key: "year_high", label: "1y high" },
    { key: "year_low", label: "1y low" },
  ],
  detail: (_a, rows) => `${rows.length} daily readings · alternative.me (free public API)`,
};

export const BOARD_SPECS: readonly BoardSpec[] = [COMM, CT, CFVL, FUTOPT, OPTA, OPOS, VXC, DSET, DEFI, COT, FG];
