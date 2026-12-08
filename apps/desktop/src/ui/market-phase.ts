// Schedule-based market phase (SPEC-0020 §4.12, A1). Pure: no host objects, no logging.
// PersonalBB P-27 (semantics)

export type MarketPhase = "open" | "pre" | "after" | "closed" | "live" | "unknown";

export const MARKET_PHASE_LABEL: Readonly<Record<MarketPhase, string>> = {
  open: "Open",
  pre: "Pre-market",
  after: "After hours",
  closed: "Closed",
  live: "Trades 24/7",
  unknown: "\u2014",
};

export const TWENTY_FOUR_SEVEN_CLASSES: readonly string[] = ["CC", "PERP"];

export interface MarketHours {
  readonly open: boolean;
  readonly reason?: "before" | "after" | "break" | "weekend" | "holiday" | null;
  /** "calendar" is reserved for a future DataHub market-status topic. */
  readonly basis: "schedule" | "calendar";
}

export interface Session {
  readonly label: string;
  /** IANA zone. */
  readonly zone: string;
  /** "HH:MM" local, start inclusive, end exclusive. */
  readonly regular: readonly (readonly [string, string])[];
  readonly pre?: readonly [string, string];
  readonly post?: readonly [string, string];
  /** Citation: publisher, page title, retrieval date. */
  readonly source: string;
}

/** Regular sessions only, Monday to Friday local time; holidays are not known (Q10). */
export const MARKET_SESSIONS: Readonly<Record<string, Session>> = {
  US: {
    label: "New York",
    zone: "America/New_York",
    regular: [["09:30", "16:00"]],
    pre: ["04:00", "09:30"],
    post: ["16:00", "20:00"],
    source: "NYSE, Holidays and Trading Hours (core and extended sessions), retrieved 2026-12-07",
  },
  LN: {
    label: "London",
    zone: "Europe/London",
    regular: [["08:00", "16:30"]],
    source: "London Stock Exchange, Business days and trading hours (SETS continuous trading), retrieved 2026-12-07",
  },
  TY: {
    label: "Tokyo",
    zone: "Asia/Tokyo",
    regular: [
      ["09:00", "11:30"],
      ["12:30", "15:30"],
    ],
    source: "Japan Exchange Group, Trading Hours (TSE cash equities morning and afternoon sessions), retrieved 2026-12-07",
  },
  HK: {
    label: "Hong Kong",
    zone: "Asia/Hong_Kong",
    regular: [
      ["09:30", "12:00"],
      ["13:00", "16:00"],
    ],
    source: "Hong Kong Exchanges and Clearing, Trading Hours (securities market continuous trading), retrieved 2026-12-07",
  },
  B3: {
    label: "S\u00e3o Paulo",
    zone: "America/Sao_Paulo",
    regular: [["10:00", "17:55"]],
    source: "B3, Trading hours for the cash equities market (regular session), retrieved 2026-12-07",
  },
};

const WEEKDAYS: Readonly<Record<string, number>> = { Mon: 1, Tue: 2, Wed: 3, Thu: 4, Fri: 5, Sat: 6, Sun: 0 };
const formatters = new Map<string, Intl.DateTimeFormat>();

function localParts(zone: string, nowMs: number): { day: number; ms: number } {
  let f = formatters.get(zone);
  if (f === undefined) {
    f = new Intl.DateTimeFormat("en-US", {
      timeZone: zone,
      weekday: "short",
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
      hourCycle: "h23",
    });
    formatters.set(zone, f);
  }
  const parts: Record<string, string> = {};
  for (const p of f.formatToParts(new Date(nowMs))) parts[p.type] = p.value;
  const sec = Number(parts["hour"]) * 3600 + Number(parts["minute"]) * 60 + Number(parts["second"]);
  const frac = ((nowMs % 1000) + 1000) % 1000;
  return { day: WEEKDAYS[parts["weekday"] ?? "Mon"] ?? 1, ms: sec * 1000 + frac };
}

const hm = (s: string): number => {
  const [h, m] = s.split(":");
  return (Number(h) * 60 + Number(m)) * 60_000;
};

const inside = (ms: number, r: readonly [string, string] | undefined): boolean => r !== undefined && ms >= hm(r[0]) && ms < hm(r[1]);

export function sessionStateAt(exchange: string, nowMs: number): (MarketHours & { msToChange?: number }) | undefined {
  // Own keys only: a persisted or resolved exchange such as "constructor" is not a session.
  const s = Object.hasOwn(MARKET_SESSIONS, exchange) ? MARKET_SESSIONS[exchange] : undefined;
  if (s === undefined) {
    return undefined;
  }
  const { day, ms } = localParts(s.zone, nowMs);
  if (day === 0 || day === 6) {
    return { open: false, reason: "weekend", basis: "schedule" };
  }
  for (const r of s.regular) {
    if (inside(ms, r)) {
      return { open: true, reason: null, basis: "schedule", msToChange: hm(r[1]) - ms };
    }
  }
  const first = s.regular[0] as readonly [string, string];
  const last = s.regular[s.regular.length - 1] as readonly [string, string];
  if (ms < hm(first[0])) {
    return { open: false, reason: inside(ms, s.pre) ? "before" : null, basis: "schedule" };
  }
  if (ms >= hm(last[1])) {
    return { open: false, reason: inside(ms, s.post) ? "after" : null, basis: "schedule" };
  }
  return { open: false, reason: "break", basis: "schedule" };
}

export function marketPhase(sec: { symbol?: string; assetClass?: string; exchange?: string }, hours: MarketHours | null | undefined): MarketPhase {
  if (sec.symbol === undefined || sec.symbol === "") return "unknown";
  if (sec.assetClass !== undefined && TWENTY_FOUR_SEVEN_CLASSES.includes(sec.assetClass)) return "live";
  if (hours === null || hours === undefined) return "unknown";
  if (hours.open) return "open";
  if (hours.reason === "before") return "pre";
  if (hours.reason === "after") return "after";
  return "closed";
}

/** "5h 15m": ceil to the minute (New-tab market line). */
export function formatMsToChange(ms: number): string {
  const min = Math.ceil(ms / 60_000);
  return `${Math.floor(min / 60)}h ${min % 60}m`;
}
