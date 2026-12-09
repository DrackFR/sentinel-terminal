// CRYP.DEFAULT (SPEC-0021 §4.4, Amendment A4). Mirrors `CRYP_DEFAULT` of the host
// (crates/sentinel-host/src/market/crypto.rs): 15 coins (Binance USD-M spot index), then six
// perpetuals (Binance USD-M, Hyperliquid). The first ten coins make the "Sentinel Crypto 10".
export const CRYP_DEFAULT = "CRYP.DEFAULT";

export interface CrypInstrument {
  readonly id: string;
  readonly name: string;
  readonly ticker: string;
  readonly section: "coins" | "futures";
  readonly index10: boolean;
  /** DEMO level (prototype-like). */
  readonly demoLevel: number;
}

const coin = (sym: string, name: string, demoLevel: number, index10: boolean): CrypInstrument => ({
  id: `spot:${sym}`,
  name,
  ticker: sym,
  section: "coins",
  index10,
  demoLevel,
});

const perp = (id: string, name: string, ticker: string, demoLevel: number): CrypInstrument => ({
  id,
  name,
  ticker,
  section: "futures",
  index10: false,
  demoLevel,
});

export const CRYP_INSTRUMENTS: readonly CrypInstrument[] = [
  coin("BTC", "Bitcoin", 91_250, true),
  coin("ETH", "Ethereum", 3_080, true),
  coin("XRP", "XRP", 2.08, true),
  coin("BNB", "BNB", 895, true),
  coin("SOL", "Solana", 136.4, true),
  coin("DOGE", "Dogecoin", 0.142, true),
  coin("TRX", "TRON", 0.281, true),
  coin("ADA", "Cardano", 0.415, true),
  coin("LINK", "Chainlink", 13.9, true),
  coin("AVAX", "Avalanche", 13.6, true),
  coin("XLM", "Stellar", 0.238, false),
  coin("BCH", "Bitcoin Cash", 585, false),
  coin("LTC", "Litecoin", 82.4, false),
  coin("DOT", "Polkadot", 2.11, false),
  coin("ETC", "Ethereum Classic", 13.2, false),
  perp("binance:BTCUSDT", "BTC perpetual", "BTCUSDT", 91_290),
  perp("binance:ETHUSDT", "ETH perpetual", "ETHUSDT", 3_082),
  perp("binance:SOLUSDT", "SOL perpetual", "SOLUSDT", 136.5),
  perp("hyperliquid:BTC", "BTC-PERP (Hyperliquid)", "BTC-PERP", 91_300),
  perp("hyperliquid:ETH", "ETH-PERP (Hyperliquid)", "ETH-PERP", 3_083),
  perp("hyperliquid:SOL", "SOL-PERP (Hyperliquid)", "SOL-PERP", 136.6),
];

export const CRYP_INDEX10: readonly string[] = CRYP_INSTRUMENTS.filter((i) => i.index10).map((i) => i.id);
