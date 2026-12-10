// Core navigation pack (batch F): typed client of the host's utility ops through the one
// allow-listed `host_utility_call` bridge (app.info, app.settings, user.state, alerts.manage,
// security.search, provider.list_status). Rule S4: the host owns every durable value; the panels
// keep no copy beyond what they are drawing.
import { invoke } from "@tauri-apps/api/core";
import type { HostStatusDto } from "../../ipc/bindings";

export type Invoke = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T>;

export interface CommandInfo {
  code: string;
  aliases: string[];
  domain: string;
  scope: "global" | "security" | "either";
  status: string;
}

export interface ChangelogEntry {
  date: string;
  reference: string;
  title: string;
  codes: string[];
}

export interface AppInfo {
  version: string;
  commands: CommandInfo[];
  changelog: ChangelogEntry[];
}

export interface AppSettings {
  personal_use_effective: boolean;
  personal_use_configured: boolean;
  personal_use_allowed: boolean;
  restart_required: boolean;
  data_root: string;
  config_path: string | null;
  profile: string;
}

export interface StateEntry {
  key: string;
  value_json: string;
  updated_at: string;
}

export type AlertCondition = "price_above" | "price_below" | "change_pct_above" | "change_pct_below";

export interface AlertSpec {
  id: string;
  ticker: string;
  exchange: string;
  figi?: string | null;
  condition: AlertCondition;
  threshold: number;
  note: string;
}

export interface Alert {
  spec: AlertSpec;
  state: "armed" | "triggered";
  created_at: string;
  triggered_at: string | null;
  trigger_price: number | null;
  trigger_seq: number;
  last_price: number | null;
  last_change_pct: number | null;
  last_known_at: string | null;
  status_code: string | null;
}

export interface AlertsAnswer {
  alerts: Alert[];
  evaluating: boolean;
  source: string | null;
  personal_use: boolean;
  trigger_seq: number;
  put_id: string;
}

export interface SecurityHit {
  ticker: string;
  exchange: string;
  name: string;
  asset_class: string;
  figi: string | null;
  source: "identity" | "yahoo" | string;
}

export interface ProviderStatus {
  provider_id: string;
  region: string;
  asset_classes: string[];
  byok_required: boolean;
  state: string;
}

export interface SecretMeta {
  providerId: string;
  keyName: string;
  updatedAtUtc: string;
}

/** The host surface of the pack (injectable for tests). */
export interface NavApi {
  appInfo(includeChangelog?: boolean): Promise<AppInfo>;
  settings(setPersonalUse?: boolean): Promise<AppSettings>;
  stateGet(ns: string, key: string): Promise<StateEntry | undefined>;
  statePut(ns: string, key: string, value: unknown): Promise<void>;
  stateDelete(ns: string, key: string): Promise<void>;
  stateList(ns: string): Promise<StateEntry[]>;
  alerts(req: { action: "list" } | { action: "put"; alert: AlertSpec } | { action: "delete" | "rearm"; id: string }): Promise<AlertsAnswer>;
  search(query: string, limit?: number): Promise<{ hits: SecurityHit[]; personal_use: boolean }>;
  providers(): Promise<ProviderStatus[]>;
  hostStatus(): Promise<HostStatusDto>;
  restartHost(): Promise<void>;
  listKeys(): Promise<SecretMeta[]>;
}

export function createNavApi(call: Invoke = invoke): NavApi {
  const utility = async <T>(op: string, payload: unknown): Promise<T> => {
    const text = await call<string>("host_utility_call", { op, payloadJson: JSON.stringify(payload) });
    return JSON.parse(text) as T;
  };
  return {
    appInfo: (includeChangelog = false) => utility<AppInfo>("app.info", { include_changelog: includeChangelog }),
    settings: (set) =>
      utility<AppSettings>("app.settings", set === undefined ? {} : { set_personal_use_sources_enabled: set }),
    stateGet: async (ns, key) => (await utility<{ entries: StateEntry[] }>("user.state", { action: "get", ns, key })).entries[0],
    statePut: async (ns, key, value) => {
      await utility("user.state", { action: "put", ns, key, value_json: JSON.stringify(value) });
    },
    stateDelete: async (ns, key) => {
      await utility("user.state", { action: "delete", ns, key });
    },
    stateList: async (ns) => (await utility<{ entries: StateEntry[] }>("user.state", { action: "list", ns })).entries,
    alerts: (req) => utility<AlertsAnswer>("alerts.manage", req),
    search: (query, limit) => utility("security.search", limit === undefined ? { query } : { query, limit }),
    providers: () => utility<ProviderStatus[]>("provider.list_status", {}),
    hostStatus: () => call<HostStatusDto>("host_status"),
    restartHost: () => call<null>("host_restart").then(() => undefined),
    listKeys: () => call<SecretMeta[]>("list_byok_metadata"),
  };
}

/** Parses an entry's JSON value; `undefined` when it is not JSON. */
export function parseEntry<T>(e: StateEntry | undefined): T | undefined {
  if (e === undefined) return undefined;
  try {
    return JSON.parse(e.value_json) as T;
  } catch {
    return undefined;
  }
}

/** The `kind` / host `detail.code` of a rejected call (never the payload). */
export function errorCode(err: unknown): string {
  if (typeof err !== "object" || err === null) return "unknown";
  const e = err as { kind?: unknown; detail?: { code?: unknown } };
  const kind = typeof e.kind === "string" ? e.kind : "unknown";
  return kind === "host" && typeof e.detail?.code === "string" ? e.detail.code : kind;
}

/** A short user-facing sentence for an error code. */
export function errorText(code: string): string {
  switch (code) {
    case "HOST_UNAVAILABLE":
    case "HOST_RESTARTED":
    case "not_ready":
    case "unknown":
      return "Data host offline.";
    case "TIMEOUT":
      return "The data host did not answer in time.";
    case "INVALID_ARGUMENT":
    case "invalid_argument":
      return "The value was refused.";
    default:
      return `Request failed (${code}).`;
  }
}
