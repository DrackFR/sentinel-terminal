// Datasets of the charts and breadth pack (PersonalBB parity batch J), served by `fetch_dataset_arrow`:
// SEAS / HRH / GV / GG / GR / HMS / CIX / GN from the stored daily bars (Rust kernels in
// `sentinel_core::charts`), BRDTH from the host's `market.breadth`, GMM from the `GMM.DEFAULT` snapshot.
// Pure decoders and one query helper; missing numbers stay null (shown as "—").
import type { DataHubClient } from "../../registry/contracts";
import { decodeTable, num, str, type Row } from "../monitors/data/arrow";

export type Json = Record<string, unknown>;

/** Queries a dataset at "now" (Rule D3: the host withholds values captured after the cutoff). */
export function queryAt(hub: DataHubClient, dataset: string, key: string, nowMs: number, params: Readonly<Record<string, string>> = {}): Promise<ArrayBuffer> {
  return hub.queryArrowBatch({ kind: "dataset", dataset, key, params, asOfUtc: new Date(nowMs).toISOString() });
}

export interface Decoded {
  readonly rows: Row[];
  readonly status: Json;
  readonly personalUse: boolean;
}

export function decode(buffer: ArrayBuffer): Decoded {
  const { rows, metadata } = decodeTable(buffer);
  let status: Json = {};
  try {
    const parsed: unknown = JSON.parse(metadata.get("sentinel.status") ?? "{}");
    if (typeof parsed === "object" && parsed !== null) status = parsed as Json;
  } catch {
    status = {};
  }
  return { rows, status, personalUse: metadata.get("sentinel.use_class") === "personal_use" };
}

export const jNum = (v: unknown): number | null => (typeof v === "number" && Number.isFinite(v) ? v : null);
export const jStr = (v: unknown): string | null => (typeof v === "string" ? v : null);

/** `YYYY-MM-DD` → epoch seconds at UTC midnight (the chart time axis). */
export function dateSec(date: string | null): number | null {
  if (date === null || !/^\d{4}-\d{2}-\d{2}$/.test(date)) return null;
  const ms = Date.parse(`${date}T00:00:00Z`);
  return Number.isFinite(ms) ? ms / 1000 : null;
}

export interface Point {
  readonly time: number;
  readonly value: number;
}

/** A `(date, column)` line of a decoded table, nulls dropped. */
export function line(rows: readonly Row[], column: string, scale = 1): Point[] {
  const out: Point[] = [];
  for (const r of rows) {
    const t = dateSec(str(r["date"]));
    const v = num(r[column]);
    if (t !== null && v !== null) out.push({ time: t, value: v * scale });
  }
  return out;
}

/** The split-like moves the kernels neutralised (status `splits`). */
export function splitsText(status: Json): string | null {
  const splits = Array.isArray(status["splits"]) ? (status["splits"] as Json[]) : [];
  if (splits.length === 0) return null;
  const parts = splits.map((s) => `${jStr(s["date"]) ?? "?"} (×${(jNum(s["ratio"]) ?? 0).toFixed(3)})`);
  return `Split-like moves neutralised: ${parts.join(", ")}`;
}

// ------------------------------------------------------------------------------------------------ SEAS

export interface SeasYear {
  readonly year: number;
  readonly points: { readonly day: number; readonly change: number }[];
}

export function seasYears(rows: readonly Row[]): SeasYear[] {
  const by = new Map<number, { day: number; change: number }[]>();
  for (const r of rows) {
    const y = num(r["year"]);
    const day = num(r["day"]);
    const c = num(r["change"]);
    if (y === null || day === null || c === null) continue;
    const list = by.get(y) ?? [];
    list.push({ day, change: c });
    by.set(y, list);
  }
  return [...by.entries()].sort((a, b) => a[0] - b[0]).map(([year, points]) => ({ year, points }));
}

/** Leap-axis day of year → a fixed 2024 date (seconds), so every year shares one time axis. */
export function axisSec(day: number): number {
  return Date.UTC(2024, 0, 1) / 1000 + (day - 1) * 86_400;
}

export const MONTH_COLUMNS = ["m01", "m02", "m03", "m04", "m05", "m06", "m07", "m08", "m09", "m10", "m11", "m12"] as const;
export const MONTH_NAMES = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] as const;

// ------------------------------------------------------------------------------------------------ HRH

export interface Bin {
  readonly lo: number;
  readonly hi: number;
  readonly count: number;
  readonly normal: number;
}

export function bins(rows: readonly Row[]): Bin[] {
  return rows.flatMap((r) => {
    const lo = num(r["lo"]);
    const hi = num(r["hi"]);
    if (lo === null || hi === null) return [];
    return [{ lo, hi, count: num(r["count"]) ?? 0, normal: num(r["normal"]) ?? 0 }];
  });
}

// ------------------------------------------------------------------------------------------------ BRDTH

export const BREADTH_INDICES = ["IBOV", "SPX", "NDX", "DJI"] as const;

export interface BreadthMember {
  readonly ticker: string;
  readonly name: string | null;
  readonly sector: string | null;
  readonly close: number | null;
  readonly changePct: number | null;
  readonly perf1m: number | null;
  readonly perf3m: number | null;
  readonly vsSma50: number | null;
  readonly vsSma200: number | null;
  readonly high52: boolean;
  readonly low52: boolean;
}

export function breadthMembers(rows: readonly Row[]): BreadthMember[] {
  return rows.map((r) => ({
    ticker: str(r["ticker"]) ?? "?",
    name: str(r["name"]),
    sector: str(r["sector"]),
    close: num(r["close"]),
    changePct: num(r["change_pct"]),
    perf1m: num(r["perf_1m"]),
    perf3m: num(r["perf_3m"]),
    vsSma50: num(r["vs_sma50_pct"]),
    vsSma200: num(r["vs_sma200_pct"]),
    high52: r["high_52w"] === true,
    low52: r["low_52w"] === true,
  }));
}

// ------------------------------------------------------------------------------------------------ GMM

export const GMM_UNIVERSE = "GMM.DEFAULT";
export const GMM_CLASSES: readonly { readonly id: string; readonly label: string }[] = [
  { id: "ix", label: "Indices & macro" },
  { id: "eq", label: "Stocks & themes" },
  { id: "cm", label: "Commodities" },
  { id: "fx", label: "FX & dollar" },
  { id: "rt", label: "Sovereign rates" },
  { id: "cr", label: "Crypto" },
];
export const GMM_NAMES: Readonly<Record<string, string>> = {
  "gmm:ix:SPX": "S&P 500", "gmm:ix:NDX": "Nasdaq 100", "gmm:ix:RUT": "Russell 2000", "gmm:ix:VIX": "VIX",
  "gmm:ix:IBOV": "Ibovespa", "gmm:ix:SX5E": "Euro Stoxx 50", "gmm:ix:N225": "Nikkei 225", "gmm:ix:HSI": "Hang Seng",
  "gmm:eq:SMH": "Semiconductors", "gmm:eq:XLK": "US tech", "gmm:eq:XLE": "US energy", "gmm:eq:XLF": "US financials",
  "gmm:eq:KRE": "Regional banks", "gmm:eq:XBI": "Biotech", "gmm:eq:ITB": "Homebuilders", "gmm:eq:EWZ": "Brazil ETF",
  "gmm:cm:CL": "WTI crude", "gmm:cm:BZ": "Brent", "gmm:cm:NG": "Natural gas", "gmm:cm:GC": "Gold", "gmm:cm:SI": "Silver",
  "gmm:cm:HG": "Copper", "gmm:cm:ZS": "Soybeans", "gmm:cm:KC": "Coffee",
  "gmm:fx:DXY": "Dollar index", "gmm:fx:EURUSD": "EUR/USD", "gmm:fx:USDJPY": "USD/JPY", "gmm:fx:GBPUSD": "GBP/USD",
  "gmm:fx:USDBRL": "USD/BRL", "gmm:fx:USDCNY": "USD/CNY", "gmm:fx:USDMXN": "USD/MXN", "gmm:fx:AUDUSD": "AUD/USD",
  "gmm:rt:US3M": "US 3M bill", "gmm:rt:US5Y": "US 5Y", "gmm:rt:US10Y": "US 10Y", "gmm:rt:US30Y": "US 30Y",
  "gmm:cr:BTC": "Bitcoin", "gmm:cr:ETH": "Ether", "gmm:cr:SOL": "Solana", "gmm:cr:XRP": "XRP", "gmm:cr:BNB": "BNB",
  "gmm:cr:DOGE": "Dogecoin", "gmm:cr:ADA": "Cardano", "gmm:cr:AVAX": "Avalanche",
};

export type GmmPeriod = "1D" | "1M" | "YTD" | "1Y";
export const GMM_PERIODS: readonly GmmPeriod[] = ["1D", "1M", "YTD", "1Y"];

export interface GmmRow {
  readonly id: string;
  readonly cls: string;
  readonly name: string;
  readonly last: number | null;
  /** Percent move, or basis points for a rate. */
  readonly move: number | null;
  readonly unit: "%" | "bp";
  readonly personalUse: boolean;
  readonly state: string;
  readonly reason: string | null;
  readonly knownAtMs: number | null;
}

interface SnapLike {
  readonly instrument: string;
  readonly state: string;
  readonly reason: string | null;
  readonly personalUse: boolean;
  readonly last: number | null;
  readonly prevClose: number | null;
  readonly close1m: number | null;
  readonly ytdBase: number | null;
  readonly close1y: number | null;
  readonly knownAtMs: number | null;
}

/** One GMM tile per snapshot row: the period move (percent; basis points for yields). */
export function gmmRows(rows: readonly SnapLike[], period: GmmPeriod): GmmRow[] {
  return rows
    .filter((r) => r.instrument.startsWith("gmm:"))
    .map((r) => {
      const cls = r.instrument.split(":")[1] ?? "";
      const base = period === "1D" ? r.prevClose : period === "1M" ? r.close1m : period === "YTD" ? r.ytdBase : r.close1y;
      const rate = cls === "rt";
      let move: number | null = null;
      if (r.last !== null && base !== null) {
        if (rate) move = (r.last - base) * 100;
        else if (base !== 0) move = (r.last / base - 1) * 100;
      }
      return {
        id: r.instrument,
        cls,
        name: GMM_NAMES[r.instrument] ?? r.instrument,
        last: r.last,
        move,
        unit: rate ? ("bp" as const) : ("%" as const),
        personalUse: r.personalUse,
        state: r.state,
        reason: r.reason,
        knownAtMs: r.knownAtMs,
      };
    });
}

/** The `n` largest moves up and down of one class. */
export function topMoves(rows: readonly GmmRow[], cls: string, n: number): { up: GmmRow[]; down: GmmRow[] } {
  const ranked = rows.filter((r) => r.cls === cls && r.move !== null).sort((a, b) => (b.move ?? 0) - (a.move ?? 0));
  return {
    up: ranked.filter((r) => (r.move ?? 0) > 0).slice(0, n),
    down: ranked.filter((r) => (r.move ?? 0) < 0).reverse().slice(0, n),
  };
}
