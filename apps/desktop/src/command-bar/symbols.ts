// Deterministic mock symbol directory (Wave 2). Real identity resolution
// (OpenFIGI / OpenData) arrives with the DataHub in later waves.
import type { AssetClass } from "./catalog";

export interface MockSymbol {
  symbol: string;
  name: string;
  assetClass: AssetClass;
  exchange: string;
  figi: string;
}

const BASE36 = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ";

/** Deterministic placeholder FIGI (12 chars, `BBG` prefix) derived from a symbol. */
export function mockFigi(symbol: string): string {
  let h = 2166136261;
  for (let i = 0; i < symbol.length; i += 1) {
    h = Math.imul(h ^ symbol.charCodeAt(i), 16777619) >>> 0;
  }
  let out = "BBG";
  let state = h;
  for (let i = 0; i < 9; i += 1) {
    state = (Math.imul(state, 1103515245) + 12345) >>> 0;
    out += BASE36.charAt((state >>> 16) % 36);
  }
  return out;
}

const SEED: readonly (readonly [string, string, AssetClass, string])[] = [
  ["AAPL", "Apple Inc", "EQ", "US"],
  ["MSFT", "Microsoft Corp", "EQ", "US"],
  ["NVDA", "NVIDIA Corp", "EQ", "US"],
  ["AMZN", "Amazon.com Inc", "EQ", "US"],
  ["GOOGL", "Alphabet Inc", "EQ", "US"],
  ["META", "Meta Platforms", "EQ", "US"],
  ["TSLA", "Tesla Inc", "EQ", "US"],
  ["BRK.B", "Berkshire Hathaway", "EQ", "US"],
  ["PETR4", "Petrobras PN", "EQ", "B3"],
  ["VALE3", "Vale SA", "EQ", "B3"],
  ["SMFT3", "Sentinel Mock Financial", "EQ", "B3"],
  ["SPY", "SPDR S&P 500 ETF", "ETF", "US"],
  ["QQQ", "Invesco QQQ Trust", "ETF", "US"],
  ["SPX", "S&P 500 Index", "IDX", "US"],
  ["EURUSD", "Euro / US Dollar", "CUR", "FX"],
  ["USDBRL", "US Dollar / Brazilian Real", "CUR", "FX"],
  ["CL1", "WTI Crude Oil Future", "FUT", "NYM"],
  ["XAUUSD", "Gold Spot", "CMD", "FX"],
  ["US10Y", "US Treasury 10Y", "BND", "US"],
  ["BTC", "Bitcoin", "CC", "CRYPTO"],
];

const EXCHANGES = ["US", "B3", "LN", "TY", "HK"] as const;
const SYNTH_CLASSES: readonly AssetClass[] = ["EQ", "EQ", "EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "CC"];
const NAME_WORDS = ["Global", "Capital", "Energy", "Systems", "Holdings", "Dynamics", "Partners", "Industries", "Networks", "Resources"];

export const MOCK_SYMBOL_COUNT = 1000;

function buildSymbols(): MockSymbol[] {
  const out: MockSymbol[] = SEED.map(([symbol, name, assetClass, exchange]) => ({
    symbol,
    name,
    assetClass,
    exchange,
    figi: mockFigi(symbol),
  }));
  const seen = new Set(out.map((s) => s.symbol));
  let state = 20260101;
  while (out.length < MOCK_SYMBOL_COUNT) {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    const len = 3 + (state % 3);
    let symbol = "";
    let s = state;
    for (let i = 0; i < len; i += 1) {
      s = (Math.imul(s, 1103515245) + 12345) >>> 0;
      symbol += String.fromCharCode(65 + ((s >>> 16) % 26));
    }
    if (seen.has(symbol)) {
      continue;
    }
    seen.add(symbol);
    out.push({
      symbol,
      name: `${NAME_WORDS[state % NAME_WORDS.length] as string} ${symbol}`,
      assetClass: SYNTH_CLASSES[(state >>> 8) % SYNTH_CLASSES.length] as AssetClass,
      exchange: EXCHANGES[(state >>> 12) % EXCHANGES.length] as string,
      figi: mockFigi(symbol),
    });
  }
  return out;
}

export const MOCK_SYMBOLS: readonly MockSymbol[] = buildSymbols();

const SYMBOL_INDEX = new Map(MOCK_SYMBOLS.map((s) => [s.symbol, s]));

export function lookupSymbol(symbol: string): MockSymbol | undefined {
  return SYMBOL_INDEX.get(symbol.toUpperCase());
}
