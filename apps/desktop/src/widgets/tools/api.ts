// Shell and tools pack (batch I): typed client of the host's tools ops through the one allow-listed
// `host_utility_call` bridge (fields.catalog, market.clock, snapshot.manage, table.export,
// prices.import) plus the batch F user.state store. Rule S4: the host owns every durable value.
import { invoke } from "@tauri-apps/api/core";
import { createNavApi, type Invoke, type NavApi } from "../nav/api";

export interface FieldInfo {
  id: string;
  name: string;
  category: string;
  unit: string;
  freq: string;
  markets: string;
  source: string;
  basis: "source" | "computed" | "third_party";
  function: string;
  definition: string;
}

export interface FieldsAnswer {
  fields: FieldInfo[];
  categories: { key: string; count: number }[];
  total: number;
}

export interface MarketClock {
  id: string;
  name: string;
  zone: string;
  local: string;
  utc_offset: string;
  phase: "open" | "before_open" | "break" | "after_close" | "weekend" | "holiday";
  next_open: string;
  next_close: string | null;
  sessions: string[];
  coverage: string;
}

export interface ClockAnswer {
  now: string;
  markets: MarketClock[];
  unknown: string[];
}

export interface TableData {
  columns: string[];
  rows: (string | null)[][];
}

export interface SnapshotMeta {
  id: number;
  created_at: string;
  command: string;
  title: string;
  source: string;
  rows: number;
  cols: number;
  sha256: string;
  bytes: number;
}

export interface SnapshotAnswer {
  items: SnapshotMeta[];
  document: string | null;
  verified: boolean | null;
  path: string | null;
  total_bytes: number;
  schema: string;
}

export type SnapshotReq =
  | { action: "list" }
  | { action: "put"; command: string; title: string; source: string; table: TableData }
  | { action: "get" | "verify" | "delete"; id: number }
  | { action: "export"; id: number; format: "csv" | "json" };

export interface ExportAnswer {
  folder: string;
  path: string | null;
  rows: number;
  files: { name: string; bytes: number; modified: string | null }[];
}

export interface ImportResult {
  ticker: string;
  figi: string;
  found: number;
  written: number;
  skipped_covered: number;
  first: string | null;
  last: string | null;
  error: string | null;
}

export interface ImportAnswer {
  folder: string;
  files: { name: string; bytes: number }[];
  results: ImportResult[];
  records: number;
}

export interface ToolsApi extends NavApi {
  fields(query: string, category?: string): Promise<FieldsAnswer>;
  clock(markets?: string[]): Promise<ClockAnswer>;
  snapshot(req: SnapshotReq): Promise<SnapshotAnswer>;
  exportTable(name: string, format: "csv" | "tsv", table: TableData): Promise<ExportAnswer>;
  listExports(): Promise<ExportAnswer>;
  importList(): Promise<ImportAnswer>;
  importRun(file: string, items: { figi: string; ticker: string }[]): Promise<ImportAnswer>;
}

export function createToolsApi(call: Invoke = invoke): ToolsApi {
  const utility = async <T>(op: string, payload: unknown): Promise<T> => {
    const text = await call<string>("host_utility_call", { op, payloadJson: JSON.stringify(payload) });
    return JSON.parse(text) as T;
  };
  return {
    ...createNavApi(call),
    fields: (query, category) => utility("fields.catalog", category === undefined ? { query } : { query, category }),
    clock: (markets = []) => utility("market.clock", { markets }),
    snapshot: (req) => utility("snapshot.manage", req),
    exportTable: (name, format, table) => utility("table.export", { action: "write", name, format, table }),
    listExports: () => utility("table.export", { action: "list" }),
    importList: () => utility("prices.import", { action: "list" }),
    importRun: (file, items) => utility("prices.import", { action: "run", file, items }),
  };
}
