// GRID universes (SPEC-0021 §4.7, Amendment A3). Each list matches an id set the host's catalog knows
// (`idx:` WEI indices, `cmd:` GLCO futures, `us:` and `br:` curated equities); unknown ids are never fetched.
import { GLCO_CONTRACTS } from "./glco";
import { WEI_CASH_INDICES } from "./wei";

export interface GridItem {
  readonly id: string;
  readonly label: string;
  readonly name: string;
}

export interface GridUniverse {
  readonly key: string;
  readonly label: string;
  readonly items: readonly GridItem[];
}

const eq = (prefix: string, tickers: readonly string[]): GridItem[] =>
  tickers.map((t) => ({ id: `${prefix}:${t}`, label: t, name: t }));

export const US_MEGA_TICKERS: readonly string[] = [
  "AAPL", "MSFT", "NVDA", "GOOGL", "AMZN", "META", "AVGO", "TSLA", "BRK-B", "LLY", "JPM",
  "V", "WMT", "ORCL", "XOM", "MA", "UNH", "COST", "NFLX", "PG", "JNJ",
  "HD", "ABBV", "BAC", "KO", "AMD", "CRM", "CVX", "PLTR", "CSCO",
];

export const IBOV_TOP_TICKERS: readonly string[] = [
  "PETR4", "VALE3", "ITUB4", "BBDC4", "BBAS3", "B3SA3", "ABEV3", "WEGE3", "ITSA4", "BPAC11",
  "PETR3", "SBSP3", "ELET3", "SUZB3", "RENT3", "EQTL3", "RDOR3", "PRIO3", "GGBR4", "RADL3",
];

/** WEI indices the personal-use bar source does not carry (WEI A2: TOPIX); GRID leaves them out. */
export const GRID_NOT_CARRIED: ReadonlySet<string> = new Set(["idx:TOPIX"]);

export const GRID_UNIVERSES: readonly GridUniverse[] = [
  {
    key: "GRID.WEI",
    label: "World indices",
    items: WEI_CASH_INDICES.filter((i) => !GRID_NOT_CARRIED.has(i.id)).map((i) => ({ id: i.id, label: i.tkr, name: i.name })),
  },
  { key: "GRID.GLCO", label: "Commodities", items: GLCO_CONTRACTS.map((c) => ({ id: c.id, label: c.root, name: c.name })) },
  { key: "GRID.USMEGA", label: "US mega caps", items: eq("us", US_MEGA_TICKERS) },
  { key: "GRID.IBOV", label: "Ibovespa top 20", items: eq("br", IBOV_TOP_TICKERS) },
];

export function gridUniverse(key: string): GridUniverse {
  return GRID_UNIVERSES.find((u) => u.key === key) ?? (GRID_UNIVERSES[0] as GridUniverse);
}
