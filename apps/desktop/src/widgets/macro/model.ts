// Macro pack model (vertical slice 3, brief §1/§2): the closed catalog, the Arrow reads of `ECO` /
// `ECAL` (every read carries `asOfUtc`, Rule D3), their decoders and the display rules (basis
// glyph, revision marker, periods, source time zones). Pure: no DOM.
import { tableFromIPC, type Table } from "apache-arrow";
import type { AnalyticsArrowQuery, DataHubClient } from "../../registry/contracts";

export type Region = "BR" | "US";
export const REGIONS: readonly Region[] = ["BR", "US"];

/** One closed-catalog series (`macro_catalog`, MacroSeriesDto). */
export interface CatalogSeries {
  readonly seriesId: string;
  readonly region: string;
  readonly label: string;
  readonly unit: string;
  readonly frequency: string;
  readonly source: string;
  readonly transform: string;
  readonly calendarProduct: string | null;
}

export interface FocusIndicator {
  readonly token: string;
  readonly label: string;
  readonly unit: string;
}

export interface MacroCatalog {
  readonly series: readonly CatalogSeries[];
  readonly focusIndicators: readonly FocusIndicator[];
  readonly focusReferenceYears: number;
}

/** The FRED® API terms notice (`fred_alfred` `notice` in the provider policy): shown as a small
 *  footer whenever a FRED row is visible (brief §1). Display only, no export (brief §5). */
export const FRED_NOTICE = "This product uses the FRED® API but is not endorsed or certified by the Federal Reserve Bank of St. Louis.";

/** The source time zone of a region's releases (D3: `Released` reads in the source's zone). */
export const SOURCE_TZ: Readonly<Record<Region, string>> = { BR: "America/Sao_Paulo", US: "America/New_York" };

export function isFredSeries(seriesId: string): boolean {
  return seriesId.startsWith("fred.");
}

/** Reads the closed catalog (a control command: fewer than 50 rows, Rule S3). */
export async function loadCatalog(hub: DataHubClient): Promise<MacroCatalog> {
  const dto = await hub.executeControlCommand<MacroCatalog>("macro_catalog", {});
  if (typeof dto !== "object" || dto === null || !Array.isArray(dto.series)) throw new Error("macro catalog malformed");
  return dto;
}

// ---------------------------------------------------------------- queries (frozen A2 'analytics')

function q(op: string, args: Record<string, unknown>, asOfUtc: string): AnalyticsArrowQuery {
  return { kind: "analytics", op, args, asOfUtc };
}
export const monitorQuery = (region: Region, focus: boolean, asOfUtc: string): AnalyticsArrowQuery => q("macro.monitor", { region, focus }, asOfUtc);
export const vintagesQuery = (seriesId: string, obsFrom: string | null, obsTo: string | null, asOfUtc: string): AnalyticsArrowQuery =>
  q("macro.vintages", { seriesId, obsFrom, obsTo }, asOfUtc);
export const pitQuery = (seriesId: string, startDate: string | null, asOfUtc: string): AnalyticsArrowQuery => q("macro.pit", { seriesId, startDate }, asOfUtc);
export const calendarQuery = (fromUtc: string, toUtc: string, regions: readonly Region[], asOfUtc: string): AnalyticsArrowQuery =>
  q("econ.calendar", { fromUtc, toUtc, regions: [...regions] }, asOfUtc);

// ---------------------------------------------------------------- decoders

function table(buffer: ArrayBuffer): Table | null {
  return buffer.byteLength === 0 ? null : tableFromIPC(new Uint8Array(buffer));
}

/** A column reader: Arrow JS returns dates and timestamps as epoch milliseconds. */
function reader(t: Table) {
  const col = (name: string) => t.getChild(name);
  return {
    str: (name: string, i: number): string | null => {
      const v = col(name)?.get(i) as unknown;
      return typeof v === "string" ? v : null;
    },
    num: (name: string, i: number): number | null => {
      const v = col(name)?.get(i) as unknown;
      if (typeof v === "bigint") return Number(v);
      return typeof v === "number" && Number.isFinite(v) ? v : null;
    },
    bool: (name: string, i: number): boolean => col(name)?.get(i) === true,
    list: (name: string, i: number): string[] => {
      const v = col(name)?.get(i) as { toArray?: () => unknown[] } | null | undefined;
      const arr = v?.toArray?.() ?? [];
      return arr.filter((x): x is string => typeof x === "string");
    },
  };
}

/** One `fetch_macro_monitor_arrow` row (`macro_monitor_arrow_schema`): rank 1 = latest date. */
export interface MonitorRow {
  readonly seriesId: string;
  readonly rank: number;
  /** Observation date, epoch ms (UTC midnight). */
  readonly date: number;
  readonly value: number;
  readonly preliminary: boolean;
  readonly knownAt: number;
  readonly vintageId: string;
  readonly firstKnownAt: number;
  readonly firstVintageId: string;
  readonly revisions: number;
}

export function decodeMonitor(buffer: ArrayBuffer): MonitorRow[] {
  const t = table(buffer);
  if (t === null) return [];
  const r = reader(t);
  const out: MonitorRow[] = [];
  for (let i = 0; i < t.numRows; i++) {
    const date = r.num("observation_date", i);
    const value = r.num("value", i);
    const knownAt = r.num("known_at", i);
    const firstKnownAt = r.num("first_known_at", i);
    const seriesId = r.str("series_id", i);
    if (seriesId === null || date === null || value === null || knownAt === null || firstKnownAt === null) continue;
    out.push({
      seriesId,
      rank: r.num("rank", i) ?? 1,
      date,
      value,
      preliminary: r.bool("is_preliminary", i),
      knownAt,
      vintageId: r.str("vintage_id", i) ?? "",
      firstKnownAt,
      firstVintageId: r.str("first_vintage_id", i) ?? "",
      revisions: r.num("revisions", i) ?? 0,
    });
  }
  return out;
}

/** One stored vintage (`macro_pit_arrow_schema`), for the revisions table and the chart. */
export interface VintageRow {
  readonly date: number;
  readonly knownAt: number;
  readonly value: number;
  readonly preliminary: boolean;
  readonly vintageId: string;
}

export function decodeVintages(buffer: ArrayBuffer): VintageRow[] {
  const t = table(buffer);
  if (t === null) return [];
  const r = reader(t);
  const out: VintageRow[] = [];
  for (let i = 0; i < t.numRows; i++) {
    const date = r.num("observation_date", i);
    const knownAt = r.num("known_at", i);
    const value = r.num("value", i);
    if (date === null || knownAt === null || value === null) continue;
    out.push({ date, knownAt, value, preliminary: r.bool("is_preliminary", i), vintageId: r.str("vintage_id", i) ?? "" });
  }
  return out;
}

/** A point-in-time series as parallel arrays (no per-row objects: SGS daily series run to ~7k rows). */
export interface SeriesPoints {
  readonly dates: number[];
  readonly values: number[];
  readonly knownAt: number[];
  readonly vintageIds: string[];
}

export function decodeSeries(buffer: ArrayBuffer): SeriesPoints {
  const out: SeriesPoints = { dates: [], values: [], knownAt: [], vintageIds: [] };
  const t = table(buffer);
  if (t === null) return out;
  const r = reader(t);
  const rows: [number, number, number, string][] = [];
  for (let i = 0; i < t.numRows; i++) {
    const d = r.num("observation_date", i);
    const v = r.num("value", i);
    const k = r.num("known_at", i);
    if (d === null || v === null || k === null) continue;
    rows.push([d, v, k, r.str("vintage_id", i) ?? ""]);
  }
  rows.sort((a, b) => a[0] - b[0]);
  for (const [d, v, k, id] of rows) {
    out.dates.push(d);
    out.values.push(v);
    out.knownAt.push(k);
    out.vintageIds.push(id);
  }
  return out;
}

/** One `fetch_econ_calendar_arrow` row (SPEC-0031 §4.6.1 columns + `display_state`, `actual`, `actual_series_id`). */
export interface CalendarRow {
  readonly eventId: string;
  readonly region: string;
  readonly authority: string;
  readonly title: string;
  /** `instant` | `minute` | `day` (date only: "TBA"). */
  readonly precision: string;
  readonly scheduledUtc: number;
  readonly localWall: string | null;
  readonly tz: string | null;
  readonly referenceStart: number | null;
  readonly referenceEnd: number | null;
  readonly seriesLinks: readonly string[];
  readonly displayState: string;
  readonly actual: number | null;
  readonly actualKnownAt: number | null;
  /** The exact linked series that produced `actual` when `displayState === "released"`. */
  readonly actualSeriesId: string | null;
  /** When Sentinel first captured this version of the event. */
  readonly knownAt: number;
}

export function decodeCalendar(buffer: ArrayBuffer): CalendarRow[] {
  const t = table(buffer);
  if (t === null) return [];
  const r = reader(t);
  const out: CalendarRow[] = [];
  for (let i = 0; i < t.numRows; i++) {
    const scheduledUtc = r.num("scheduled_utc", i);
    const eventId = r.str("event_id", i);
    if (scheduledUtc === null || eventId === null) continue;
    out.push({
      eventId,
      region: (r.str("region", i) ?? "").toUpperCase(),
      authority: r.str("authority", i) ?? "",
      title: r.str("title", i) ?? "",
      precision: r.str("precision", i) ?? "day",
      scheduledUtc,
      localWall: r.str("local_wall", i),
      tz: r.str("tz", i),
      referenceStart: r.num("reference_start", i),
      referenceEnd: r.num("reference_end", i),
      seriesLinks: r.list("series_links", i),
      displayState: r.str("display_state", i) ?? "due",
      actual: r.num("actual", i),
      actualKnownAt: r.num("actual_known_at", i),
      actualSeriesId: r.str("actual_series_id", i),
      knownAt: r.num("known_at", i) ?? scheduledUtc,
    });
  }
  return out;
}

// ---------------------------------------------------------------- display rules

/** The `known_at` basis encoded in a `vintage_id` (brief §7.5 `-off-` / `-cap-` infix). */
export type Basis = "official" | "capture";

export function basisOf(vintageId: string): Basis {
  return vintageId.includes("-off-") ? "official" : "capture";
}

export const CAPTURE_TIP = "First seen by Sentinel: the source publishes no release time, so this is when Sentinel first captured the value (an upper bound).";
export const OFFICIAL_TIP = "Official release time from the source's calendar.";

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

function zoned(ms: number, tz: string): { y: number; m: number; d: number; hh: string; mm: string } {
  const parts = new Intl.DateTimeFormat("en-US", {
    timeZone: tz,
    year: "numeric",
    month: "numeric",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
  }).formatToParts(new Date(ms));
  const get = (t: string): string => parts.find((p) => p.type === t)?.value ?? "0";
  return { y: Number(get("year")), m: Number(get("month")), d: Number(get("day")), hh: get("hour").padStart(2, "0"), mm: get("minute").padStart(2, "0") };
}

/** `10 Dec 10:41` (same year as `nowMs`) or `10 Dec 2025 10:41`, in `tz`. */
export function fmtInstant(ms: number, tz: string, nowMs: number = Date.now()): string {
  const z = zoned(ms, tz);
  const year = zoned(nowMs, tz).y === z.y ? "" : ` ${z.y}`;
  return `${z.d} ${MONTHS[z.m - 1] ?? ""}${year} ${z.hh}:${z.mm}`;
}

/** The `Released` cell: solid for an official release time, `≤ …` for a capture time. */
export function releasedText(knownAt: number, vintageId: string, tz: string, nowMs?: number): { text: string; basis: Basis; tip: string } {
  const basis = basisOf(vintageId);
  const at = fmtInstant(knownAt, tz, nowMs);
  return basis === "official" ? { text: at, basis, tip: OFFICIAL_TIP } : { text: `≤ ${at}`, basis, tip: CAPTURE_TIP };
}

/** The `Rev` marker: `First print` or `Revised ×n` (the stored count; a same-value re-capture is not a revision). */
export function revMarker(revisions: number): string {
  return revisions > 0 ? `Revised ×${revisions}` : "First print";
}

/** The observation period of a date for a catalog frequency. */
export function fmtPeriod(dateMs: number, frequency: string): string {
  const d = new Date(dateMs);
  const y = d.getUTCFullYear();
  const m = d.getUTCMonth();
  switch (frequency) {
    case "monthly":
      return `${MONTHS[m] ?? ""} ${y}`;
    case "quarterly":
      return `Q${Math.floor(m / 3) + 1} ${y}`;
    case "annual":
      return String(y);
    default:
      return `${d.getUTCDate()} ${MONTHS[m] ?? ""} ${y}`;
  }
}

/** ISO `YYYY-MM-DD` of an epoch-ms UTC date. */
export function isoDate(ms: number): string {
  return new Date(ms).toISOString().slice(0, 10);
}

const nf = (dp: number): Intl.NumberFormat => new Intl.NumberFormat("en-US", { minimumFractionDigits: dp, maximumFractionDigits: dp });

/** Digits for a unit: whole numbers for USD millions, 4 for FX, else 2. */
export function digitsFor(unit: string): number {
  if (/mn|bn/.test(unit)) return 0;
  if (unit === "BRL/USD") return 4;
  return 2;
}

export function fmtValue(v: number | null, unit: string): string {
  if (v === null || !Number.isFinite(v)) return "—";
  const s = nf(digitsFor(unit)).format(Math.abs(v));
  return v < 0 ? `−${s}` : s;
}

export function fmtDelta(v: number | null, unit: string): string {
  if (v === null || !Number.isFinite(v)) return "—";
  const dp = digitsFor(unit);
  const shown = Number(v.toFixed(dp));
  if (shown === 0) return nf(dp).format(0);
  return `${shown > 0 ? "+" : "−"}${nf(dp).format(Math.abs(shown))}`;
}

/** One `ECO` monitor row: the catalog series with its latest and prior observation at as-of. */
export interface MonitorLine {
  readonly series: CatalogSeries;
  readonly latest: MonitorRow | null;
  readonly prior: MonitorRow | null;
}

/** Joins the catalog (display order) with the monitor rows; a series with nothing known yet keeps a line. */
export function monitorLines(series: readonly CatalogSeries[], rows: readonly MonitorRow[]): MonitorLine[] {
  return series.map((s) => {
    const mine = rows.filter((r) => r.seriesId === s.seriesId).sort((a, b) => a.rank - b.rank || b.date - a.date);
    return { series: s, latest: mine[0] ?? null, prior: mine[1] ?? null };
  });
}

/** The chart transform of a catalog series (`level` | `yoy_percent` | `period_change` | `qoq_annualized_percent`). */
export function applyTransform(points: SeriesPoints, transform: string, frequency: string): { dates: number[]; values: number[] } {
  if (transform === "level") return { dates: points.dates, values: points.values };
  const lag = frequency === "quarterly" ? 4 : frequency === "monthly" ? 12 : frequency === "weekly" ? 52 : 1;
  const dates: number[] = [];
  const values: number[] = [];
  for (let i = 0; i < points.values.length; i++) {
    const v = points.values[i] as number;
    let out: number | null = null;
    if (transform === "yoy_percent" && i >= lag) {
      const base = points.values[i - lag] as number;
      if (base !== 0) out = (v / base - 1) * 100;
    } else if (transform === "period_change" && i >= 1) {
      out = v - (points.values[i - 1] as number);
    } else if (transform === "qoq_annualized_percent" && i >= 1) {
      const base = points.values[i - 1] as number;
      if (base > 0 && v > 0) out = ((v / base) ** 4 - 1) * 100;
    }
    if (out !== null && Number.isFinite(out)) {
      dates.push(points.dates[i] as number);
      values.push(out);
    }
  }
  return { dates, values };
}

/** Chart ranges of the detail pane. */
export type ChartRange = "1Y" | "5Y" | "MAX";
export const CHART_RANGES: readonly ChartRange[] = ["1Y", "5Y", "MAX"];

/** First observation date of a range ending at `asOfMs` (null = all history), padded by the transform lag. */
export function rangeStart(range: ChartRange, asOfMs: number, transform: string): string | null {
  if (range === "MAX") return null;
  const years = (range === "1Y" ? 1 : 5) + (transform === "level" ? 0 : 1);
  const d = new Date(asOfMs);
  d.setUTCFullYear(d.getUTCFullYear() - years);
  return isoDate(d.getTime());
}

// ---------------------------------------------------------------- Focus expectations

/** `bcb.focus.anuais.<token>.<YYYY>`. */
export function focusSeriesId(token: string, year: number): string {
  return `bcb.focus.anuais.${token}.${year}`;
}

export interface FocusCell {
  readonly seriesId: string;
  readonly token: string;
  readonly year: number;
  /** Latest median at as-of, and its survey date. */
  readonly latest: number | null;
  readonly surveyDate: number | null;
  /** The median of the latest survey at least 28 days before. */
  readonly fourWeeksAgo: number | null;
  readonly delta: number | null;
}

const FOUR_WEEKS_MS = 28 * 86_400_000;

/** One matrix cell from a series' surveys (observation date = survey date, value = median). */
export function focusCell(token: string, year: number, points: SeriesPoints): FocusCell {
  const seriesId = focusSeriesId(token, year);
  const n = points.dates.length;
  if (n === 0) return { seriesId, token, year, latest: null, surveyDate: null, fourWeeksAgo: null, delta: null };
  const lastDate = points.dates[n - 1] as number;
  const latest = points.values[n - 1] as number;
  let fourWeeksAgo: number | null = null;
  for (let i = n - 1; i >= 0; i--) {
    if ((points.dates[i] as number) <= lastDate - FOUR_WEEKS_MS) {
      fourWeeksAgo = points.values[i] as number;
      break;
    }
  }
  return { seriesId, token, year, latest, surveyDate: lastDate, fourWeeksAgo, delta: fourWeeksAgo === null ? null : latest - fourWeeksAgo };
}

/** Reference years `Y .. Y + n − 1` of the as-of instant (São Paulo calendar year). */
export function focusYears(asOfMs: number, count: number): number[] {
  const y = zoned(asOfMs, SOURCE_TZ.BR).y;
  return Array.from({ length: Math.max(1, count) }, (_, i) => y + i);
}

// ---------------------------------------------------------------- errors

export function errorKind(err: unknown): { kind: string; code: string } {
  if (typeof err !== "object" || err === null) return { kind: "unknown", code: "" };
  const e = err as { kind?: unknown; detail?: { code?: unknown } };
  return { kind: typeof e.kind === "string" ? e.kind : "unknown", code: typeof e.detail?.code === "string" ? e.detail.code : "" };
}

/** `not_ready` while storage opens or before the first sync wrote anything. */
export function isNotReady(err: unknown): boolean {
  return errorKind(err).kind === "not_ready";
}
