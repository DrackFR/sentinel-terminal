// Deterministic news severity (SPEC-0021 §4.8; no AI in v1). Pure, unit-tested.
//   3 critical:  trading halts, central-bank rate decisions, items the source flags as breaking
//                (category "Breaking" or `severity_hint = 3`), material-fact filings, 8-K items 1.01–2.06 / 5.02
//   2 important: earnings releases, guidance, rating actions, scheduled macro releases
//   1 relevant:  mentions a security of the linked group or watchlist (`figis` ∩ coverage)
//   0 normal
// The source's `severity_hint` is a floor: the level is never lower than the hint.

export type Severity = 0 | 1 | 2 | 3;

export interface SeverityInput {
  readonly headline: string;
  readonly category: string;
  readonly sourceClass: string;
  readonly figis: readonly string[];
  readonly severityHint: number | null;
}

const HALT = /\b(trading halt|halts? trading|trading (is )?(halted|suspended)|circuit breaker|suspens[aã]o de negocia[cç][aã]o)\b/i;
const RATE_SUBJECT = /\b(policy rate|interest rates?|rates?|selic|copom|fomc|fed funds|deposit (facility )?rate|refinancing rate|taxa b[aá]sica|juros)\b/i;
const RATE_ACTION =
  /\b(cuts?|hikes?|raises?|lowers?|holds?|keeps?|leaves?|maintains?|unchanged|decision|decides?|reduz|reduces?|eleva|mant[eé]m|corta)\b/i;
/** Titles a bank uses only for its rate decision (the Fed's "FOMC statement", the ECB's "Monetary policy decisions"). */
const DECISION_TITLE = /\b(FOMC statement|monetary policy decisions?|Copom statement|comunicado do Copom)\b/i;
const MATERIAL_FACT = /\b(material fact|fato relevante)\b/i;
const EIGHT_K_ITEM = /\b8-K\b.*\bitems?\s*(1\.0[1-5]|2\.0[1-6]|5\.02)\b/i;
const EARNINGS = /\b(earnings|quarterly results|(first|second|third|fourth)[- ]quarter results|Q[1-4] results|results above|results below|resultados? (do|trimestr))/i;
const GUIDANCE =
  /\b((raises?|cuts?|lowers?|reaffirms?|withdraws?|issues?|boosts?|trims?)( its)?( full[- ]year| annual| quarterly)? (guidance|outlook|forecast)|guidance (raised|cut|lowered|withdrawn)|profit warning)\b/i;
const RATING = /\b(downgrades?d?|upgrades?d?|rating (action|cut|raised|affirmed|outlook)|credit rating|outlook to (negative|positive|stable))\b/i;
const MACRO_RELEASE =
  /\b(CPI|consumer prices?|inflation|IPCA|GDP|PIB|payrolls?|unemployment|jobless|PMI|retail sales|industrial production|trade balance|producer prices|PPI)\b/i;

function clampHint(hint: number | null): Severity {
  if (hint === null || !Number.isFinite(hint) || hint <= 0) return 0;
  return hint >= 3 ? 3 : (Math.floor(hint) as Severity);
}

/** The deterministic severity of one item; `coverage` is the linked group / watchlist FIGI set. */
export function severityOf(item: SeverityInput, coverage: ReadonlySet<string> = new Set()): Severity {
  const floor = clampHint(item.severityHint);
  const h = item.headline;
  const cb = item.category === "Central banks" || item.sourceClass === "Central bank";
  let level: Severity = 0;
  if (
    item.category === "Breaking" ||
    HALT.test(h) ||
    (cb && ((RATE_SUBJECT.test(h) && RATE_ACTION.test(h)) || DECISION_TITLE.test(h))) ||
    ((item.category === "Filings" || item.sourceClass === "Filing") && MATERIAL_FACT.test(h)) ||
    EIGHT_K_ITEM.test(h)
  ) {
    level = 3;
  } else if (item.category === "Earnings" || EARNINGS.test(h) || GUIDANCE.test(h) || RATING.test(h) || (item.category === "Macro" && MACRO_RELEASE.test(h))) {
    level = 2;
  } else if (item.figis.some((f) => coverage.has(f))) {
    level = 1;
  }
  return level >= floor ? level : floor;
}

/** Category tabs of the intelligence row (SPEC-0021 §4.8), in order; `1`–`9` select the first nine. */
export const NEWS_TABS = ["All", "Breaking", "Macro", "Alerts", "Insider", "Earnings", "Filings", "Central banks", "Crypto"] as const;
export type NewsTab = (typeof NEWS_TABS)[number];

/** Modifiers that preselect a tab (SPEC-0021 §4.8 Modes). */
export function tabForModifier(modifier: string | undefined): NewsTab {
  switch ((modifier ?? "").toUpperCase()) {
    case "CRYPTO":
      return "Crypto";
    case "MACRO":
      return "Macro";
    case "CB":
      return "Central banks";
    case "EARNINGS":
      return "Earnings";
    default:
      return "All";
  }
}

export const NEWS_REGIONS = ["All regions", "Americas", "EMEA", "APAC", "Brazil"] as const;
export type NewsRegionChoice = (typeof NEWS_REGIONS)[number];

/** `HH:MM` (UTC) today, `MM/DD` before today (SPEC-0021 §4.8 Time column). */
export function newsTime(ms: number, nowMs: number): string {
  // Local time: today as HH:MM, any other day as DD/MM (one format per age, owner report).
  const d = new Date(ms);
  const n = new Date(nowMs);
  const pad = (v: number): string => String(v).padStart(2, "0");
  const sameDay = d.getFullYear() === n.getFullYear() && d.getMonth() === n.getMonth() && d.getDate() === n.getDate();
  return sameDay ? `${pad(d.getHours())}:${pad(d.getMinutes())}` : `${pad(d.getDate())}/${pad(d.getMonth() + 1)}`;
}

/** First ticker, `+n` when more (SPEC-0021 §4.8 Ticker column). */
export function tickerCell(tickers: readonly string[]): string {
  if (tickers.length === 0) return "";
  return tickers.length === 1 ? (tickers[0] ?? "") : `${tickers[0] ?? ""} +${tickers.length - 1}`;
}

/** Client-side text search over headline, tickers and source (the host also filters by `query`). */
export function matchesQuery(item: { headline: string; tickers: readonly string[]; source: string }, query: string): boolean {
  const q = query.trim().toLowerCase();
  if (q === "") return true;
  return item.headline.toLowerCase().includes(q) || item.source.toLowerCase().includes(q) || item.tickers.some((t) => t.toLowerCase().includes(q));
}
