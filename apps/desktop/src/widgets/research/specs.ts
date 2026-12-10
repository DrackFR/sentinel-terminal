// The batch W boards (PersonalBB parity, news signals and research tools): NSIG, ALRT, AIOD, BRIEF and BI. The host
// reads its news backlog, personal-use Yahoo stories and charts, SEC EDGAR and CVM IPE filings and computes every value
// (`market.board`, S4); these specs only name and format what it returns.
import type { BoardRow } from "../board/data";
import type { BoardSpec, Choice, ColDef, ViewDef } from "../board/panel";
import { tickerOf } from "../boardn/specs";

const c = (id: string, header: string, kind: ColDef["kind"] = "num", extra: Partial<ColDef> = {}): ColDef => ({ id, header, kind, ...extra });
const opts = (...xs: (string | [string, string])[]): Choice[] => xs.map((x) => (typeof x === "string" ? { value: x, label: x } : { value: x[0], label: x[1] }));
const str = (row: BoardRow, id: string): string | null => (typeof row[id] === "string" && row[id] !== "" ? (row[id] as string) : null);

const WIDE = "minmax(220px, 3fr)";

const EVENTS: ViewDef = {
  id: "events",
  label: "Events",
  table: "events",
  columns: [
    c("title", "Event", "text", { width: WIDE, prose: true }),
    c("outlets", "Outlets", "int"),
    c("stories", "Stories", "int"),
    c("sources", "Sources", "text"),
    c("tickers", "Tickers", "text"),
    c("first", "First", "datetime"),
    c("last", "Last", "datetime"),
  ],
};
const THEMES: ViewDef = {
  id: "themes",
  label: "Themes",
  table: "themes",
  columns: [c("term", "Theme", "text"), c("recent", "Recent", "int"), c("prior", "Prior", "int"), c("ratio", "Ratio", "num", { dp: 2 })],
};
const stories = (table: string, label: string): ViewDef => ({
  id: table,
  label,
  table,
  columns: [c("published", "Published", "datetime"), c("source", "Source", "text"), c("title", "Headline", "text", { width: WIDE, prose: true }), c("tickers", "Tickers", "text")],
});

// ------------------------------------------------------------------------------------------------- NSIG

export const NSIG: BoardSpec = {
  board: "nsig",
  className: "brd-nsig",
  label: "News signals",
  what: "news signals",
  provider: "news_backlog",
  live: true,
  everyMs: 300_000,
  key: { default: "*", label: "Ticker", placeholder: "* = the watch list, or a ticker (PETR4, AAPL)", fromCtx: tickerOf },
  params: [
    { name: "window", label: "Window", default: "24", options: opts(["6", "6 h"], ["12", "12 h"], ["24", "24 h"]) },
    { name: "min_sources", label: "Outlets", default: "3", options: opts(["2", "2+ outlets"], ["3", "3+ outlets"], ["4", "4+ outlets"], ["5", "5+ outlets"]) },
    { name: "tickers", label: "Watch list", default: "", placeholder: "watch list: PETR4 VALE3 AAPL" },
  ],
  views: (key) =>
    key === "*"
      ? [
          {
            id: "rank",
            label: "Acceleration",
            table: "rank",
            columns: [
              c("ticker", "Ticker", "text"),
              c("signal", "Signal", "text"),
              c("count", "Stories", "int"),
              c("mean", "Usual", "num", { dp: 1 }),
              c("z", "z", "signed", { dp: 2, tone: true }),
              c("covered", "Hours covered", "int"),
              c("status", "Status", "text"),
              c("latest", "Latest", "text", { width: WIDE, prose: true }),
            ],
          },
          EVENTS,
          THEMES,
        ]
      : [
          {
            id: "windows",
            label: "Windows",
            table: "windows",
            columns: [c("window", "Window", "text"), c("signal", "Signal", "text"), c("count", "Stories", "int"), c("mean", "Usual", "num", { dp: 1 }), c("sd", "SD", "num", { dp: 1 }), c("z", "z", "signed", { dp: 2, tone: true }), c("covered", "Covered", "int"), c("status", "Status", "text")],
          },
          { id: "hourly", label: "Hourly", table: "hourly", columns: [c("hour", "Hour", "datetime"), c("count", "Stories", "int"), c("usual", "Usual", "num", { dp: 2 })], chart: { y: "count", label: "Stories per hour" } },
          EVENTS,
          THEMES,
          stories("stories", "Stories"),
        ],
  notes: [
    { key: "signal", label: "Signal" },
    { key: "window", label: "Window" },
    { key: "min_sources", label: "Event outlets" },
    { key: "stories", label: "Stories read" },
    { key: "tickers", label: "Watch list" },
    { key: "feeds", label: "Feeds" },
    { key: "method", label: "Method" },
  ],
  detail: (_a, rows) => `${rows.length} rows`,
  drill: (row) => str(row, "ticker"),
};

// ------------------------------------------------------------------------------------------------- ALRT

export const ALRT: BoardSpec = {
  board: "alrt",
  className: "brd-alrt",
  label: "Filing alerts",
  what: "filing alerts",
  provider: "sec_edgar",
  live: false,
  everyMs: 600_000,
  key: { default: "*", label: "Ticker", placeholder: "* = every watched security, or one ticker" },
  params: [
    { name: "tickers", label: "Watch list", default: "", placeholder: "watch list: PETR4 VALE3 AAPL" },
    { name: "market", label: "Market", default: "ALL", options: opts(["ALL", "Brazil + US"], ["BR", "Brazil (CVM)"], ["US", "US (SEC)"]) },
    { name: "days", label: "Days", default: "30", options: opts(["7", "7 days"], ["30", "30 days"], ["90", "90 days"]) },
    { name: "only", label: "Importance", default: "", options: opts(["", "All filings"], ["HIGH", "High only"]) },
  ],
  views: () => [
    {
      id: "filings",
      label: "Filings",
      table: "filings",
      columns: [
        c("known_at", "Known", "datetime"),
        c("date", "Date", "text"),
        c("ticker", "Ticker", "text"),
        c("market", "Mkt", "text"),
        c("kind", "Kind", "text"),
        c("importance", "!", "text"),
        c("subject", "Subject", "text", { width: WIDE, prose: true }),
        c("source", "Source", "text"),
      ],
    },
    { id: "tickers", label: "By ticker", table: "tickers", columns: [c("ticker", "Ticker", "text"), c("filings", "Filings", "int")] },
  ],
  notes: [
    { key: "halves", label: "Sources" },
    { key: "watched", label: "Watched" },
    { key: "days", label: "Days" },
    { key: "high", label: "High importance" },
    { key: "latency", label: "Latency" },
  ],
  detail: (_a, rows) => `${rows.length} filings`,
  drill: (row) => str(row, "ticker"),
};

// ------------------------------------------------------------------------------------------------- AIOD

export const AIOD: BoardSpec = {
  board: "aiod",
  className: "brd-aiod",
  label: "Automated summary",
  what: "the security summary",
  provider: "yahoo",
  live: false,
  everyMs: 900_000,
  key: { default: "PETR4", label: "Security", placeholder: "PETR4, AAPL", fromCtx: tickerOf },
  params: [],
  views: () => [
    { id: "summary", label: "Summary", table: "summary", columns: [c("section", "Section", "text"), c("text", "Summary", "text", { width: "minmax(320px, 5fr)" }), c("function", "See", "text")] },
    { id: "headlines", label: "Headlines", table: "headlines", columns: [c("published", "Published", "datetime"), c("source", "Source", "text"), c("title", "Headline", "text", { width: WIDE, prose: true })] },
  ],
  notes: [
    { key: "benchmark", label: "Benchmark" },
    { key: "headline", label: "Latest headline" },
    { key: "disclaimer", label: "Note" },
  ],
};

// ------------------------------------------------------------------------------------------------ BRIEF

export const BRIEF: BoardSpec = {
  board: "brief",
  className: "brd-brief",
  label: "Daily brief",
  what: "the brief",
  provider: "news_backlog",
  live: true,
  everyMs: 600_000,
  key: { default: "*", label: "Edition", options: opts(["*", "Today"]) },
  params: [
    { name: "hours", label: "Window", default: "24", options: opts(["6", "6 h"], ["12", "12 h"], ["24", "24 h"], ["48", "48 h"], ["72", "72 h"]) },
    { name: "tickers", label: "Watch list", default: "", placeholder: "companies: PETR4 VALE3 AAPL" },
  ],
  views: () => [
    {
      id: "brief",
      label: "Brief",
      table: "brief",
      columns: [c("section", "Section", "text"), c("lead", "Lead", "text", { prose: true }), c("text", "Text", "text", { width: "minmax(320px, 5fr)", prose: true })],
    },
  ],
  notes: [
    { key: "edition", label: "Edition" },
    { key: "window", label: "Window" },
    { key: "feeds", label: "Feeds" },
    { key: "method", label: "Method" },
    { key: "agenda", label: "Agenda" },
  ],
};

// --------------------------------------------------------------------------------------------------- BI

export const BI_INDUSTRIES = opts(
  ["*", "All industries"],
  ["ENERGY", "Energy"],
  ["MAT", "Materials"],
  ["INDU", "Industrials"],
  ["DISC", "Consumer discretionary"],
  ["STAP", "Consumer staples"],
  ["HC", "Health care"],
  ["FIN", "Financials"],
  ["TECH", "Technology"],
  ["COMM", "Communication"],
  ["UTIL", "Utilities"],
  ["RE", "Real estate"],
  ["ECON", "Economy"],
  ["CREDIT", "Credit"],
);

export const BI: BoardSpec = {
  board: "bi",
  className: "brd-bi",
  label: "Industry research",
  what: "industry research",
  provider: "news_backlog",
  live: false,
  everyMs: 900_000,
  key: { default: "*", label: "Industry", options: BI_INDUSTRIES },
  params: [{ name: "days", label: "Days", default: "7", options: opts(["1", "1 day"], ["3", "3 days"], ["7", "7 days"], ["14", "14 days"], ["30", "30 days"]) }],
  views: (key) =>
    key === "*"
      ? [
          {
            id: "industries",
            label: "Industries",
            table: "industries",
            columns: [c("code", "Code", "text"), c("name", "Industry", "text"), c("stories", "Stories", "int"), c("latest_at", "Latest", "datetime"), c("latest", "Latest story", "text", { width: WIDE, prose: true }), c("bellwethers", "Bellwethers", "text")],
          },
        ]
      : [stories("news", "News"), THEMES, EVENTS, { id: "companies", label: "Companies", table: "companies", columns: [c("ticker", "Ticker", "text"), c("stories", "Stories", "int"), c("feed", "Feed", "text")] }],
  notes: [
    { key: "industry", label: "Industry" },
    { key: "window", label: "Window" },
    { key: "feeds", label: "Feeds" },
    { key: "scope", label: "Scope" },
  ],
  drill: (row) => str(row, "code"),
};
