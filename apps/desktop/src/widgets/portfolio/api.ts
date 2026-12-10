// Portfolio pack (batch R, PersonalBB parity): typed client of the host's `portfolio.write` and `portfolio.board`
// ops through the one allow-listed `host_utility_call` bridge. Rule S4: the host keeps the ledger, the custom
// fields, the journal and the sleeves, prices them and computes every board; the panel only sends the user's
// edits and renders the facts, notes and tables it answers (the `company.data` answer shape).
import { invoke } from "@tauri-apps/api/core";
import type { Invoke } from "../nav/api";
import type { CompanyAnswer } from "../company/api";

export type PortfolioBoard = "port" | "ledger" | "aloc" | "vtgt" | "plan" | "look" | "rmsi" | "rmst" | "udf" | "jrnl";

export interface LedgerEntryInput {
  kind: string;
  trade_date: string;
  account?: string;
  ticker?: string;
  qty?: number;
  price?: number;
  amount?: number;
  currency?: string;
  note?: string;
}

export interface UdfFieldDef {
  field: string;
  label: string;
  kind: string;
  options?: string[];
  description?: string;
}

export interface JournalDoc {
  id?: string;
  date: string;
  kind: string;
  ticker?: string;
  title: string;
  body?: string;
  tags?: string[];
}

export interface SleeveDoc {
  id?: string;
  name: string;
  asset_class?: string;
  target_pct: number;
  band_pct?: number;
  method: string;
  members: { ticker: string; weight_pct?: number }[];
}

export type PortfolioWriteReq =
  | { action: "ledger_add"; entry: LedgerEntryInput }
  | { action: "ledger_reverse"; id: number; note?: string }
  | { action: "ledger_import"; csv: string }
  | { action: "udf_define"; def: UdfFieldDef }
  | { action: "udf_undefine"; field: string }
  | { action: "udf_set"; ticker: string; field: string; value?: string }
  | { action: "journal_put"; doc: JournalDoc }
  | { action: "journal_delete"; id: string }
  | { action: "sleeve_put"; doc: SleeveDoc }
  | { action: "sleeve_delete"; id: string };

export interface PortfolioWriteResp {
  id: string | null;
  count: number;
}

export interface PortfolioBoardReq {
  board: PortfolioBoard;
  key: string;
  params: Record<string, string>;
  as_of: string;
}

/** A board answer: the `company.data` shape (facts, notes, typed tables). */
export type PortfolioAnswer = Omit<CompanyAnswer, "kind"> & { kind: string };

export interface PortfolioApi {
  write(req: PortfolioWriteReq): Promise<PortfolioWriteResp>;
  board(req: PortfolioBoardReq): Promise<PortfolioAnswer>;
}

export function createPortfolioApi(call: Invoke = invoke): PortfolioApi {
  return {
    write: async (req) => {
      const text = await call<string>("host_utility_call", { op: "portfolio.write", payloadJson: JSON.stringify(req) });
      return JSON.parse(text) as PortfolioWriteResp;
    },
    board: async (req) => {
      const text = await call<string>("host_utility_call", { op: "portfolio.board", payloadJson: JSON.stringify(req) });
      return JSON.parse(text) as PortfolioAnswer;
    },
  };
}
