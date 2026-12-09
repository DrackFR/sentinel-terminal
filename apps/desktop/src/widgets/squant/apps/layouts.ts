// Sample-app view layouts (SPEC-0016 §4.13): a CSS grid per (app, view) placing outputs by id.
// Apps without a layout stack Kpi/Text outputs on top and charts/tables in a two-column grid.
import type { ParamValidator } from "./params";

export interface ViewLayout {
  /** CSS `grid-template-columns`. */
  readonly columns: string;
  /** CSS `grid-template-rows`. */
  readonly rows: string;
  /** Output id → CSS `grid-area` (row-start / col-start / row-end / col-end). */
  readonly areas: Readonly<Record<string, string>>;
}

/** Key: `NAME|view`, view = "" for the main view or the function-tab label. */
export const APP_LAYOUTS: Readonly<Record<string, ViewLayout>> = {
  "FSCORE|Final score": { columns: "1fr", rows: "minmax(0, 1fr)", areas: { final: "1 / 1 / 2 / 2" } },
  "FSCORE|Quantitative score": { columns: "1fr", rows: "minmax(0, 1fr)", areas: { quant: "1 / 1 / 2 / 2" } },
  "FSCORE|Security detail": {
    columns: "minmax(0, 1.1fr) minmax(0, 1fr) minmax(0, 0.9fr)",
    rows: "auto minmax(150px, 1fr) minmax(170px, 1fr)",
    areas: { kpi: "1 / 1 / 2 / 4", evolution: "2 / 1 / 3 / 2", peers: "2 / 2 / 3 / 3", radar: "2 / 3 / 3 / 4", dist: "3 / 1 / 4 / 4" },
  },
  "OSCBT|": { columns: "1fr", rows: "minmax(180px, 1fr) minmax(180px, 1fr)", areas: { kde: "1 / 1 / 2 / 2", sector_vs_bench: "2 / 1 / 3 / 2" } },
  "OSCBT|Stock analysis": { columns: "1fr", rows: "minmax(160px, 1fr) minmax(180px, 1fr)", areas: { stock_metrics: "1 / 1 / 2 / 2", equity_curve: "2 / 1 / 3 / 2" } },
  "OSCBT|Sector analysis": { columns: "1fr", rows: "minmax(0, 1fr)", areas: { sector_metrics: "1 / 1 / 2 / 2" } },
  "BONDRV|": {
    columns: "minmax(0, 1.3fr) minmax(0, 1fr)",
    rows: "minmax(0, 1fr) minmax(0, 1fr)",
    areas: { zmatrix: "1 / 1 / 3 / 2", pair_spread: "1 / 2 / 2 / 3", pair_z: "2 / 2 / 3 / 3" },
  },
  "EQRV|": { columns: "minmax(0, 1.4fr) minmax(0, 1fr)", rows: "minmax(0, 1fr)", areas: { members: "1 / 1 / 2 / 2", history: "1 / 2 / 2 / 3" } },
  "ECODASH|": {
    columns: "minmax(0, 1.5fr) minmax(0, 1fr)",
    rows: "minmax(0, 1.2fr) minmax(0, 1fr)",
    areas: { map: "1 / 1 / 2 / 2", series: "2 / 1 / 3 / 2", table: "1 / 2 / 3 / 3" },
  },
  "TECHA|": { columns: "minmax(0, 3fr) minmax(0, 1fr)", rows: "minmax(0, 1fr)", areas: { chart: "1 / 1 / 2 / 2", signals: "1 / 2 / 2 / 3" } },
  "EARNMON|": {
    columns: "minmax(0, 1.2fr) minmax(0, 1fr)",
    rows: "minmax(0, 1fr) minmax(0, 1fr)",
    areas: { bubble: "1 / 1 / 2 / 2", by_sector: "2 / 1 / 3 / 2", reporters: "1 / 2 / 3 / 3" },
  },
  "VOLARB|": {
    columns: "minmax(0, 1fr) minmax(0, 1.4fr)",
    rows: "auto minmax(160px, 1fr) auto",
    areas: { summary: "1 / 1 / 2 / 3", vols: "2 / 1 / 3 / 2", history: "2 / 2 / 3 / 3", note: "3 / 1 / 4 / 3" },
  },
};

export function layoutFor(app: string, view: string): ViewLayout | undefined {
  return APP_LAYOUTS[`${app}|${view}`];
}

/** `.TECHA` `sma`: comma-separated integers, each 2–400, at most 5 (Tech Lead, 2026-12-09). */
export const smaListValidator: ParamValidator = (v) => {
  if (typeof v !== "string") return "comma-separated integers";
  const parts = v.split(",").map((s) => s.trim()).filter((s) => s !== "");
  if (parts.length === 0) return undefined;
  if (parts.length > 5) return "at most 5 windows";
  for (const s of parts) {
    if (!/^\d+$/.test(s)) return "integers only";
    const n = Number(s);
    if (n < 2 || n > 400) return "each window 2–400";
  }
  return undefined;
};

/** Extra validators keyed `NAME.param`. */
export const PARAM_VALIDATORS: Readonly<Record<string, ParamValidator>> = { "TECHA.sma": smaListValidator };
