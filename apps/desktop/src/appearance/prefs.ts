// Appearance preferences (Settings > Appearance): colour theme, user themes, a font per text role, widget style,
// corners and tab shape. Persisted by the host (Rule S4) in `user.state` namespace `appearance`, key `prefs`;
// font *files* stay in this machine's IndexedDB (appearance/fonts.ts), the prefs only name them.
import { COLOR_KEYS, normalizeHex, type BaseColors } from "./derive";

export const APPEARANCE_NS = "appearance";
export const APPEARANCE_KEY = "prefs";

export const BUILTIN_THEMES = [
  ["dark", "Dark (v2)", "Black ground, grey panels, mono type: the default."],
  ["classic", "Classic blue", "The UI 2.0 look: near-black panels and the cool blue accent."],
  ["amber", "Amber", "Amber text on black, a classic terminal."],
  ["contrast", "High contrast", "Pure black, white text and brighter lines."],
  ["light", "Light", "Dark text on a light ground."],
] as const;
export type BuiltinTheme = (typeof BUILTIN_THEMES)[number][0];

export const FONT_ROLES = [
  ["body", "Default text", "Everything not listed below."],
  ["head", "Headings", "Title bars, tabs, menus and table headers."],
  ["num", "Numbers", "Table cells and figures."],
  ["cmd", "Command line", "The command bar and input fields."],
  ["fixed", "Fixed", "Code, SQL and keys."],
  ["prose", "Reading", "News, descriptions and AI answers."],
] as const;
export type FontRole = (typeof FONT_ROLES)[number][0];

export type RoleFont = { source: "system"; name: string } | { source: "file"; name: string };

export interface UserTheme {
  id: string;
  name: string;
  /** Built-in theme it was duplicated from (keeps its colour scheme and anything not edited). */
  base: BuiltinTheme;
  colors: BaseColors;
}

export type WidgetStyle = "standard" | "quiet" | "sheet";
export type Corners = "default" | "square" | "round";
export type TabShape = "underline" | "filled" | "boxed";

export interface AppearancePrefs {
  v: 1;
  /** A built-in theme id or a user theme id (`user-…`). */
  theme: string;
  userThemes: UserTheme[];
  fonts: Partial<Record<FontRole, RoleFont>>;
  widgetStyle: WidgetStyle;
  corners: Corners;
  tabShape: TabShape;
}

export function defaultPrefs(): AppearancePrefs {
  return { v: 1, theme: "dark", userThemes: [], fonts: {}, widgetStyle: "standard", corners: "default", tabShape: "underline" };
}

const BUILTIN_IDS = new Set<string>(BUILTIN_THEMES.map(([id]) => id));
const ROLE_IDS = new Set<string>(FONT_ROLES.map(([id]) => id));

export function isBuiltinTheme(id: string): id is BuiltinTheme {
  return BUILTIN_IDS.has(id);
}

function pick<T extends string>(v: unknown, allowed: readonly T[], fallback: T): T {
  return typeof v === "string" && (allowed as readonly string[]).includes(v) ? (v as T) : fallback;
}

function cleanName(v: unknown, max: number): string {
  return typeof v === "string" ? v.replace(/[\u0000-\u001f"\\]/g, "").trim().slice(0, max) : "";
}

function cleanColors(v: unknown): BaseColors | null {
  if (v === null || typeof v !== "object") return null;
  const out: Partial<BaseColors> = {};
  for (const k of COLOR_KEYS) {
    const raw = (v as Record<string, unknown>)[k];
    const hex = typeof raw === "string" ? normalizeHex(raw) : null;
    if (hex === null) return null;
    out[k] = hex;
  }
  return out as BaseColors;
}

/** Parses stored JSON into valid prefs; anything malformed falls back field by field to the defaults. */
export function parsePrefs(json: string | undefined | null): AppearancePrefs {
  const d = defaultPrefs();
  if (json === undefined || json === null || json === "") return d;
  let raw: unknown;
  try {
    raw = JSON.parse(json);
  } catch {
    return d;
  }
  if (raw === null || typeof raw !== "object") return d;
  const r = raw as Record<string, unknown>;
  const userThemes: UserTheme[] = [];
  if (Array.isArray(r["userThemes"])) {
    for (const t of r["userThemes"].slice(0, 50)) {
      if (t === null || typeof t !== "object") continue;
      const o = t as Record<string, unknown>;
      const id = typeof o["id"] === "string" && /^user-[a-z0-9-]{1,40}$/.test(o["id"]) ? o["id"] : "";
      const colors = cleanColors(o["colors"]);
      if (id === "" || colors === null || userThemes.some((u) => u.id === id)) continue;
      userThemes.push({ id, name: cleanName(o["name"], 60) || "My theme", base: pick(o["base"], [...BUILTIN_IDS] as BuiltinTheme[], "dark"), colors });
    }
  }
  const fonts: Partial<Record<FontRole, RoleFont>> = {};
  if (r["fonts"] !== null && typeof r["fonts"] === "object") {
    for (const [role, f] of Object.entries(r["fonts"] as Record<string, unknown>)) {
      if (!ROLE_IDS.has(role) || f === null || typeof f !== "object") continue;
      const o = f as Record<string, unknown>;
      const name = cleanName(o["name"], 120);
      if (name === "" || (o["source"] !== "system" && o["source"] !== "file")) continue;
      fonts[role as FontRole] = { source: o["source"], name };
    }
  }
  const theme = typeof r["theme"] === "string" && (isBuiltinTheme(r["theme"]) || userThemes.some((u) => u.id === r["theme"])) ? r["theme"] : d.theme;
  return {
    v: 1,
    theme,
    userThemes,
    fonts,
    widgetStyle: pick(r["widgetStyle"], ["standard", "quiet", "sheet"], d.widgetStyle),
    corners: pick(r["corners"], ["default", "square", "round"], d.corners),
    tabShape: pick(r["tabShape"], ["underline", "filled", "boxed"], d.tabShape),
  };
}

export function serializePrefs(p: AppearancePrefs): string {
  return JSON.stringify(p);
}
