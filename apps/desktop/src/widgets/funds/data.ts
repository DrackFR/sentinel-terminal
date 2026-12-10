// Datasets of the funds and FII pack (PersonalBB parity batch L), served by `fetch_dataset_arrow` as
// `funds.<board>` over the host's `market.funds` op (`apps/desktop/src-tauri/src/commands/funds.rs`). One
// answer holds several tables; the `table` param picks one per read and the status metadata lists them all.
// Pure helpers only: the board specs, param parsing and the column formats (values stay null → "—").
import type { DataHubClient } from "../../registry/contracts";
import { DASH, fmtCompact, fmtNumber, fmtSigned, toneOf } from "../../ui/format";
import type { Tone } from "../../ui/types";
import { decode, queryAt, type Decoded } from "../charts/data";

export const FUNDS_BOARDS = ["fii", "fiis", "fiim", "fund", "funds", "fflow", "fscr", "fcomp", "icomp", "memb", "crowd"] as const;
export type FundsBoard = (typeof FUNDS_BOARDS)[number];

/** Reads one table of a board as of now (D3); `table` absent → the answer's first table. */
export function readFunds(hub: DataHubClient, board: FundsBoard, key: string, params: Readonly<Record<string, string>>, table: string | null, nowMs: number): Promise<Decoded> {
  const p: Record<string, string> = { ...params };
  if (table !== null) p["table"] = table;
  return queryAt(hub, `funds.${board}`, key, nowMs, p).then(decode);
}

/** A quick switch over one forwarded param (`""` = param absent). */
export interface Control {
  readonly param: string;
  readonly items: readonly { readonly id: string; readonly label: string }[];
}

export interface BoardSpec {
  readonly code: string;
  readonly board: FundsBoard;
  readonly title: string;
  /** Default key; `fromSecurity` seeds it from the linked listing's symbol. */
  readonly key: string;
  readonly keyLabel: string;
  readonly keyHint: string;
  readonly fromSecurity: boolean;
  readonly controls: readonly Control[];
  /** Section titles per table name (unknown tables use their name). */
  readonly titles: Readonly<Record<string, string>>;
  readonly blurb: string;
}

const seg = (param: string, items: [string, string][]): Control => ({ param, items: items.map(([id, label]) => ({ id, label })) });

export const BOARD_SPECS: readonly BoardSpec[] = [
  { code: "FII", board: "fii", title: "Real estate fund", key: "HGLG11", keyLabel: "FII", keyHint: "HGLG11", fromSecurity: true, controls: [], titles: { profile: "Profile", dividends: "Distributions", history: "Monthly history", properties: "Properties" }, blurb: "Distributions, price/NAV history and the property list of one listed real estate fund." },
  { code: "FIIS", board: "fiis", title: "Real estate fund screener", key: "*", keyLabel: "Search", keyHint: "* or a name", fromSecurity: false, controls: [seg("segment_type", [["", "All"], ["tijolo", "Brick"], ["papel", "Paper"], ["hibrido", "Hybrid"]])], titles: { list: "Funds" }, blurb: "Every listed FII with yield, P/NAV and holders. Extra filters: dy_min=10 pvp_max=1 holders_min=10000." },
  { code: "FIIM", board: "fiim", title: "FII monthly reports", key: "*", keyLabel: "FII", keyHint: "* or ticker / CNPJ", fromSecurity: false, controls: [], titles: { funds: "Latest monthly report per fund", history: "Monthly reports" }, blurb: "The regulator's monthly FII reports, as delivered (point in time): equity, holders, NAV, yield and return." },
  { code: "FUND", board: "fund", title: "Listed fund", key: "XPCA11", keyLabel: "Fund", keyHint: "ticker or CNPJ", fromSecurity: true, controls: [], titles: { profile: "Profile", dividends: "Distributions", nav: "NAV history" }, blurb: "Profile, fees, distributions and NAV of one fund (FIAGRO, FI-Infra, ETF, …)." },
  { code: "FUNDS", board: "funds", title: "Fund catalogue", key: "FIAGRO", keyLabel: "Type", keyHint: "FIAGRO, FIINFRA, ETF, FIDC", fromSecurity: false, controls: [seg("listed", [["", "Listed"], ["0", "All"]])], titles: { list: "Funds" }, blurb: "The fund catalogue of one type. Extra filters: search=name pvp_min=0.8 pvp_max=1." },
  { code: "FFLOW", board: "fflow", title: "Fund flows", key: "*", keyLabel: "Fund", keyHint: "* or CNPJ", fromSecurity: false, controls: [seg("window", [["", "1M"], ["3", "3M"], ["12", "12M"]]), seg("group", [["", "By class"], ["manager", "By manager"]])], titles: { groups: "Net flows", top_in: "Largest inflows", top_out: "Largest outflows", months: "Monthly flows" }, blurb: "Net subscriptions of Brazilian funds from the regulator's daily reports. Extra filters: class=ACOES fic=1 search=name." },
  { code: "FSCR", board: "fscr", title: "Fund screener", key: "FII", keyLabel: "Type", keyHint: "FII, FIAGRO, ETF, FIINFRA", fromSecurity: false, controls: [seg("order", [["", "High first"], ["asc", "Low first"]])], titles: { results: "Results" }, blurb: "Screens funds of one type. Filters: min_dividend_yield=10 max_p_nav=1 sort=dividend_yield segment_type=papel." },
  { code: "FCOMP", board: "fcomp", title: "Fund composition", key: "BOVA11", keyLabel: "Fund", keyHint: "ticker or CNPJ", fromSecurity: true, controls: [seg("view", [["", "Look-through"], ["direct", "Direct"]])], titles: { holdings: "Holdings", classes: "Asset classes", sectors: "Sectors", countries: "Countries" }, blurb: "The fund's reported portfolio. Pick a month with month=2026-09." },
  { code: "ICOMP", board: "icomp", title: "Index composition", key: "IBOV", keyLabel: "Index", keyHint: "IBOV, SMLL, IDIV, IFIX", fromSecurity: false, controls: [], titles: { holdings: "Holdings", sectors: "Sectors", countries: "Countries" }, blurb: "An index's composition through the portfolio of a fund that tracks it (approximate)." },
  { code: "MEMB", board: "memb", title: "Index members", key: "IBOV", keyLabel: "Index", keyHint: "IBOV, IBXX, SMLL, IFIX", fromSecurity: false, controls: [], titles: { members: "Members", sectors: "Sectors" }, blurb: "The exchange's theoretical portfolio of the day: members, weights and sectors." },
  { code: "CROWD", board: "crowd", title: "Fund crowding", key: "*", keyLabel: "Region", keyHint: "*, BRAZIL, FOREIGN", fromSecurity: false, controls: [seg("sort", [["", "Value"], ["flow", "Flow"], ["sales", "Sales"], ["funds", "Funds"]])], titles: { companies: "Companies", sectors: "Sectors", history: "Concentration history" }, blurb: "How much fund money sits in each company, and where it moved last month." },
];

/** The linked listing's symbol (`"HGLG11 B3"` → `"HGLG11"`). */
export function securityKey(symbolDisplay: string | undefined): string | null {
  const s = (symbolDisplay ?? "").trim().split(/\s+/)[0] ?? "";
  return s === "" ? null : s.toUpperCase();
}

/** `"dy_min=10 sort=p_nav"` → params; malformed parts are ignored. */
export function parseParams(text: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const part of text.split(/[\s,;]+/)) {
    const m = /^([a-z][a-z0-9_]*)=(.+)$/.exec(part.trim());
    if (m !== null && m[1] !== undefined && m[2] !== undefined && m[1] !== "table") out[m[1]] = m[2];
  }
  return out;
}

// ---- column formats -------------------------------------------------------------------------------------

export type Fmt = "pct" | "spct" | "money" | "smoney" | "int" | "num";

const PCT = /^(weight|vacancy|delinquency|revenue_share|top5|top10|net_pct|p_?\w*_pct|fee\w*|admin_fee|dividend_yield|last_dividend_yield|dy_\w+)$/;
const SPCT = /^(return\w*|nav_return\w*|quota_return|price_change\w*|change_pct)$/;
const SMONEY = /^(net|flow|mtd_net|net_flow\w*|sold|bought)$/;
const MONEY = /^(equity\w*|total_assets|market_value|value|total_value|inflow|outflow|market_cap|volume|adtv|applications|redemptions|direct_value|foreign_funds_value|area|quantity|units|total_area)$/;
const INT = /^(holders|holders_min|funds|all_funds|companies|effective_companies|rank|members|buyers|sellers|version|income_months|days)$/;

export function fmtOf(column: string): Fmt {
  if (SPCT.test(column)) return "spct";
  if (PCT.test(column)) return "pct";
  if (SMONEY.test(column)) return "smoney";
  if (MONEY.test(column)) return "money";
  if (INT.test(column)) return "int";
  return "num";
}

export function fmtValue(v: number | null, fmt: Fmt): string {
  if (v === null) return DASH;
  switch (fmt) {
    case "pct":
      return `${fmtNumber(v * 100, { dp: 2 })}%`;
    case "spct":
      return `${fmtSigned(v * 100, 2)}%`;
    case "money":
      return fmtCompact(v);
    case "smoney":
      return v > 0 ? `+${fmtCompact(v)}` : fmtCompact(v);
    case "int":
      return fmtNumber(v, { dp: 0 });
    default:
      return fmtNumber(v, { dp: Math.abs(v) >= 1000 ? 0 : Math.abs(v) >= 1 ? 2 : 4 });
  }
}

export function toneFor(v: number | null, fmt: Fmt): Tone {
  return fmt === "spct" || fmt === "smoney" ? toneOf(v) : "neutral";
}

/** `"nav_unit"` → `"Nav unit"`. */
export function headerOf(column: string): string {
  const s = column.replace(/_/g, " ");
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/** The answer's notes as display lines (long lists are cut). */
export function noteLines(status: Record<string, unknown>): string[] {
  const notes = status["notes"];
  if (typeof notes !== "object" || notes === null) return [];
  return Object.entries(notes as Record<string, unknown>)
    .filter((e): e is [string, string] => typeof e[1] === "string")
    .map(([k, v]) => {
      const parts = v.split(",");
      const shown = parts.length > 6 ? `${parts.slice(0, 6).join(", ")} … (${parts.length})` : v;
      return `${headerOf(k)}: ${shown}`;
    });
}

/** The table names of an answer. */
export function tablesOf(status: Record<string, unknown>): string[] {
  const t = status["tables"];
  return Array.isArray(t) ? t.filter((x): x is string => typeof x === "string") : [];
}

/** The statement for an answer without tables, or null while the host is still fetching. */
export function statementOf(status: Record<string, unknown>, spec: BoardSpec, key: string): { lead: string; rest: string } | null {
  const reason = typeof status["reason"] === "string" ? status["reason"] : null;
  if (status["refreshing"] === true || status["state"] === "pending") return null;
  switch (reason) {
    case "MISSING_CREDENTIAL":
      return { lead: `${spec.title} needs a market data key.`, rest: "Add the brapi key in KEYS; the panel asks again on its own." };
    case "VAULT_LOCKED":
      return { lead: `${spec.title} needs the vault.`, rest: "Unlock the vault to use your keys." };
    case "NOT_FOUND":
      return { lead: `Nothing found for ${key}.`, rest: `Try another ${spec.keyLabel.toLowerCase()} (${spec.keyHint}).` };
    case "INVALID_ARGUMENT":
      return { lead: "The board rejected the request.", rest: "Check the key and the extra filters." };
    default:
      return { lead: `${spec.title} is unavailable.`, rest: `The source answered: ${(reason ?? "no data").toLowerCase().replace(/_/g, " ")}. The panel asks again on its own.` };
  }
}
