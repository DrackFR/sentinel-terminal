// Company pack (batch M, PersonalBB parity): typed client of the host's `company.data` op through the one
// allow-listed `host_utility_call` bridge. Rule S4: the host fetches, caches and shapes every value; the
// panel only renders the facts, notes and tables it answers.
import { invoke } from "@tauri-apps/api/core";
import type { Invoke } from "../nav/api";

export type CompanyKind =
  | "fdmt"
  | "comp"
  | "segm"
  | "ownn"
  | "holders"
  | "mgmt"
  | "ins"
  | "fhld"
  | "rels"
  | "ids"
  | "cnpj"
  // batch O: valuation pack
  | "wacc"
  | "dcf"
  | "dcfmc"
  | "ffld"
  | "score"
  | "ernm"
  | "est"
  | "modl";

/** user.state namespace of the user's recorded estimates (EST / MODL), mirrors `ESTIMATES_NS`. */
export const ESTIMATES_NS = "estimates";

export type CompanyFormat = "text" | "num" | "int" | "money" | "pct" | "mult" | "date" | "bool";
export type CompanyCell = string | number | boolean | null;

export interface CompanyColumn {
  key: string;
  label: string;
  format: CompanyFormat;
}

export interface CompanyTable {
  name: string;
  title: string;
  columns: CompanyColumn[];
  rows: CompanyCell[][];
}

export interface CompanySource {
  state: string;
  reason: string | null;
  source: string | null;
  personal_use: boolean;
  known_at: string | null;
}

export interface CompanyAnswer {
  kind: CompanyKind;
  refreshing: boolean;
  source: CompanySource;
  title: string | null;
  facts: { label: string; value: string }[];
  notes: string[];
  tables: CompanyTable[];
}

export interface CompanyReq {
  kind: CompanyKind;
  symbols: string[];
  params: Record<string, string>;
  as_of: string;
}

export interface CompanyApi {
  data(req: CompanyReq): Promise<CompanyAnswer>;
  /** Writes one `user.state` row (EST records estimates; the host only reads them). */
  statePut?(ns: string, key: string, value: unknown): Promise<void>;
}

export function createCompanyApi(call: Invoke = invoke): CompanyApi {
  return {
    data: async (req) => {
      const text = await call<string>("host_utility_call", { op: "company.data", payloadJson: JSON.stringify(req) });
      return JSON.parse(text) as CompanyAnswer;
    },
    statePut: async (ns, key, value) => {
      await call<string>("host_utility_call", { op: "user.state", payloadJson: JSON.stringify({ action: "put", ns, key, value_json: JSON.stringify(value) }) });
    },
  };
}

/** The rows of a table as objects keyed by column. */
export function rowObjects(t: CompanyTable): Record<string, CompanyCell>[] {
  return t.rows.map((r) => Object.fromEntries(t.columns.map((c, i) => [c.key, r[i] ?? null])));
}
