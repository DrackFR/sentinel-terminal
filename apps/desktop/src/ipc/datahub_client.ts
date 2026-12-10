// SPEC-0006 §4.4: the real `DataHubClient` over Tauri IPC. Construction is pure and lazy (no
// IPC); outside the Tauri runtime it throws so `bootstrap.ts` falls back to the mock.
import { Channel, invoke, isTauri, type InvokeArgs } from "@tauri-apps/api/core";
import type { ArrowQueryRequest, DataHubClient } from "../registry/contracts";
import type { FreshnessMeta } from "../shell/FreshnessBadge";
import { getLogger } from "../telemetry/logger";
import { PERSONAL_USE_NOTE, PERSONAL_USE_SOURCE } from "../widgets/core/data/types";
import { queryArrowBatch } from "./arrow_client";
import type { IpcError, SubscriptionHandleDto } from "./bindings";
import { decodeFrame } from "./frame";

/** The tauri-specta-collected commands, in `bindings.ts` order (checked by a vitest test). */
export const CONTROL_COMMANDS = [
  "boot_health",
  "unsubscribe_topic",
  "set_coalesce_interval_ms",
  "resolve_identity",
  "parse_and_resolve_command",
  "get_storage_health",
  "get_workspace_layout",
  "save_workspace_layout",
  "list_byok_metadata",
  "host_status",
  "host_restart",
  "vault_unlock",
  "vault_lock",
  "byok_put_secret",
  "byok_delete_secret",
  "reset_quota_ledger",
  "set_provider_opt_in",
  "request_ohlcv_sync",
  "request_fundamentals_sync",
  "request_macro_sync",
  "macro_catalog",
  "personalbb_scan",
  "personalbb_import",
  "get_detached_window",
  "list_detached_windows",
  "take_pending_redocks",
  "host_utility_call",
  "detach_panel",
  "update_detached_panel",
  "redock_panel",
  "show_main_window",
  "broadcast_link_group",
  "broadcast_appearance",
  "snap_detached_window",
  "quit_app",
] as const;

export type ControlCommandName = (typeof CONTROL_COMMANDS)[number];

const log = getLogger("ipc");

export function isControlCommand(name: unknown): name is ControlCommandName {
  return typeof name === "string" && (CONTROL_COMMANDS as readonly string[]).includes(name);
}

function isIpcError(value: unknown): value is IpcError {
  return typeof value === "object" && value !== null && typeof (value as { kind?: unknown }).kind === "string";
}

function errorKind(err: unknown): string {
  return isIpcError(err) ? err.kind : "unknown";
}

/** Host producers of the personal-use class (AGENTS.md S6; `crates/sentinel-providers/src/personal/`). */
const PERSONAL_USE_PROVIDERS: ReadonlySet<string> = new Set(["yahoo", "tradingview", "nasdaq", "youtube"]);

/**
 * SPEC-0006 A4.5: live frames the host forwards carry their producer id. A personal-use
 * producer is shown as "personal use" with its note (S6 label; no vendor name in UI text).
 */
export function labelProvenance(meta: FreshnessMeta): FreshnessMeta {
  if (!PERSONAL_USE_PROVIDERS.has(meta.sourceProvider)) return meta;
  return { ...meta, sourceProvider: PERSONAL_USE_SOURCE, entitlementNote: meta.entitlementNote ?? PERSONAL_USE_NOTE };
}

async function subscribeTopic(
  topic: string,
  onArrowBatch: (buffer: ArrayBuffer, meta: FreshnessMeta) => void,
): Promise<() => Promise<void>> {
  let active = true;
  const channel = new Channel<ArrayBuffer>((message) => {
    if (!active) {
      return;
    }
    const frame = decodeFrame(message);
    if (frame === undefined) {
      return; // dropped and counted by frame.ts
    }
    try {
      onArrowBatch(frame.arrow, labelProvenance(frame.meta));
    } catch {
      log.warn("subscriber callback threw; frame discarded", { kind: frame.header.kind });
    }
  });
  let handle: SubscriptionHandleDto;
  try {
    handle = await invoke<SubscriptionHandleDto>("subscribe_topic", { topic, onFrame: channel });
  } catch (err) {
    active = false;
    throw err;
  }
  let pending: Promise<void> | undefined;
  return () => {
    if (pending === undefined) {
      active = false;
      pending = invoke<null>("unsubscribe_topic", { handleId: handle.handleId }).then(
        () => undefined,
        (err: unknown) => {
          // Already gone (e.g. evicted by the broker): unsubscribing is idempotent.
          if (errorKind(err) !== "unknown_subscription") {
            log.warn("unsubscribe_topic failed", { kind: errorKind(err) });
          }
        },
      );
    }
    return pending;
  };
}

function executeControlCommand<TRes>(name: string, payload: unknown): Promise<TRes> {
  if (!isControlCommand(name)) {
    log.warn("rejected a non-control command name");
    return Promise.reject(new Error("not a control command"));
  }
  if (payload !== undefined && payload !== null && (typeof payload !== "object" || Array.isArray(payload))) {
    return Promise.reject(new Error("control command payload must be an object"));
  }
  return invoke<TRes>(name, (payload ?? {}) as InvokeArgs);
}

export function createDataHubClient(): DataHubClient {
  if (!isTauri()) {
    throw new Error("tauri runtime unavailable");
  }
  return {
    subscribeTopic,
    queryArrowBatch: (request: ArrowQueryRequest) => queryArrowBatch(request),
    executeControlCommand,
  };
}
