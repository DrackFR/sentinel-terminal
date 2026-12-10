// Appearance engine (Settings > Appearance): applies the colour theme, user themes, font roles, widget style,
// corners and tab shape to <html>, persists the prefs through the host (`user.state` ns `appearance`, Rule S4;
// a localStorage mirror lets the first paint use them before the host answers) and keeps every window of the app
// (main and detached Launchpads) in step through a Rust-owned event (Rule S4: `broadcast_appearance`).
//
// Everything keys off <html>: data-theme (built-in theme or a user theme's base), inline --token overrides for a
// user theme, --font-<role> for the font roles, data-widget-style / data-corners / data-tab-shape. CSS restyles
// by itself; canvas code reads tokens when it draws, so after a change the token cache is cleared and
// `sentinel:themechange` is dispatched (charts repaint through their theme watcher).
import type { UserStateStore } from "../registry/contracts";
import "./appearance.css";
import { getLogger } from "../telemetry/logger";
import { clearTokenCache } from "../ui/tokens";
import { COLOR_KEYS, normalizeHex, themeTokens, type BaseColors, type ColorKey } from "./derive";
import { dropFontFile, familyFor, markAllStale, markStale, pruneFaces, storeFontFile } from "./fonts";
import {
  APPEARANCE_KEY,
  APPEARANCE_NS,
  FONT_ROLES,
  defaultPrefs,
  isBuiltinTheme,
  parsePrefs,
  serializePrefs,
  type AppearancePrefs,
  type BuiltinTheme,
  type FontRole,
  type UserTheme,
} from "./prefs";

export * from "./prefs";
export { EDITABLE_COLORS, type BaseColors, type ColorKey } from "./derive";
export { fontAvailable, MAX_FONT_BYTES } from "./fonts";

const log = getLogger("appearance");

/** localStorage mirror (same key the host user-state adapter keeps): `sentinel.v1.<ns>.<key>`. */
export const LOCAL_KEY = `sentinel.v1.${APPEARANCE_NS}.${APPEARANCE_KEY}`;
/** Window event after the appearance changed here or in another window (detail: the prefs). */
export const APPEARANCE_CHANGED = "sentinel:appearance";
/** Document event the chart theme watchers listen to. */
const THEME_CHANGE_EVENT = "sentinel:themechange";

/** Payload of the Rust `broadcast_appearance` command and its `sentinel:appearance-changed` event. */
export interface AppearanceEvent {
  sourceWindow: string;
  prefsJson: string;
  fontsChanged: boolean;
}

/** Cross-window transport (desktop app only): broadcast through Rust, listen to the Rust event. */
export interface AppearanceTransport {
  /** This window's label (events it sent itself are ignored). */
  readonly windowId: string;
  broadcast(event: AppearanceEvent): Promise<void>;
  listen(handler: (event: AppearanceEvent) => void): () => void;
}

let prefs: AppearancePrefs = defaultPrefs();
let store: UserStateStore | undefined;
let transport: AppearanceTransport | undefined;
let unlisten: (() => void) | undefined;
let applied: string[] = [];
let fontSeq = 0;
const listeners = new Set<(p: AppearancePrefs) => void>();

/** Fallback for an unreadable token (built without a colour literal). */
const BLACK = `#${"0".repeat(6)}`;

const root = (): HTMLElement => document.documentElement;

function localGet(): string | null {
  try {
    return globalThis.localStorage?.getItem(LOCAL_KEY) ?? null;
  } catch {
    return null;
  }
}

function localPut(json: string): void {
  try {
    globalThis.localStorage?.setItem(LOCAL_KEY, json);
  } catch {
    // storage unavailable: the host copy still holds it
  }
}

/** A deep copy of the current prefs. */
export function getAppearance(): AppearancePrefs {
  return parsePrefs(serializePrefs(prefs));
}

export function onAppearanceChange(fn: (p: AppearancePrefs) => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

function setAttr(name: string, value: string | undefined): void {
  if (value === undefined) delete root().dataset[name];
  else root().dataset[name] = value;
}

function applyColors(p: AppearancePrefs): void {
  const style = root().style;
  for (const name of applied) style.removeProperty(name);
  applied = [];
  const user = p.userThemes.find((u) => u.id === p.theme);
  const base = user?.base ?? (isBuiltinTheme(p.theme) ? p.theme : "dark");
  setAttr("theme", base === "dark" ? undefined : base);
  if (user !== undefined) {
    for (const [name, value] of Object.entries(themeTokens(user.colors))) {
      style.setProperty(name, value);
      applied.push(name);
    }
  }
}

function applyAttrs(p: AppearancePrefs): void {
  setAttr("widgetStyle", p.widgetStyle === "standard" ? undefined : p.widgetStyle);
  setAttr("corners", p.corners === "default" ? undefined : p.corners);
  setAttr("tabShape", p.tabShape === "underline" ? undefined : p.tabShape);
}

async function applyFonts(p: AppearancePrefs): Promise<void> {
  const seq = ++fontSeq;
  const fams = await Promise.all(FONT_ROLES.map(async ([role]) => [role, await familyFor(role, p.fonts[role])] as const));
  if (seq !== fontSeq) return; // a newer change applies instead
  // An unset role drops its override, so tokens.css's empty --font-<role> applies (inherit).
  for (const [role, fam] of fams) {
    if (fam === "") root().style.removeProperty(`--font-${role}`);
    else root().style.setProperty(`--font-${role}`, fam);
  }
  pruneFaces(p.fonts);
  announce();
}

function announce(): void {
  clearTokenCache();
  document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
  window.dispatchEvent(new CustomEvent(APPEARANCE_CHANGED, { detail: getAppearance() }));
  for (const fn of listeners) fn(getAppearance());
}

/** Applies `p` now: colours and attributes synchronously, fonts when their files are loaded. */
function apply(p: AppearancePrefs): Promise<void> {
  applyColors(p);
  applyAttrs(p);
  announce();
  return applyFonts(p);
}

function adopt(json: string, fontsChanged: boolean): Promise<void> {
  prefs = parsePrefs(json);
  localPut(serializePrefs(prefs));
  if (fontsChanged) markAllStale();
  return apply(prefs);
}

/**
 * Applies the stored appearance and starts following other windows. Colours apply before this returns (from the
 * local mirror); the host copy, when it differs, then wins. The promise settles when the fonts are applied.
 */
export function initAppearance(opts: { store?: UserStateStore | undefined; transport?: AppearanceTransport | undefined } = {}): Promise<void> {
  store = opts.store;
  prefs = parsePrefs(localGet());
  const first = apply(prefs);
  unlisten?.();
  transport = opts.transport;
  const own = transport?.windowId;
  unlisten = transport?.listen((ev) => {
    if (ev.sourceWindow !== own && typeof ev.prefsJson === "string") void adopt(ev.prefsJson, ev.fontsChanged === true);
  });
  const fromHost =
    store === undefined
      ? Promise.resolve()
      : store.get(APPEARANCE_NS, APPEARANCE_KEY).then(
          (json) => {
            if (json !== undefined && serializePrefs(parsePrefs(json)) !== serializePrefs(prefs)) return adopt(json, false);
            return undefined;
          },
          () => log.warn("appearance prefs kept locally"),
        );
  return Promise.all([first, fromHost]).then(() => undefined);
}

/** Changes the prefs, applies them here, saves them on the host and tells the other windows. */
export async function updateAppearance(mutate: (p: AppearancePrefs) => void, opts: { fontsChanged?: boolean } = {}): Promise<void> {
  const next = getAppearance();
  mutate(next);
  prefs = parsePrefs(serializePrefs(next));
  const json = serializePrefs(prefs);
  localPut(json);
  if (transport !== undefined) {
    transport.broadcast({ sourceWindow: transport.windowId, prefsJson: json, fontsChanged: opts.fontsChanged === true }).catch(() => {
      log.warn("appearance broadcast failed");
    });
  }
  const applying = apply(prefs);
  if (store !== undefined) {
    try {
      await store.put(APPEARANCE_NS, APPEARANCE_KEY, json);
    } catch {
      log.warn("appearance prefs kept locally");
    }
  }
  await applying;
}

// ---- themes ------------------------------------------------------------------------------------------------------

/** The base colours of a built-in theme, read from tokens.css (the theme is switched for the read only). */
export function builtinColors(id: BuiltinTheme): BaseColors {
  const el = root();
  const style = el.style;
  const saved = applied.map((n) => [n, style.getPropertyValue(n)] as const);
  for (const [n] of saved) style.removeProperty(n);
  const savedTheme = el.dataset["theme"];
  if (id === "dark") delete el.dataset["theme"];
  else el.dataset["theme"] = id;
  const cs = getComputedStyle(el);
  const out = {} as BaseColors;
  for (const k of COLOR_KEYS) out[k] = normalizeHex(cs.getPropertyValue(`--${k}`)) ?? BLACK;
  if (savedTheme === undefined) delete el.dataset["theme"];
  else el.dataset["theme"] = savedTheme;
  for (const [n, v] of saved) style.setProperty(n, v);
  return out;
}

function colorsOf(id: string): { base: BuiltinTheme; colors: BaseColors } {
  const user = prefs.userThemes.find((u) => u.id === id);
  if (user !== undefined) return { base: user.base, colors: { ...user.colors } };
  const base = isBuiltinTheme(id) ? id : "dark";
  return { base, colors: builtinColors(base) };
}

export function themeName(id: string): string {
  return prefs.userThemes.find((u) => u.id === id)?.name ?? id;
}

export function selectTheme(id: string): Promise<void> {
  return updateAppearance((p) => {
    p.theme = id;
  });
}

/** Copies a theme (built-in or user) into a new user theme and selects it; returns its id. */
export async function duplicateTheme(fromId: string, name?: string): Promise<string> {
  const { base, colors } = colorsOf(fromId);
  const id = `user-${Date.now().toString(36)}-${Math.floor(Math.random() * 1e6).toString(36)}`;
  const label = name ?? `${prefs.userThemes.find((u) => u.id === fromId)?.name ?? builtinLabel(fromId)} copy`;
  const theme: UserTheme = { id, name: label.slice(0, 60), base, colors };
  await updateAppearance((p) => {
    p.userThemes.push(theme);
    p.theme = id;
  });
  return id;
}

function builtinLabel(id: string): string {
  return id.charAt(0).toUpperCase() + id.slice(1);
}

export function deleteTheme(id: string): Promise<void> {
  return updateAppearance((p) => {
    const gone = p.userThemes.find((u) => u.id === id);
    p.userThemes = p.userThemes.filter((u) => u.id !== id);
    if (p.theme === id) p.theme = gone?.base ?? "dark";
  });
}

export function renameTheme(id: string, name: string): Promise<void> {
  return updateAppearance((p) => {
    const u = p.userThemes.find((t) => t.id === id);
    if (u !== undefined && name.trim() !== "") u.name = name.trim().slice(0, 60);
  });
}

export function setThemeColor(id: string, key: ColorKey, value: string): Promise<void> {
  const hex = normalizeHex(value);
  if (hex === null) return Promise.resolve();
  return updateAppearance((p) => {
    const u = p.userThemes.find((t) => t.id === id);
    if (u !== undefined) u.colors[key] = hex;
  });
}

/** A user theme's colours back to those of the built-in theme it came from. */
export function resetThemeColors(id: string): Promise<void> {
  const u = prefs.userThemes.find((t) => t.id === id);
  if (u === undefined) return Promise.resolve();
  const colors = builtinColors(u.base);
  return updateAppearance((p) => {
    const t = p.userThemes.find((x) => x.id === id);
    if (t !== undefined) t.colors = colors;
  });
}

// ---- fonts -------------------------------------------------------------------------------------------------------

export async function useSystemFont(role: FontRole, name: string): Promise<void> {
  const n = name.replace(/["\\]/g, "").trim();
  if (prefs.fonts[role]?.source === "file") await dropFontFile(role);
  await updateAppearance(
    (p) => {
      if (n === "") delete p.fonts[role];
      else p.fonts[role] = { source: "system", name: n };
    },
    { fontsChanged: true },
  );
}

export async function useFontFile(role: FontRole, file: File): Promise<void> {
  await storeFontFile(role, file);
  await updateAppearance(
    (p) => {
      p.fonts[role] = { source: "file", name: file.name };
    },
    { fontsChanged: true },
  );
}

export async function resetFont(role: FontRole): Promise<void> {
  await dropFontFile(role);
  markStale(role);
  await updateAppearance(
    (p) => {
      delete p.fonts[role];
    },
    { fontsChanged: true },
  );
}

export async function resetAllFonts(): Promise<void> {
  for (const [role] of FONT_ROLES) await dropFontFile(role);
  await updateAppearance(
    (p) => {
      p.fonts = {};
    },
    { fontsChanged: true },
  );
}

/** Test seam: forget the module state (store, transport, applied overrides). */
export function resetAppearanceForTests(): void {
  unlisten?.();
  unlisten = undefined;
  transport = undefined;
  store = undefined;
  prefs = defaultPrefs();
  applied = [];
  listeners.clear();
}
