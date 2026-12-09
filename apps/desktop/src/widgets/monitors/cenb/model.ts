// CENB model (SPEC-0021 §4.10, Amendment A4). Pure: no DOM.
import type { CbBank, CbDecision, CbEvent, CbForecast, CbMetric } from "../data/batch-b";

export const BANK_LABEL: Readonly<Record<CbBank, string>> = { BCB: "BCB", FED: "Fed", ECB: "ECB" };
export const BANK_TZ: Readonly<Record<CbBank, string>> = { BCB: "America/Sao_Paulo", FED: "America/New_York", ECB: "Europe/Berlin" };
export const BANK_CURRENCY: Readonly<Record<CbBank, string>> = { BCB: "BRL", FED: "USD", ECB: "EUR" };
export const FORECAST_SOURCE: Readonly<Record<CbBank, string>> = {
  BCB: "BCB Focus survey medians (projections); IBGE / BCB actuals",
  FED: "FOMC SEP medians (projections); BEA / BLS actuals via FRED",
  ECB: "Eurosystem staff projections are not served in v1",
};
export const CPI_NAME: Readonly<Record<CbBank, string>> = { BCB: "IPCA", FED: "PCE", ECB: "HICP" };

/** Which bank a modifier selects (`CENB BCB|FED|ECB`), BCB by default. */
export function bankForModifier(modifier: string | undefined): CbBank {
  const m = (modifier ?? "").toUpperCase();
  return m === "FED" || m === "ECB" ? m : "BCB";
}

export function nextBank(bank: CbBank): CbBank {
  return bank === "BCB" ? "FED" : bank === "FED" ? "ECB" : "BCB";
}

/** Most recent decision (decisions are newest first from the host, but never trust the order). */
export function lastDecision(decisions: readonly CbDecision[]): CbDecision | undefined {
  return [...decisions].sort((a, b) => (a.date < b.date ? 1 : a.date > b.date ? -1 : 0))[0];
}

/** Date the policy rate last changed (the decision date of the newest non-zero change). */
export function sinceDate(decisions: readonly CbDecision[]): string | undefined {
  return [...decisions].sort((a, b) => (a.date < b.date ? 1 : -1)).find((d) => d.changeBp !== 0)?.date;
}

/** The next scheduled decision at or after `nowMs`. */
export function nextDecision(events: readonly CbEvent[], nowMs: number): CbEvent | undefined {
  return events.filter((e) => e.kind === "decision" && e.atMs >= nowMs).sort((a, b) => a.atMs - b.atMs)[0];
}

/** Whole days until `atMs` (calendar days, rounded up; 0 on the day). */
export function daysTo(atMs: number, nowMs: number): number {
  return Math.max(0, Math.ceil((atMs - nowMs) / 86_400_000));
}

/** `YYYY-MM-DD` and `HH:MM TZ` of an instant in the bank's zone. */
export function localDateTime(atMs: number, tz: string): { date: string; time: string } {
  const parts = new Intl.DateTimeFormat("en-CA", {
    timeZone: tz,
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hourCycle: "h23",
    timeZoneName: "short",
  }).formatToParts(new Date(atMs));
  const get = (t: string): string => parts.find((p) => p.type === t)?.value ?? "";
  return { date: `${get("year")}-${get("month")}-${get("day")}`, time: `${get("hour")}:${get("minute")} ${get("timeZoneName")}` };
}

export function metric(metrics: readonly CbMetric[], key: string): CbMetric | undefined {
  return metrics.find((m) => m.key === key);
}

/** Ex-post real rate: policy rate − CPI y/y (null when either is missing). */
export function realRate(metrics: readonly CbMetric[]): number | null {
  const p = metric(metrics, "policy_rate")?.value ?? null;
  const c = metric(metrics, "cpi_yoy")?.value ?? null;
  return p === null || c === null ? null : p - c;
}

/** Human provenance of a missing metric. */
export function missingReason(reason: string | null, bank: CbBank): string {
  switch (reason) {
    case "NO_SOURCE":
      return bank === "FED" ? "Requires a FRED key (KEYS)" : "No source configured for this series";
    case "NO_DATA":
      return "The source has no observation for this series";
    case "NOT_KNOWN_AS_OF":
      return "Not known at the requested time";
    case null:
      return "Waiting for the first fetch";
    default:
      return `Source unavailable (${reason})`;
  }
}

export const FORECAST_ROWS = ["gdp", "cpi", "unemployment", "policy_rate"] as const;
export type ForecastRowId = (typeof FORECAST_ROWS)[number];

export function forecastLabel(row: ForecastRowId, bank: CbBank): string {
  switch (row) {
    case "gdp":
      return "Real GDP (y/y %)";
    case "cpi":
      return `CPI (y/y %, ${CPI_NAME[bank]})`;
    case "unemployment":
      return "Unemployment (%)";
    case "policy_rate":
      return "Policy rate (end-year %)";
  }
}

export interface ForecastGrid {
  readonly years: readonly number[];
  /** Header per year: `2027e` when any cell of the column is a projection. */
  readonly headers: readonly string[];
  readonly rows: readonly { readonly id: ForecastRowId; readonly cells: readonly { value: number | null; projection: boolean }[] }[];
}

/** Rows gdp/cpi/unemployment/policy_rate × years Y−4…Y+2 (Y = the UTC year of `nowMs`). */
export function forecastGrid(forecasts: readonly CbForecast[], nowMs: number): ForecastGrid {
  const y = new Date(nowMs).getUTCFullYear();
  const years = [y - 4, y - 3, y - 2, y - 1, y, y + 1, y + 2];
  const rows = FORECAST_ROWS.map((id) => ({
    id,
    cells: years.map((yr) => {
      const f = forecasts.find((x) => x.row === id && x.year === yr);
      return { value: f?.value ?? null, projection: f?.projection ?? yr >= y };
    }),
  }));
  const headers = years.map((yr, i) => (rows.some((r) => r.cells[i]?.projection === true && r.cells[i]?.value !== null) ? `${yr}e` : String(yr)));
  return { years, headers, rows };
}
