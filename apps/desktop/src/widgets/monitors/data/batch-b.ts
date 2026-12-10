// Decoders and DEMO fixtures of the CRYP, TOP/N and CENB datasets (SPEC-0021 §4.2, Amendment A4).
// The host serves them through `fetch_dataset_arrow` (C1): `crypto.snapshot`, `crypto.session_ref`,
// `crypto.bars`, `news.backlog` (C6), `news.sources`, `cb.metrics`, `cb.decisions`, `cb.calendar`,
// `cb.forecasts`. Nulls stay nulls; malformed rows are dropped.
import { decodeTable, encodeTable, num, str, type Row } from "./arrow";
import { gaussian, mulberry32, seedFor } from "./rng";
import { CRYP_DEFAULT, CRYP_INSTRUMENTS } from "./universes/cryp";

export const DS_CRYPTO_SNAPSHOT = "crypto.snapshot";
export const DS_CRYPTO_BARS = "crypto.bars";
export const DS_NEWS_BACKLOG = "news.backlog";
export const DS_NEWS_SOURCES = "news.sources";
/** `N`: stories about one security (SPEC-0021 A6), keyed by the host symbol; the C6 schema of `news.backlog`. */
export const DS_NEWS_SECURITY = "news.security";
export const DS_CB_METRICS = "cb.metrics";
export const DS_CB_DECISIONS = "cb.decisions";
export const DS_CB_CALENDAR = "cb.calendar";
export const DS_CB_FORECASTS = "cb.forecasts";

export const CB_BANKS = ["BCB", "FED", "ECB"] as const;
export type CbBank = (typeof CB_BANKS)[number];

export type RowState = "live" | "eod" | "pending" | "unavailable";
const STATES: ReadonlySet<string> = new Set(["live", "eod", "pending", "unavailable"]);


// ---- crypto ------------------------------------------------------------------------------------------------

export interface CryptoRow {
  readonly instrument: string;
  readonly kind: "coin" | "perp";
  readonly state: RowState;
  readonly reason: string | null;
  readonly last: number | null;
  readonly lastMs: number | null;
  readonly indexPrice: number | null;
  readonly markPrice: number | null;
  readonly fundingRate: number | null;
  readonly fundingIntervalH: number | null;
  readonly funding8h: number | null;
  readonly fundingApr: number | null;
  readonly oiBase: number | null;
  readonly oiUsd: number | null;
  readonly openUtc: number | null;
  readonly prevClose: number | null;
  readonly hi24h: number | null;
  readonly lo24h: number | null;
  readonly close24hAgo: number | null;
  readonly knownAtMs: number | null;
}

export interface CryptoSnapshot {
  readonly rows: readonly CryptoRow[];
  readonly refreshing: boolean;
}

export function decodeCryptoSnapshot(buffer: ArrayBuffer): CryptoSnapshot {
  const { rows } = decodeTable(buffer);
  const out: CryptoRow[] = [];
  for (const r of rows) {
    const instrument = str(r["instrument"]);
    const state = str(r["state"]);
    const kind = str(r["kind"]);
    if (instrument === null || state === null || !STATES.has(state) || (kind !== "coin" && kind !== "perp")) continue;
    out.push({
      instrument,
      kind,
      state: state as RowState,
      reason: str(r["reason"]),
      last: num(r["last"]),
      lastMs: num(r["last_ns"]),
      indexPrice: num(r["index_price"]),
      markPrice: num(r["mark_price"]),
      fundingRate: num(r["funding_rate"]),
      fundingIntervalH: num(r["funding_interval_h"]),
      funding8h: num(r["funding_8h"]),
      fundingApr: num(r["funding_apr"]),
      oiBase: num(r["open_interest_base"]),
      oiUsd: num(r["open_interest_usd"]),
      openUtc: num(r["open_utc"]),
      prevClose: num(r["prev_close"]),
      hi24h: num(r["hi_24h"]),
      lo24h: num(r["lo_24h"]),
      close24hAgo: num(r["close_24h_ago"]),
      knownAtMs: num(r["known_at_ns"]),
    });
  }
  return { rows: out, refreshing: rows.some((r) => r["refreshing"] === true) };
}

export interface Series {
  readonly ms: number[];
  readonly close: number[];
}

/** `crypto.bars` (frozen columns `instrument`, `ts_ns`, `close`) per instrument, oldest first. */
export function decodeCryptoBars(buffer: ArrayBuffer): Map<string, Series> {
  const { rows } = decodeTable(buffer);
  const out = new Map<string, Series>();
  for (const r of rows) {
    const id = str(r["instrument"]);
    const ns = num(r["ts_ns"]);
    const close = num(r["close"]);
    if (id === null || ns === null || close === null) continue;
    let s = out.get(id);
    if (s === undefined) {
      s = { ms: [], close: [] };
      out.set(id, s);
    }
    s.ms.push(ns / 1e6);
    s.close.push(close);
  }
  for (const s of out.values()) {
    const order = s.ms.map((_, i) => i).sort((a, b) => (s.ms[a] ?? 0) - (s.ms[b] ?? 0));
    const ms = order.map((i) => s.ms[i] ?? 0);
    const close = order.map((i) => s.close[i] ?? 0);
    s.ms.splice(0, s.ms.length, ...ms);
    s.close.splice(0, s.close.length, ...close);
  }
  return out;
}

// ---- news --------------------------------------------------------------------------------------------------

export interface NewsRow {
  readonly id: string;
  readonly publishedMs: number;
  readonly receivedMs: number;
  readonly source: string;
  readonly sourceClass: string;
  readonly headline: string;
  readonly summary: string | null;
  readonly url: string | null;
  readonly tickers: readonly string[];
  readonly figis: readonly string[];
  readonly category: string;
  readonly region: string | null;
  readonly sector: string | null;
  readonly severityHint: number | null;
  readonly provider: string;
  readonly exportClass: string;
  readonly attribution: string | null;
}

const list = (v: string | null): string[] => (v === null || v === "" ? [] : v.split(",").filter((x) => x !== ""));

export function decodeNewsBacklog(buffer: ArrayBuffer): NewsRow[] {
  const { rows } = decodeTable(buffer);
  const out: NewsRow[] = [];
  for (const r of rows) {
    const id = str(r["id"]);
    const headline = str(r["headline"]);
    const published = num(r["published_ns"]);
    if (id === null || headline === null || published === null) continue;
    out.push({
      id,
      publishedMs: published / 1e6,
      receivedMs: (num(r["received_ns"]) ?? published) / 1e6,
      source: str(r["source"]) ?? "",
      sourceClass: str(r["source_class"]) ?? "",
      headline,
      summary: str(r["summary"]),
      url: str(r["url"]),
      tickers: list(str(r["tickers"])),
      figis: list(str(r["figis"])),
      category: str(r["category"]) ?? "General",
      region: str(r["region"]),
      sector: str(r["sector"]),
      severityHint: num(r["severity_hint"]),
      provider: str(r["provider"]) ?? "",
      exportClass: str(r["export_class"]) ?? "",
      attribution: str(r["attribution"]),
    });
  }
  return out;
}

export interface NewsSourceRow {
  readonly provider: string;
  readonly channel: string;
  readonly state: "ok" | "pending" | "failing" | "off";
  readonly reason: string | null;
  readonly personalUse: boolean;
  readonly lastOkMs: number | null;
  readonly items: number;
}

export function decodeNewsSources(buffer: ArrayBuffer): { rows: NewsSourceRow[]; refreshing: boolean } {
  const { rows } = decodeTable(buffer);
  const out: NewsSourceRow[] = [];
  for (const r of rows) {
    const provider = str(r["provider"]);
    const state = str(r["state"]);
    if (provider === null || (state !== "ok" && state !== "pending" && state !== "failing" && state !== "off")) continue;
    out.push({
      provider,
      channel: str(r["channel"]) ?? "",
      state,
      reason: str(r["reason"]),
      personalUse: r["personal_use"] === true,
      lastOkMs: num(r["last_ok_ns"]),
      items: num(r["items"]) ?? 0,
    });
  }
  return { rows: out, refreshing: rows.some((r) => r["refreshing"] === true) };
}

// ---- central banks -----------------------------------------------------------------------------------------

export interface CbMetric {
  readonly key: string;
  readonly label: string;
  readonly value: number | null;
  readonly unit: string;
  readonly date: string | null;
  readonly source: string | null;
  readonly reason: string | null;
  readonly knownAtMs: number | null;
}

export function decodeCbMetrics(buffer: ArrayBuffer): { metrics: CbMetric[]; instrument: string | null; refreshing: boolean } {
  const { rows } = decodeTable(buffer);
  const metrics: CbMetric[] = [];
  for (const r of rows) {
    const key = str(r["key"]);
    if (key === null) continue;
    metrics.push({
      key,
      label: str(r["label"]) ?? key,
      value: num(r["value"]),
      unit: str(r["unit"]) ?? "",
      date: str(r["date"]),
      source: str(r["source"]),
      reason: str(r["reason"]),
      knownAtMs: num(r["known_at_ns"]), // Timestamp columns decode to epoch ms
    });
  }
  const first: Row | undefined = rows[0];
  return { metrics, instrument: first === undefined ? null : str(first["instrument"]), refreshing: rows.some((r) => r["refreshing"] === true) };
}

export interface CbDecision {
  readonly date: string;
  readonly rate: number;
  readonly changeBp: number;
  readonly lower: number | null;
  readonly upper: number | null;
  readonly deposit: number | null;
  readonly lending: number | null;
  readonly vote: string | null;
}

export function decodeCbDecisions(buffer: ArrayBuffer): CbDecision[] {
  const out: CbDecision[] = [];
  for (const r of decodeTable(buffer).rows) {
    const date = str(r["decision_date"]);
    const rate = num(r["rate"]);
    const changeBp = num(r["change_bp"]);
    if (date === null || rate === null || changeBp === null) continue;
    out.push({ date, rate, changeBp, lower: num(r["lower"]), upper: num(r["upper"]), deposit: num(r["deposit"]), lending: num(r["lending"]), vote: str(r["vote"]) });
  }
  return out;
}

export interface CbEvent {
  readonly atMs: number;
  readonly iso: string;
  readonly kind: string;
  readonly title: string;
  readonly status: string;
}

export function decodeCbCalendar(buffer: ArrayBuffer): CbEvent[] {
  const out: CbEvent[] = [];
  for (const r of decodeTable(buffer).rows) {
    const iso = str(r["event_ts_utc"]);
    const at = iso === null ? NaN : Date.parse(iso);
    if (iso === null || !Number.isFinite(at)) continue;
    out.push({ atMs: at, iso, kind: str(r["kind"]) ?? "", title: str(r["title"]) ?? "", status: str(r["status"]) ?? "" });
  }
  return out;
}

export interface CbForecast {
  readonly row: string;
  readonly year: number;
  readonly value: number | null;
  readonly projection: boolean;
  readonly source: string | null;
}

export function decodeCbForecasts(buffer: ArrayBuffer): CbForecast[] {
  const out: CbForecast[] = [];
  for (const r of decodeTable(buffer).rows) {
    const row = str(r["row"]);
    const year = num(r["year"]);
    if (row === null || year === null) continue;
    out.push({ row, year, value: num(r["value"]), projection: r["projection"] === true, source: str(r["source"]) });
  }
  return out;
}

// ---- DEMO fixtures (SPEC-0021 §4.2: deterministic, badged "Demo data") --------------------------------------

/** The DEMO clock of these fixtures (SPEC-0020 §4.14). */
const DEMO_MS = Date.parse("2026-12-07T15:45:01Z");
const DAY = 86_400_000;
const Q = 15 * 60_000;
const todayMs = DEMO_MS - (DEMO_MS % DAY);

function demoCoinPath(id: string, level: number): { daily: number[]; intra: number[]; open: number; prev: number } {
  const rand = mulberry32(seedFor(DS_CRYPTO_SNAPSHOT, `${CRYP_DEFAULT}|${id}`));
  const days = Math.round((todayMs - Date.parse("2025-12-31T00:00:00Z")) / DAY);
  // Walk backwards from the demo level so the series ends on it.
  const back: number[] = [level];
  for (let i = 0; i < days + 1; i++) back.push((back[back.length - 1] ?? level) / (1 + 0.025 * gaussian(rand)));
  const daily = back.slice(1).reverse();
  const prev = daily[daily.length - 1] ?? level;
  const nIntra = Math.floor((DEMO_MS - (todayMs - DAY)) / Q);
  const intra: number[] = [];
  let v = (daily[daily.length - 2] ?? prev) * 1;
  for (let i = 0; i < nIntra; i++) {
    v *= 1 + 0.003 * gaussian(rand);
    intra.push(v);
  }
  const drift = level - (intra[intra.length - 1] ?? level);
  const fixed = intra.map((x, i) => x + (drift * (i + 1)) / Math.max(1, nIntra));
  return { daily, intra: fixed, open: prev, prev };
}

function demoCryptoSnapshot(): ArrayBuffer {
  const rows = CRYP_INSTRUMENTS.map((ins) => {
    const p = demoCoinPath(ins.id, ins.demoLevel);
    const perp = ins.section === "futures";
    const rand = mulberry32(seedFor(DS_CRYPTO_SNAPSHOT, `funding|${ins.id}`));
    const funding = perp ? 0.0001 * (0.5 + rand()) : null;
    const hours = ins.id.startsWith("hyperliquid:") ? 1 : 8;
    const day = p.intra.slice(-96);
    return {
      id: ins.id,
      kind: perp ? "perp" : "coin",
      last: ins.demoLevel,
      index: perp ? ins.demoLevel * 0.9996 : ins.demoLevel,
      mark: perp ? ins.demoLevel : null,
      funding,
      hours: perp ? hours : null,
      f8: funding === null ? null : (funding * 8) / hours,
      apr: funding === null ? null : (funding * 24 * 365) / hours,
      oiBase: perp ? Math.round(1_000_000_000 / ins.demoLevel) : null,
      open: p.open,
      prev: p.prev,
      hi: Math.max(...day, ins.demoLevel),
      lo: Math.min(...day, ins.demoLevel),
      ago: day[0] ?? p.prev,
    };
  });
  const col = <T>(f: (r: (typeof rows)[number]) => T): T[] => rows.map(f);
  return encodeTable([
    { name: "instrument", type: "utf8", values: col((r) => r.id) },
    { name: "kind", type: "utf8", values: col((r) => r.kind) },
    { name: "state", type: "utf8", values: col(() => "live") },
    { name: "reason", type: "utf8", values: col(() => null) },
    { name: "last", type: "f64", values: col((r) => r.last) },
    { name: "last_ns", type: "ts_ns", values: col(() => DEMO_MS) },
    { name: "index_price", type: "f64", values: col((r) => r.index) },
    { name: "mark_price", type: "f64", values: col((r) => r.mark) },
    { name: "funding_rate", type: "f64", values: col((r) => r.funding) },
    { name: "funding_interval_h", type: "f64", values: col((r) => r.hours) },
    { name: "funding_8h", type: "f64", values: col((r) => r.f8) },
    { name: "funding_apr", type: "f64", values: col((r) => r.apr) },
    { name: "open_interest_base", type: "f64", values: col((r) => r.oiBase) },
    { name: "open_interest_usd", type: "f64", values: col((r) => (r.oiBase === null ? null : r.oiBase * r.last)) },
    { name: "open_utc", type: "f64", values: col((r) => r.open) },
    { name: "prev_close", type: "f64", values: col((r) => r.prev) },
    { name: "hi_24h", type: "f64", values: col((r) => r.hi) },
    { name: "lo_24h", type: "f64", values: col((r) => r.lo) },
    { name: "close_24h_ago", type: "f64", values: col((r) => r.ago) },
    { name: "known_at_ns", type: "ts_ns", values: col(() => DEMO_MS) },
    { name: "refreshing", type: "bool", values: col(() => false) },
  ]);
}

function demoCryptoBars(interval: string | undefined): ArrayBuffer {
  const instrument: string[] = [];
  const ts: number[] = [];
  const close: number[] = [];
  for (const ins of CRYP_INSTRUMENTS) {
    const p = demoCoinPath(ins.id, ins.demoLevel);
    if (interval === "1d") {
      p.daily.forEach((c, i) => {
        instrument.push(ins.id);
        ts.push((todayMs - (p.daily.length - i) * DAY) * 1e6);
        close.push(c);
      });
    } else {
      const start = todayMs - DAY;
      p.intra.forEach((c, i) => {
        instrument.push(ins.id);
        ts.push((start + i * Q) * 1e6);
        close.push(c);
      });
    }
  }
  return encodeTable([
    { name: "instrument", type: "utf8", values: instrument },
    { name: "ts_ns", type: "i64", values: ts },
    { name: "close", type: "f64", values: close },
  ]);
}

const DEMO_HEADLINES: readonly (readonly [string, string, string, string | null, string])[] = [
  ["Central bank holds policy rate, signals data dependence", "Central banks", "Central bank", "Americas", "Demo Central Bank"],
  ["Central bank cuts deposit rate by 25 basis points", "Central banks", "Central bank", "EMEA", "Demo Central Bank"],
  ["Monetary policy committee minutes published", "Central banks", "Central bank", "Brazil", "Demo Central Bank"],
  ["Consumer prices rise 0.3% in November", "Macro", "Wire", "Americas", "Demo Wire"],
  ["GDP grows 0.4% in the third quarter", "Macro", "Wire", "EMEA", "Demo Wire"],
  ["Bitcoin perpetual funding turns positive", "Crypto", "Wire", null, "Demo Wire"],
  ["Large exchange lists new perpetual contracts", "Crypto", "PR", null, "Demo Wire"],
  ["Stablecoin supply reaches new high", "Crypto", "Wire", null, "Demo Wire"],
  ["Company reports quarterly results above guidance", "Earnings", "PR", "Americas", "Demo PR"],
  ["Trading halt pending news in a demo security", "Alerts", "Filing", "Americas", "Demo Exchange"],
  ["Issuer files material fact on asset sale", "Filings", "Filing", "Brazil", "Demo Filings"],
  ["Director reports share purchase", "Insider", "Filing", "Americas", "Demo Filings"],
];

function demoNewsBacklog(channel: string): ArrayBuffer {
  const rows = DEMO_HEADLINES.map(([headline, category, sourceClass, region, source], i) => ({
    id: `demo-${i}`,
    at: DEMO_MS - (i * 47 + 3) * 60_000,
    headline,
    category,
    sourceClass,
    region,
    source,
  })).filter((r) => (channel === "crypto" ? r.category === "Crypto" : channel.startsWith("cb.") ? r.category === "Central banks" : true));
  const col = <T>(f: (r: (typeof rows)[number]) => T): T[] => rows.map(f);
  return encodeTable([
    { name: "id", type: "utf8", values: col((r) => r.id) },
    { name: "published_ns", type: "i64", values: col((r) => r.at * 1e6) },
    { name: "received_ns", type: "i64", values: col((r) => r.at * 1e6) },
    { name: "source", type: "utf8", values: col((r) => r.source) },
    { name: "source_class", type: "utf8", values: col((r) => r.sourceClass) },
    { name: "headline", type: "utf8", values: col((r) => r.headline) },
    { name: "summary", type: "utf8", values: col(() => "Synthetic demo item; not real news.") },
    { name: "url", type: "utf8", values: col(() => null) },
    { name: "tickers", type: "utf8", values: col(() => "") },
    { name: "figis", type: "utf8", values: col(() => "") },
    { name: "category", type: "utf8", values: col((r) => r.category) },
    { name: "region", type: "utf8", values: col((r) => r.region) },
    { name: "sector", type: "utf8", values: col(() => null) },
    { name: "lang", type: "utf8", values: col(() => "en") },
    { name: "severity_hint", type: "u32", values: col(() => null) },
    { name: "provider", type: "utf8", values: col(() => "demo") },
    { name: "version", type: "u32", values: col(() => 1) },
    { name: "published_basis", type: "utf8", values: col(() => "source") },
    { name: "export_class", type: "utf8", values: col(() => "demo") },
    { name: "attribution", type: "utf8", values: col(() => null) },
  ]);
}

function demoNewsSources(): ArrayBuffer {
  return encodeTable([
    { name: "provider", type: "utf8", values: ["demo"] },
    { name: "channel", type: "utf8", values: ["general"] },
    { name: "state", type: "utf8", values: ["ok"] },
    { name: "reason", type: "utf8", values: [null] },
    { name: "personal_use", type: "bool", values: [false] },
    { name: "last_ok_ns", type: "ts_ns", values: [DEMO_MS] },
    { name: "items", type: "u32", values: [DEMO_HEADLINES.length] },
    { name: "refreshing", type: "bool", values: [false] },
  ]);
}

const DEMO_CB: Record<CbBank, { instrument: string; rate: number; step: number; cpi: number; fx: number | null }> = {
  BCB: { instrument: "Selic target", rate: 14.25, step: -0.25, cpi: 4.1, fx: 5.31 },
  FED: { instrument: "Fed funds target range", rate: 3.5, step: -0.25, cpi: 2.9, fx: null },
  ECB: { instrument: "Deposit facility rate", rate: 1.75, step: -0.25, cpi: 2.1, fx: null },
};

function demoCbMetrics(bank: CbBank): ArrayBuffer {
  const b = DEMO_CB[bank];
  const rows: [string, string, number | null, string][] = [
    ["policy_rate", b.instrument, b.rate, "%"],
    ["effective_rate", "Effective overnight rate", b.rate - 0.1, "%"],
    ["cpi_yoy", "CPI 12-month", b.cpi, "% y/y"],
    ["balance_sheet", "Balance sheet total", bank === "BCB" ? null : 6_400, bank === "ECB" ? "EUR bn" : "USD bn"],
    ["reserves", "International reserves", bank === "BCB" ? 352 : null, "USD bn"],
    ["fx_ref", "FX reference rate", b.fx, "BRL"],
    ["exp_cpi", "Inflation expectation next year", b.cpi - 0.3, "%"],
    ["exp_policy", "Policy rate expectation end of next year", b.rate - 1, "%"],
  ];
  return encodeTable([
    { name: "key", type: "utf8", values: rows.map((r) => r[0]) },
    { name: "label", type: "utf8", values: rows.map((r) => r[1]) },
    { name: "value", type: "f64", values: rows.map((r) => r[2]) },
    { name: "unit", type: "utf8", values: rows.map((r) => r[3]) },
    { name: "date", type: "utf8", values: rows.map(() => "2026-12-04") },
    { name: "source", type: "utf8", values: rows.map(() => "demo") },
    { name: "reason", type: "utf8", values: rows.map((r) => (r[2] === null ? "NO_SOURCE" : null)) },
    { name: "known_at_ns", type: "ts_ns", values: rows.map(() => DEMO_MS) },
    { name: "instrument", type: "utf8", values: rows.map(() => b.instrument) },
    { name: "refreshing", type: "bool", values: rows.map(() => false) },
  ]);
}

function demoCbDecisions(bank: CbBank): ArrayBuffer {
  const b = DEMO_CB[bank];
  const dates = ["2026-10-29", "2026-09-17", "2026-07-30", "2026-06-18", "2026-05-06", "2026-03-19"];
  const rates = dates.map((_, i) => b.rate - b.step * Math.floor(i / 2));
  return encodeTable([
    { name: "decision_date", type: "utf8", values: dates },
    { name: "rate", type: "f64", values: rates },
    { name: "change_bp", type: "f64", values: rates.map((r, i) => (i % 2 === 0 ? b.step * 100 : 0) + 0 * r) },
    { name: "lower", type: "f64", values: rates.map((r) => (bank === "FED" ? r - 0.25 : null)) },
    { name: "upper", type: "f64", values: rates.map((r) => (bank === "FED" ? r : null)) },
    { name: "deposit", type: "f64", values: rates.map((r) => (bank === "BCB" ? null : r)) },
    { name: "lending", type: "f64", values: rates.map((r) => (bank === "ECB" ? r + 0.4 : null)) },
    { name: "vote", type: "utf8", values: dates.map(() => null) },
  ]);
}

function demoCbCalendar(): ArrayBuffer {
  const at = [DEMO_MS + 2 * DAY, DEMO_MS + 44 * DAY, DEMO_MS + 100 * DAY, DEMO_MS - 40 * DAY];
  return encodeTable([
    { name: "event_ts_utc", type: "utf8", values: at.map((t) => new Date(t - (t % 60_000)).toISOString().replace(".000Z", "Z")) },
    { name: "kind", type: "utf8", values: at.map(() => "decision") },
    { name: "title", type: "utf8", values: at.map(() => "Policy decision") },
    { name: "status", type: "utf8", values: at.map((t) => (t <= DEMO_MS ? "done" : "scheduled")) },
  ]);
}

function demoCbForecasts(bank: CbBank): ArrayBuffer {
  const b = DEMO_CB[bank];
  const rows: [string, number, number, boolean][] = [];
  for (let y = 2022; y <= 2028; y++) {
    const proj = y >= 2026;
    rows.push(["gdp", y, 1.5 + ((y * 7) % 10) / 10, proj], ["cpi", y, b.cpi + ((y * 3) % 7) / 10 - 0.3, proj]);
    rows.push(["unemployment", y, 4 + ((y * 5) % 9) / 10, proj], ["policy_rate", y, b.rate + (2026 - y) * 0.5, proj]);
  }
  return encodeTable([
    { name: "row", type: "utf8", values: rows.map((r) => r[0]) },
    { name: "year", type: "i64", values: rows.map((r) => r[1]) },
    { name: "value", type: "f64", values: rows.map((r) => Math.round(r[2] * 100) / 100) },
    { name: "projection", type: "bool", values: rows.map((r) => r[3]) },
    { name: "source", type: "utf8", values: rows.map(() => "demo") },
  ]);
}

/** The batch-B fixture for a dataset query, or null when there is none. */
export function demoDatasetB(dataset: string, key: string, params: Readonly<Record<string, string>> = {}): ArrayBuffer | null {
  if (dataset === DS_CRYPTO_SNAPSHOT && key === CRYP_DEFAULT) return demoCryptoSnapshot();
  if (dataset === DS_CRYPTO_BARS && key === CRYP_DEFAULT) return demoCryptoBars(params["interval"]);
  if (dataset === DS_NEWS_BACKLOG) return demoNewsBacklog(key);
  if (dataset === DS_NEWS_SOURCES) return demoNewsSources();
  const bank = CB_BANKS.find((b) => b === key);
  if (bank === undefined) return null;
  if (dataset === DS_CB_METRICS) return demoCbMetrics(bank);
  if (dataset === DS_CB_DECISIONS) return demoCbDecisions(bank);
  if (dataset === DS_CB_CALENDAR) return demoCbCalendar();
  if (dataset === DS_CB_FORECASTS) return demoCbForecasts(bank);
  return null;
}

/**
 * `news.security` (SPEC-0021 A6): C6 rows plus the single source's state in the schema metadata
 * `sentinel.status` (`state` ok | pending | failing | off, `reason`, `source`, `personal_use`, `known_at_ms`).
 */
export function decodeNewsSecurity(buffer: ArrayBuffer): { rows: NewsRow[]; source: NewsSourceRow | null; refreshing: boolean } {
  const rows = decodeNewsBacklog(buffer);
  const { metadata } = decodeTable(buffer);
  let j: Record<string, unknown> = {};
  try {
    const parsed: unknown = JSON.parse(metadata.get("sentinel.status") ?? "{}");
    if (typeof parsed === "object" && parsed !== null) j = parsed as Record<string, unknown>;
  } catch {
    j = {};
  }
  const state = j["state"];
  const provider = typeof j["source"] === "string" ? j["source"] : null;
  const source: NewsSourceRow | null =
    provider !== null && (state === "ok" || state === "pending" || state === "failing" || state === "off")
      ? {
          provider,
          channel: "security",
          state,
          reason: typeof j["reason"] === "string" ? j["reason"] : null,
          personalUse: j["personal_use"] === true,
          lastOkMs: typeof j["known_at_ms"] === "number" ? j["known_at_ms"] : null,
          items: rows.length,
        }
      : null;
  return { rows, source, refreshing: j["refreshing"] === true };
}
