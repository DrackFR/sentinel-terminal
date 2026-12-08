// Workspace persistence (SPEC-0020 §4.9): versioned, local (localStorage in v1), never secrets.
// Holds layout and identity data only; freshness is never persisted (D5) and the payload is never
// logged. Corrupt rects do not reject a workspace: they are repaired on load (§4.5 rules 15-16).
import { getLogger } from "../telemetry/logger";
import type { Rect } from "./geometry";
import { PRESETS, TICKER_GROUPS, type PresetId, type TickerGroup } from "./layout";

const log = getLogger("workspace");

export const WORKSPACE_STORAGE_KEY = "sentinel.workspace";
export const WORKSPACE_SCHEMA_VERSION = 1;
export const MAX_RECENT_LINES = 8;
export const MAX_PINNED = 12;

export interface PersistedPanelV1 {
  id: string;
  commandCode: string;
  invokedCode: string;
  title: string;
  symbol?: string;
  figi?: string;
  figiOrigin?: "mock" | "verified";
  exchange?: string;
  assetClass?: string;
  modifier?: string;
  group: TickerGroup;
  /** Repaired on load when corrupt (sanitizeRect / placeRect). */
  rect: Rect;
  z: number;
  functionTab?: string;
}

export interface PersistedPageV1 {
  id: string;
  name: string;
  preset: PresetId;
  locked: boolean;
  snap: boolean;
  zoom: "fit" | number;
  focusedId?: string;
  maximizedId?: string;
  panels: PersistedPanelV1[];
}

export interface PersistedTabV1 {
  id: string;
  title: string;
  titleIsCustom: boolean;
  chip?: string;
  activePageIndex: number;
  pages: PersistedPageV1[];
}

export interface PersistedScreenV1 {
  name: string;
  savedAtUtc: string;
  page: PersistedPageV1;
}

export interface PersistedWorkspaceV1 {
  schema: "sentinel.workspace";
  version: 1;
  savedAtUtc: string;
  activeTabId: string;
  tabs: PersistedTabV1[];
  screens: PersistedScreenV1[];
  recent: string[];
  pinned: string[];
  marketClockZone: string;
}

export interface WorkspacePersistence {
  /** Validated; undefined on absent / corrupt / unsupported state. */
  load(): PersistedWorkspaceV1 | undefined;
  /** Synchronous; false on quota / IO error (logged, state kept in memory). */
  save(ws: PersistedWorkspaceV1): boolean;
}

export const CAPS = { tabs: 16, pages: 8, panels: 12, screens: 64 } as const;

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === "object" && v !== null && !Array.isArray(v);
const isStr = (v: unknown): v is string => typeof v === "string";
const optStr = (v: unknown): boolean => v === undefined || typeof v === "string";
const isNum = (v: unknown): v is number => typeof v === "number" && Number.isFinite(v);

function copyOptional<T extends object>(out: T, src: Obj, keys: readonly string[]): void {
  for (const k of keys) {
    const v = src[k];
    if (typeof v === "string") {
      (out as Obj)[k] = v;
    }
  }
}

function panel(raw: unknown): PersistedPanelV1 | undefined {
  if (!isObj(raw)) return undefined;
  const { id, commandCode, invokedCode, title, group, z, figiOrigin } = raw;
  if (!isStr(id) || !isStr(commandCode) || !isStr(invokedCode) || !isStr(title)) return undefined;
  if (!(["symbol", "figi", "exchange", "assetClass", "modifier", "functionTab"] as const).every((k) => optStr(raw[k]))) return undefined;
  if (figiOrigin !== undefined && figiOrigin !== "mock" && figiOrigin !== "verified") return undefined;
  if (!TICKER_GROUPS.includes(group as TickerGroup)) return undefined;
  const out: PersistedPanelV1 = {
    id,
    commandCode,
    invokedCode,
    title,
    group: group as TickerGroup,
    // The rect is carried as-is and repaired by repairRects when the page is built.
    rect: raw["rect"] as Rect,
    z: isNum(z) ? Math.round(z) : 0,
  };
  copyOptional(out, raw, ["symbol", "figi", "exchange", "assetClass", "modifier", "functionTab"]);
  if (figiOrigin !== undefined) out.figiOrigin = figiOrigin;
  return out;
}

export function validatePage(raw: unknown): PersistedPageV1 | undefined {
  if (!isObj(raw)) return undefined;
  const { id, name, preset, locked, snap, zoom, focusedId, maximizedId, panels } = raw;
  if (!isStr(id) || !isStr(name) || !isStr(preset) || !Object.hasOwn(PRESETS, preset)) return undefined;
  if (typeof locked !== "boolean" || typeof snap !== "boolean") return undefined;
  if (zoom !== "fit" && !(isNum(zoom) && zoom > 0)) return undefined;
  if (!optStr(focusedId) || !optStr(maximizedId) || !Array.isArray(panels)) return undefined;
  const list: PersistedPanelV1[] = [];
  for (const p of panels.slice(0, CAPS.panels)) {
    const v = panel(p);
    if (v === undefined) return undefined;
    list.push(v);
  }
  const out: PersistedPageV1 = { id, name, preset: preset as PresetId, locked, snap, zoom: zoom as "fit" | number, panels: list };
  if (isStr(focusedId) && list.some((p) => p.id === focusedId)) out.focusedId = focusedId;
  if (isStr(maximizedId) && list.some((p) => p.id === maximizedId)) out.maximizedId = maximizedId;
  return out;
}

function tab(raw: unknown): PersistedTabV1 | undefined {
  if (!isObj(raw)) return undefined;
  const { id, title, titleIsCustom, chip, activePageIndex, pages } = raw;
  if (!isStr(id) || !isStr(title) || typeof titleIsCustom !== "boolean" || !optStr(chip) || !Array.isArray(pages) || pages.length === 0) {
    return undefined;
  }
  const list: PersistedPageV1[] = [];
  for (const p of pages.slice(0, CAPS.pages)) {
    const v = validatePage(p);
    if (v === undefined) return undefined;
    list.push(v);
  }
  const idx = isNum(activePageIndex) ? Math.min(Math.max(0, Math.round(activePageIndex)), list.length - 1) : 0;
  const out: PersistedTabV1 = { id, title, titleIsCustom, activePageIndex: idx, pages: list };
  if (isStr(chip)) out.chip = chip;
  return out;
}

const strList = (v: unknown, max: number): string[] | undefined =>
  Array.isArray(v) && v.every(isStr) ? (v as string[]).slice(0, max) : undefined;

/** Hand-written guards (no new dependency). Caps are re-enforced; bad rects are left for repair. */
export function validateWorkspace(raw: unknown): PersistedWorkspaceV1 | undefined {
  if (!isObj(raw)) return undefined;
  const { schema, version, savedAtUtc, activeTabId, tabs, screens, recent, pinned, marketClockZone } = raw;
  if (schema !== WORKSPACE_STORAGE_KEY || version !== WORKSPACE_SCHEMA_VERSION) return undefined;
  if (!isStr(savedAtUtc) || !isStr(activeTabId) || !isStr(marketClockZone)) return undefined;
  if (!Array.isArray(tabs) || tabs.length === 0 || !Array.isArray(screens)) return undefined;
  const tabList: PersistedTabV1[] = [];
  for (const t of tabs.slice(0, CAPS.tabs)) {
    const v = tab(t);
    if (v === undefined) return undefined;
    tabList.push(v);
  }
  const screenList: PersistedScreenV1[] = [];
  for (const s of screens.slice(0, CAPS.screens)) {
    if (!isObj(s) || !isStr(s["name"]) || !isStr(s["savedAtUtc"])) return undefined;
    const page = validatePage(s["page"]);
    if (page === undefined) return undefined;
    screenList.push({ name: s["name"], savedAtUtc: s["savedAtUtc"], page });
  }
  const recentList = strList(recent, MAX_RECENT_LINES);
  const pinnedList = strList(pinned, MAX_PINNED);
  if (recentList === undefined || pinnedList === undefined) return undefined;
  return {
    schema: WORKSPACE_STORAGE_KEY,
    version: WORKSPACE_SCHEMA_VERSION,
    savedAtUtc,
    activeTabId: tabList.some((t) => t.id === activeTabId) ? activeTabId : (tabList[0] as PersistedTabV1).id,
    tabs: tabList,
    screens: screenList,
    recent: recentList,
    pinned: pinnedList,
    marketClockZone,
  };
}

function defaultStorage(): Storage | undefined {
  try {
    return globalThis.localStorage;
  } catch {
    return undefined;
  }
}

export function createLocalStoragePersistence(storage?: Storage): WorkspacePersistence {
  const store = (): Storage | undefined => storage ?? defaultStorage();
  return {
    load() {
      const s = store();
      if (s === undefined) return undefined;
      let text: string | null;
      try {
        text = s.getItem(WORKSPACE_STORAGE_KEY);
      } catch {
        log.warn("workspace state invalid");
        return undefined;
      }
      if (text === null) return undefined;
      let parsed: unknown;
      try {
        parsed = JSON.parse(text);
      } catch {
        log.warn("workspace state invalid");
        return undefined;
      }
      if (isObj(parsed) && parsed["version"] !== WORKSPACE_SCHEMA_VERSION && (isNum(parsed["version"]) || isStr(parsed["version"]))) {
        const version = String(parsed["version"]).replace(/[^A-Za-z0-9._-]/g, "").slice(0, 16);
        try {
          s.setItem(`${WORKSPACE_STORAGE_KEY}.v${version}.bak`, text);
        } catch {
          // The backup is best effort; the fallback still happens.
        }
        log.warn("workspace version unsupported", { version });
        return undefined;
      }
      const ws = validateWorkspace(parsed);
      if (ws === undefined) {
        log.warn("workspace state invalid");
      }
      return ws;
    },
    save(ws) {
      const s = store();
      if (s === undefined) return false;
      try {
        s.setItem(WORKSPACE_STORAGE_KEY, JSON.stringify(ws));
        return true;
      } catch {
        log.warn("workspace save failed");
        return false;
      }
    },
  };
}

/** Tests and demo mode: keeps the last saved state in memory and never touches localStorage. */
export function createMemoryPersistence(initial?: PersistedWorkspaceV1): WorkspacePersistence {
  let text: string | undefined = initial === undefined ? undefined : JSON.stringify(initial);
  return {
    load() {
      return text === undefined ? undefined : validateWorkspace(JSON.parse(text));
    },
    save(ws) {
      text = JSON.stringify(ws);
      return true;
    },
  };
}

/**
 * Boot recovery: the saved workspace made the shell throw. The raw payload is copied once to
 * `<key>.crash.bak` (best effort, never logged), then the app starts from a fresh workspace that
 * saves normally.
 */
export function createRecoveryPersistence(storage?: Storage): WorkspacePersistence {
  const base = createLocalStoragePersistence(storage);
  const s = storage ?? defaultStorage();
  try {
    const text = s?.getItem(WORKSPACE_STORAGE_KEY);
    if (text !== null && text !== undefined) s?.setItem(`${WORKSPACE_STORAGE_KEY}.crash.bak`, text);
  } catch {
    // The backup is best effort; the recovery still happens.
  }
  log.warn("workspace reset after a failed start");
  return { load: () => undefined, save: (ws) => base.save(ws) };
}
