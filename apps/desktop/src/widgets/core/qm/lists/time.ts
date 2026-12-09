// QM `Time` column (SPEC-0008 §4.5.1 "`Time` column"). Pure: no DOM (Intl only).
// The pack-local MIC_TZ table is replaced later by sentinel_core::calendar (SPEC-0028 M2).

export const MISSING_TEXT = "—";
export const UTC_TOOLTIP = "UTC";

/** MIC → IANA time zone, exactly the §4.5.1 table. Crypto, FX and unknown MICs use UTC. */
export const MIC_TZ: Readonly<Record<string, string>> = Object.freeze({
  XNYS: "America/New_York",
  XNAS: "America/New_York",
  ARCX: "America/New_York",
  BATS: "America/New_York",
  IEXG: "America/New_York",
  BVMF: "America/Sao_Paulo",
  XLON: "Europe/London",
  XETR: "Europe/Berlin",
  XFRA: "Europe/Berlin",
  XPAR: "Europe/Paris",
  XAMS: "Europe/Amsterdam",
  XTKS: "Asia/Tokyo",
  XHKG: "Asia/Hong_Kong",
});

export interface TimeCell {
  readonly text: string;
  /** "UTC" when the time is shown in UTC (crypto, FX, unknown MIC). */
  readonly tooltip?: string;
}

/** ISO 8601 date-time with an explicit offset; anything else is unparseable (no local-time guess). */
const ISO_RE = /^\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}(?::\d{2}(?:\.\d{1,9})?)?(?:Z|[+-]\d{2}:?\d{2})$/i;

interface LocalParts {
  readonly ymd: string;
  readonly md: string;
  readonly hms: string;
}

const formatters = new Map<string, Intl.DateTimeFormat>();

function formatter(tz: string): Intl.DateTimeFormat {
  let f = formatters.get(tz);
  if (f === undefined) {
    f = new Intl.DateTimeFormat("en-US", {
      timeZone: tz,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
      hourCycle: "h23",
    });
    formatters.set(tz, f);
  }
  return f;
}

function localParts(ms: number, tz: string): LocalParts {
  let y = "";
  let mo = "";
  let d = "";
  let h = "";
  let mi = "";
  let s = "";
  for (const p of formatter(tz).formatToParts(ms)) {
    if (p.type === "year") y = p.value;
    else if (p.type === "month") mo = p.value;
    else if (p.type === "day") d = p.value;
    else if (p.type === "hour") h = p.value === "24" ? "00" : p.value;
    else if (p.type === "minute") mi = p.value;
    else if (p.type === "second") s = p.value;
  }
  return { ymd: `${y}-${mo}-${d}`, md: `${mo}/${d}`, hms: `${h}:${mi}:${s}` };
}

/** Parses an ISO quote time with an explicit offset to epoch ms; null when missing or unparseable. */
export function parseQuoteTime(iso: string | null | undefined): number | null {
  if (typeof iso !== "string") return null;
  const s = iso.trim();
  if (!ISO_RE.test(s)) return null;
  const ms = Date.parse(`${s.slice(0, 10)}T${s.slice(11)}`.toUpperCase().replace(/([+-]\d{2})(\d{2})$/, "$1:$2"));
  return Number.isFinite(ms) ? ms : null;
}

/** The exchange time zone of `mic`, or null (→ UTC) for crypto, FX and unknown MICs. */
export function micTimeZone(mic: string | null | undefined): string | null {
  if (typeof mic !== "string") return null;
  return Object.prototype.hasOwnProperty.call(MIC_TZ, mic) ? (MIC_TZ[mic] ?? null) : null;
}

/**
 * Exchange-local `HH:MM:SS` (24 h) when the quote's exchange-local date equals the exchange-local
 * date of `nowMs` (the demo instant in demo mode), else `MM/DD`; `—` when the time is missing or
 * unparseable (no tooltip). Unknown MICs (crypto, FX) render in UTC with the tooltip "UTC".
 */
export function timeCell(quoteIso: string | null | undefined, mic: string | null | undefined, nowMs: number): TimeCell {
  const ms = parseQuoteTime(quoteIso);
  if (ms === null || !Number.isFinite(nowMs)) return { text: MISSING_TEXT };
  const zone = micTimeZone(mic);
  const tz = zone ?? "UTC";
  const q = localParts(ms, tz);
  const today = localParts(nowMs, tz).ymd;
  const text = q.ymd === today ? q.hms : q.md;
  return zone === null ? { text, tooltip: UTC_TOOLTIP } : { text };
}
