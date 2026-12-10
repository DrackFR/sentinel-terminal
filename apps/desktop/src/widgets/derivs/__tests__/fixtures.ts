// Synthetic Arrow buffers shaped like the desktop bridge's `opt.*`, `fx.snapshot`, `perp.*` and `allq.quotes`
// batches (apps/desktop/src-tauri/src/commands/derivs.rs). Made-up numbers, no vendor payloads.
import { encodeTable } from "../../monitors/data/arrow";

export const NOW_MS = Date.UTC(2026, 11, 9, 15, 0, 0);
// Yahoo stamps expiries at 00:00 UTC of the expiry date.
export const EXPIRY_S = Date.UTC(2027, 0, 15) / 1000;
export const EXPIRY2_S = Date.UTC(2027, 1, 19) / 1000;

const status = (s: Record<string, unknown>): Record<string, string> => ({ "sentinel.status": JSON.stringify(s) });

export function chainBuffer(over: Partial<{ reason: string | null; state: string; empty: boolean; symbol: string }> = {}): ArrayBuffer {
  const empty = over.empty === true;
  const strikes = empty ? [] : [90, 90, 100, 100, 110, 110];
  const sides = empty ? [] : ["call", "put", "call", "put", "call", "put"];
  return encodeTable(
    [
      { name: "contract", type: "utf8", values: strikes.map((k, i) => `XYZ270115${sides[i] === "call" ? "C" : "P"}${String(k * 1000).padStart(8, "0")}`) },
      { name: "side", type: "utf8", values: sides },
      { name: "strike", type: "f64", values: strikes },
      { name: "bid", type: "f64", values: empty ? [] : [11.0, 0.4, 3.9, 3.4, 0.9, 10.6] },
      { name: "ask", type: "f64", values: empty ? [] : [11.4, 0.5, 4.1, 3.6, 1.0, 11.0] },
      { name: "last", type: "f64", values: empty ? [] : [11.2, 0.45, 4.0, 3.5, null, 10.8] },
      { name: "change", type: "f64", values: empty ? [] : [0.3, -0.05, 0.2, -0.1, null, -0.2] },
      { name: "volume", type: "f64", values: empty ? [] : [120, 300, 900, 800, 50, 10] },
      { name: "open_interest", type: "f64", values: empty ? [] : [1000, 2000, 5000, 4000, 700, 90] },
      { name: "iv", type: "f64", values: empty ? [] : [0.3, 0.34, 0.25, 0.26, 0.22, null] },
      { name: "itm", type: "bool", values: empty ? [] : [true, false, false, false, false, true] },
      { name: "last_trade_ms", type: "f64", values: strikes.map(() => NOW_MS - 60_000) },
    ],
    status({
      symbol: over.symbol ?? "XYZ",
      refreshing: false,
      underlying: { price: 101, prev_close: 100, currency: "USD", price_at_ms: NOW_MS, name: "Xyz Corp" },
      expiries: empty ? [] : [EXPIRY_S, EXPIRY2_S],
      expiry: empty ? null : EXPIRY_S,
      state: over.state ?? (empty ? "unavailable" : "live"),
      reason: over.reason ?? null,
      source: empty ? null : "yahoo",
      personal_use: !empty,
      known_at_ms: empty ? null : NOW_MS,
      delay_minutes: empty ? null : 15,
    }),
  );
}

export function overviewBuffer(): ArrayBuffer {
  return encodeTable(
    [
      { name: "expiry_s", type: "f64", values: [EXPIRY_S, EXPIRY_S, EXPIRY_S, EXPIRY2_S, EXPIRY2_S] },
      { name: "strike", type: "f64", values: [110, 90, 100, 90, 100] },
      { name: "call_iv", type: "f64", values: [0.22, 0.3, 0.25, 0.31, 0.27] },
      { name: "put_iv", type: "f64", values: [null, 0.34, 0.26, 0.35, 0.28] },
    ],
    status({
      symbol: "XYZ",
      refreshing: false,
      underlying: { price: 101, prev_close: 100, currency: "USD", name: "Xyz Corp" },
      summaries: [
        { expiry: EXPIRY_S, call_volume: 1070, put_volume: 1110, call_open_interest: 6700, put_open_interest: 6090, atm_iv: 0.255 },
        { expiry: EXPIRY2_S, call_volume: 400, put_volume: 200, call_open_interest: 0, put_open_interest: 100, atm_iv: 0.275 },
      ],
      state: "live",
      reason: null,
      source: "yahoo",
      personal_use: true,
      known_at_ms: NOW_MS,
      delay_minutes: 15,
    }),
  );
}

export function fxBuffer(personal = true): ArrayBuffer {
  const pairs = personal
    ? [
        ["EURUSD", "EUR", "USD", "major", 1.1, "yahoo"],
        ["USDJPY", "USD", "JPY", "major", 150, "yahoo"],
        ["USDBRL", "USD", "BRL", "brl", 5.0, "yahoo"],
        ["GBPBRL", "GBP", "BRL", "brl", null, null],
      ]
    : [
        ["EURUSD", "EUR", "USD", "major", 1.08, "bcb"],
        ["USDJPY", "USD", "JPY", "major", null, null],
        ["USDBRL", "USD", "BRL", "brl", 5.1, "bcb"],
        ["GBPBRL", "GBP", "BRL", "brl", null, null],
      ];
  const col = <T,>(i: number): T[] => pairs.map((p) => p[i] as T);
  const priced = (i: number): boolean => pairs[i]?.[4] !== null;
  return encodeTable(
    [
      { name: "pair", type: "utf8", values: col<string>(0) },
      { name: "base", type: "utf8", values: col<string>(1) },
      { name: "quote", type: "utf8", values: col<string>(2) },
      { name: "group", type: "utf8", values: col<string>(3) },
      { name: "state", type: "utf8", values: pairs.map((p, i) => (!priced(i) ? "unavailable" : p[5] === "bcb" ? "eod" : "live")) },
      { name: "reason", type: "utf8", values: pairs.map((_, i) => (priced(i) ? null : personal ? "NOT_FOUND" : "NO_SOURCE")) },
      { name: "source", type: "utf8", values: col<string | null>(5) },
      { name: "personal_use", type: "bool", values: pairs.map((p) => p[5] === "yahoo") },
      { name: "last", type: "f64", values: col<number | null>(4) },
      { name: "prev_close", type: "f64", values: pairs.map((p) => (p[4] === null ? null : (p[4] as number) * 0.99)) },
      { name: "open", type: "f64", values: pairs.map(() => null) },
      { name: "day_high", type: "f64", values: pairs.map(() => null) },
      { name: "day_low", type: "f64", values: pairs.map(() => null) },
      { name: "year_high", type: "f64", values: pairs.map(() => null) },
      { name: "year_low", type: "f64", values: pairs.map(() => null) },
      { name: "price_at_ms", type: "f64", values: pairs.map(() => NOW_MS) },
      { name: "ref_date", type: "utf8", values: pairs.map((p) => (p[5] === "bcb" ? "2026-12-08" : null)) },
      { name: "known_at_ms", type: "f64", values: pairs.map((_, i) => (priced(i) ? NOW_MS : null)) },
      { name: "delay_minutes", type: "f64", values: pairs.map(() => null) },
    ],
    status({ universe: "FX.DEFAULT", refreshing: false }),
  );
}

const perpStatus = (over: Record<string, unknown> = {}): Record<string, string> =>
  status({
    venue: "hyperliquid",
    coin: "BTC",
    refreshing: false,
    state: "live",
    reason: null,
    mark: 90_000,
    oracle: 90_010,
    mid: 90_001,
    funding_rate: 0.0000125,
    funding_interval_hours: 1,
    funding_8h: 0.0001,
    funding_apr: 0.1095,
    premium: -0.0002,
    open_interest_base: 30_000,
    open_interest_usd: 2.7e9,
    prev_day_px: 88_000,
    day_notional_volume: 3e9,
    known_at_ms: NOW_MS,
    book_at_ms: NOW_MS,
    book_known_at_ms: NOW_MS,
    trades_known_at_ms: NOW_MS,
    funding_known_at_ms: NOW_MS,
    ...over,
  });

export function bookBuffer(over: Record<string, unknown> = {}): ArrayBuffer {
  return encodeTable(
    [
      { name: "side", type: "utf8", values: ["bid", "bid", "ask", "ask", "ask"] },
      { name: "level", type: "f64", values: [1, 2, 1, 2, 3] },
      { name: "px", type: "f64", values: [90_000, 89_999, 90_002, 90_003, 90_005] },
      { name: "sz", type: "f64", values: [1.5, 2, 0.5, 1, 3] },
      { name: "orders", type: "f64", values: [3, 4, 1, 2, 5] },
    ],
    perpStatus(over),
  );
}

export function tradesBuffer(): ArrayBuffer {
  return encodeTable(
    [
      { name: "at_ms", type: "f64", values: [NOW_MS - 2000, NOW_MS - 1000, NOW_MS - 1000] },
      { name: "px", type: "f64", values: [90_000, 90_002, 90_002] },
      { name: "sz", type: "f64", values: [0.1, 0.2, 0.2] },
      { name: "buy", type: "bool", values: [false, true, true] },
    ],
    perpStatus(),
  );
}

export function fundingBuffer(): ArrayBuffer {
  return encodeTable(
    [
      { name: "at_ms", type: "f64", values: [NOW_MS - 7_200_000, NOW_MS - 3_600_000] },
      { name: "rate", type: "f64", values: [0.00001, 0.0000125] },
      { name: "premium", type: "f64", values: [-0.0001, null] },
    ],
    perpStatus(),
  );
}

export function allqBuffer(cls: "crypto" | "equity"): ArrayBuffer {
  const rows =
    cls === "crypto"
      ? [
          ["binance", "BTCUSDT", "spot_index", "USD", 90_000, null, 90_000, null, null, null, "binance", false],
          ["binance", "BTCUSDT", "perp", "USD", 90_050, null, 90_050, 90_000, 0.0001, 5e9, "binance", false],
          ["hyperliquid", "BTC", "perp", "USD", 89_955, 88_000, 89_955, 90_010, 0.0001, 2.7e9, "hyperliquid", false],
        ]
      : [
          ["b3", "PETR4.SA", "primary", "BRL", 40, 39, null, null, null, null, "yahoo", true],
          ["nyse", "PBR-A", "adr", "USD", 16.4, 16.1, null, null, null, null, "yahoo", true],
        ];
  const col = <T,>(i: number): T[] => rows.map((r) => r[i] as T);
  return encodeTable(
    [
      { name: "venue", type: "utf8", values: col<string>(0) },
      { name: "instrument", type: "utf8", values: col<string>(1) },
      { name: "kind", type: "utf8", values: col<string>(2) },
      { name: "currency", type: "utf8", values: col<string>(3) },
      { name: "state", type: "utf8", values: rows.map(() => "live") },
      { name: "reason", type: "utf8", values: rows.map(() => null) },
      { name: "source", type: "utf8", values: col<string>(10) },
      { name: "personal_use", type: "bool", values: col<boolean>(11) },
      { name: "last", type: "f64", values: col<number | null>(4) },
      { name: "prev_close", type: "f64", values: col<number | null>(5) },
      { name: "mark", type: "f64", values: col<number | null>(6) },
      { name: "index_price", type: "f64", values: col<number | null>(7) },
      { name: "funding_8h", type: "f64", values: col<number | null>(8) },
      { name: "open_interest_usd", type: "f64", values: col<number | null>(9) },
      { name: "shares_per_unit", type: "f64", values: cls === "equity" ? [1, 2] : rows.map(() => null) },
      { name: "price_at_ms", type: "f64", values: rows.map(() => NOW_MS) },
      { name: "known_at_ms", type: "f64", values: rows.map(() => NOW_MS) },
      { name: "delay_minutes", type: "f64", values: rows.map(() => null) },
    ],
    status({ symbol: cls === "crypto" ? "BTC" : "PETR4.SA", asset_class: cls, refreshing: false, usd_brl: cls === "equity" ? 5 : null }),
  );
}
