// Detached Launchpad windows client (SPEC-0020 A8, Rule S4).
// All shared state and cross-window events are owned by Rust (`AppState` + Tauri events).
// Uses `DataHubClient.executeControlCommand` so `src/shell/**` never imports `src/ipc/**`.
import { isTauri } from "@tauri-apps/api/core";
import type { DataHubClient } from "../registry/contracts";
import { getLogger } from "../telemetry/logger";
import type { WindowRect } from "./detached-geometry";
import { pendingFreshness } from "./FreshnessBadge";
import type { PanelSpec, PanelState, TickerGroup } from "./layout";

const log = getLogger("detached");

export const EVENT_REDOCK_PANEL = "sentinel:redock-panel";
export const EVENT_LINK_GROUP = "sentinel:link-group";
export const EVENT_DETACHED_CHANGED = "sentinel:detached-changed";

export interface DetachedPanelData {
  commandCode: string;
  invokedCode: string;
  title: string;
  symbol?: string | null;
  figi?: string | null;
  figiOrigin?: string | null;
  exchange?: string | null;
  assetClass?: string | null;
  modifier?: string | null;
  group: string;
  functionTab?: string | null;
}

export interface DetachedWindowRecord {
  id: string;
  panel: DetachedPanelData;
  rect: WindowRect;
}

export interface LinkGroupBroadcast {
  sourceWindow: string;
  group: TickerGroup;
  symbol: string;
  figi?: string | null;
  exchange?: string | null;
  assetClass?: string | null;
  figiOrigin?: string | null;
}

export interface DetachedWindowsClient {
  readonly supported: boolean;
  detachPanel(panel: DetachedPanelData, rect?: WindowRect): Promise<DetachedWindowRecord>;
  getDetachedWindow(id: string): Promise<DetachedWindowRecord | null>;
  listDetachedWindows(): Promise<DetachedWindowRecord[]>;
  updateDetachedPanel(id: string, panel: DetachedPanelData): Promise<void>;
  redockPanel(id: string): Promise<DetachedPanelData>;
  takePendingRedocks(): Promise<DetachedPanelData[]>;
  showMainWindow(): Promise<void>;
  broadcastLinkGroup(event: LinkGroupBroadcast): Promise<void>;
  snapDetachedWindow(id: string): Promise<WindowRect | null>;
  quitApp(): Promise<void>;
  onRedock(handler: (panel: DetachedPanelData) => void): () => void;
  onLinkGroup(handler: (event: LinkGroupBroadcast) => void): () => void;
}

const GROUPS = new Set<TickerGroup>(["A", "B", "C", "D", "None"]);

function cleanGroup(group: string): TickerGroup {
  return GROUPS.has(group as TickerGroup) ? (group as TickerGroup) : "None";
}

/** Converts a Launchpad `PanelState` into the Rust IPC payload for a detached window. */
export function panelStateToDetachedData(state: PanelState): DetachedPanelData {
  return {
    commandCode: state.commandCode,
    invokedCode: state.invokedCode,
    title: state.title,
    symbol: state.symbol ?? null,
    figi: state.figi ?? null,
    figiOrigin: state.figiOrigin ?? null,
    exchange: state.exchange ?? null,
    assetClass: state.assetClass ?? null,
    modifier: state.modifier ?? null,
    group: state.group,
    functionTab: state.functionTab ?? null,
  };
}

/** Converts a Rust `DetachedPanelData` back into a `PanelSpec` (D5: always pending/STALE; S4/D2: drop mock FIGI on live hub). */
export function detachedDataToPanelSpec(data: DetachedPanelData, opts: { live: boolean }): PanelSpec {
  const keepFigi = data.figi !== undefined && data.figi !== null && data.figi !== "" && (!opts.live || data.figiOrigin === "verified");
  const spec: PanelSpec = {
    commandCode: data.commandCode,
    invokedCode: data.invokedCode,
    title: data.title,
    group: cleanGroup(data.group),
    freshness: pendingFreshness(),
  };
  if (typeof data.symbol === "string" && data.symbol !== "") spec.symbol = data.symbol;
  if (keepFigi && typeof data.figi === "string") spec.figi = data.figi;
  if (typeof data.exchange === "string" && data.exchange !== "") spec.exchange = data.exchange;
  if (typeof data.assetClass === "string" && data.assetClass !== "") spec.assetClass = data.assetClass;
  if (typeof data.modifier === "string" && data.modifier !== "") spec.modifier = data.modifier;
  return spec;
}

function runningInTauri(): boolean {
  try {
    return isTauri();
  } catch {
    return false;
  }
}

/** No-op client used outside Tauri (browser dev, jsdom tests, `?demo=1`). */
export function createNoopDetachedClient(): DetachedWindowsClient {
  const unsupported = (): Promise<never> => Promise.reject(new Error("detached windows require the desktop app"));
  const noopUnsub = (): (() => void) => () => undefined;
  return {
    supported: false,
    detachPanel: unsupported,
    getDetachedWindow: () => Promise.resolve(null),
    listDetachedWindows: () => Promise.resolve([]),
    updateDetachedPanel: () => Promise.resolve(),
    redockPanel: unsupported,
    takePendingRedocks: () => Promise.resolve([]),
    showMainWindow: () => Promise.resolve(),
    broadcastLinkGroup: () => Promise.resolve(),
    snapDetachedWindow: () => Promise.resolve(null),
    quitApp: () => Promise.resolve(),
    onRedock: noopUnsub,
    onLinkGroup: noopUnsub,
  };
}

function listenTauriEvent<T>(eventName: string, handler: (payload: T) => void): () => void {
  let active = true;
  let unlisten: (() => void) | undefined;
  void import("@tauri-apps/api/event")
    .then(({ listen }) =>
      listen<T>(eventName, (ev) => {
        if (active) handler(ev.payload);
      }),
    )
    .then((off) => {
      if (!active) off();
      else unlisten = off;
    })
    .catch(() => {
      log.warn("detached event listen failed", { event: eventName });
    });
  return () => {
    active = false;
    unlisten?.();
    unlisten = undefined;
  };
}

/** Creates the live Tauri-backed detached windows client (falls back to no-op outside Tauri or in mock/demo mode). */
export function createDetachedWindowsClient(dataHub: DataHubClient, disable: boolean): DetachedWindowsClient {
  if (disable || !runningInTauri()) {
    return createNoopDetachedClient();
  }
  return {
    supported: true,
    detachPanel: (panel, rect) =>
      dataHub.executeControlCommand<DetachedWindowRecord>("detach_panel", { panel, rect: rect ?? null }),
    getDetachedWindow: (id) => dataHub.executeControlCommand<DetachedWindowRecord | null>("get_detached_window", { id }),
    listDetachedWindows: () => dataHub.executeControlCommand<DetachedWindowRecord[]>("list_detached_windows", {}),
    updateDetachedPanel: (id, panel) =>
      dataHub.executeControlCommand<void>("update_detached_panel", { id, panel }).then(() => undefined),
    redockPanel: (id) => dataHub.executeControlCommand<DetachedPanelData>("redock_panel", { id }),
    takePendingRedocks: () => dataHub.executeControlCommand<DetachedPanelData[]>("take_pending_redocks", {}),
    showMainWindow: () => dataHub.executeControlCommand<void>("show_main_window", {}).then(() => undefined),
    broadcastLinkGroup: (event) =>
      dataHub.executeControlCommand<void>("broadcast_link_group", { event }).then(() => undefined),
    snapDetachedWindow: (id) => dataHub.executeControlCommand<WindowRect | null>("snap_detached_window", { id }),
    quitApp: () => dataHub.executeControlCommand<void>("quit_app", {}).then(() => undefined),
    onRedock: (handler) => listenTauriEvent<DetachedPanelData>(EVENT_REDOCK_PANEL, handler),
    onLinkGroup: (handler) => listenTauriEvent<LinkGroupBroadcast>(EVENT_LINK_GROUP, handler),
  };
}
