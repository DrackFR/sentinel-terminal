// Chart colours and theme (SPEC-0008 §4.4.5; A2, audit §7 lesson / P-69).
//
// Every colour handed to Lightweight Charts (chart options, series, primitives,
// drawings and indicators) comes from this module. Design tokens are read with
// getComputedStyle(document.documentElement) and normalised to one of exactly two
// forms: six-digit lower-case hex, or the rgba-function form with ", " separators
// and an alpha of at most three decimals. Anything else normalises to null and the
// token falls back (series-k -> accent, *-fill -> line, others -> text).
//
// This file deliberately contains no colour literal: the pack's CI grep forbids
// hex and rgb-function literals in non-test sources, comments included.
import { getLogger } from "../../../telemetry/logger";

const log = getLogger("widgets.core");

// ---------------------------------------------------------------------------
// Normaliser
// ---------------------------------------------------------------------------

/** Opening of the rgba-function output form, built without a literal. */
const RGBA_OPEN = ["rgba", "("].join("");
const HASH = "#";

const HEX_BODY = /^[0-9a-f]+$/;
/** Function name + body; the name group admits the short and the alpha variant. */
const RGB_FN = /^(rgba?)\s*\(([^()]*)\)$/i;
const INT_CHANNEL = /^\d{1,3}$/;
const NUMBER = /^(?:\d+(?:\.\d+)?|\.\d+)$/;
const PERCENT = /^(?:\d+(?:\.\d+)?|\.\d+)%$/;

function formatAlpha(a: number): string {
  return String(Math.round(a * 1000) / 1000);
}

function rgbaOut(r: number, g: number, b: number, a: number): string {
  return `${RGBA_OPEN}${r}, ${g}, ${b}, ${formatAlpha(a)})`;
}

function parseChannel(text: string): number | null {
  if (!INT_CHANNEL.test(text)) return null;
  const v = Number(text);
  return v >= 0 && v <= 255 ? v : null;
}

function parseAlpha(text: string): number | null {
  if (PERCENT.test(text)) {
    const v = Number(text.slice(0, -1));
    return v >= 0 && v <= 100 ? v / 100 : null;
  }
  if (NUMBER.test(text)) {
    const v = Number(text);
    return v >= 0 && v <= 1 ? v : null;
  }
  return null;
}

function parseHex(body: string): string | null {
  const hex = body.toLowerCase();
  if (!HEX_BODY.test(hex)) return null;
  if (hex.length === 3) {
    let out = HASH;
    for (const ch of hex) out += ch + ch;
    return out;
  }
  if (hex.length === 6) return HASH + hex;
  if (hex.length === 8) {
    const r = parseInt(hex.slice(0, 2), 16);
    const g = parseInt(hex.slice(2, 4), 16);
    const b = parseInt(hex.slice(4, 6), 16);
    const a = parseInt(hex.slice(6, 8), 16) / 255;
    return rgbaOut(r, g, b, a);
  }
  // Four-digit hex and any other length are not in the §4.4.5 table.
  return null;
}

function parseRgbFunction(body: string): string | null {
  const inner = body.trim();
  if (inner === "") return null;
  let channels: string[];
  let alphaText: string | null = null;
  if (inner.includes(",")) {
    // Legacy comma syntax: r, g, b[, a]. A slash is not allowed here.
    if (inner.includes("/")) return null;
    const parts = inner.split(",").map((p) => p.trim());
    if (parts.length !== 3 && parts.length !== 4) return null;
    channels = parts.slice(0, 3);
    alphaText = parts.length === 4 ? (parts[3] ?? null) : null;
  } else {
    // Space syntax: r g b [/ a].
    const slash = inner.split("/");
    if (slash.length > 2) return null;
    const head = (slash[0] ?? "").trim();
    channels = head === "" ? [] : head.split(/\s+/);
    if (channels.length !== 3) return null;
    if (slash.length === 2) alphaText = (slash[1] ?? "").trim();
  }
  const r = parseChannel(channels[0] ?? "");
  const g = parseChannel(channels[1] ?? "");
  const b = parseChannel(channels[2] ?? "");
  if (r === null || g === null || b === null) return null;
  let a = 1;
  if (alphaText !== null) {
    const parsed = parseAlpha(alphaText);
    if (parsed === null) return null;
    a = parsed;
  }
  return rgbaOut(r, g, b, a);
}

/**
 * Normalises a CSS colour string to a form Lightweight Charts accepts:
 * six-digit lower-case hex, or the rgba-function form "(r, g, b, a)" with
 * a = String(Math.round(a*1000)/1000). Returns null for every other form
 * (colour mixing, var references, oklch, named colours, transparent,
 * out-of-range channels, empty input). The input is trimmed first.
 */
export function toChartColor(raw: string): string | null {
  const s = raw.trim();
  if (s === "") return null;
  if (s.startsWith(HASH)) return parseHex(s.slice(1));
  const m = RGB_FN.exec(s);
  if (m === null) return null;
  return parseRgbFunction(m[2] ?? "");
}

// ---------------------------------------------------------------------------
// CSS variable reading (colours and fonts)
// ---------------------------------------------------------------------------

function rootStyle(style?: CSSStyleDeclaration): CSSStyleDeclaration | null {
  if (style !== undefined) return style;
  if (typeof document === "undefined" || typeof getComputedStyle !== "function") return null;
  return getComputedStyle(document.documentElement);
}

/**
 * Reads one CSS custom property (e.g. "--font-ui", "--fs-micro") from the
 * computed style of <html> (or from `style` when given), trimmed. Returns ""
 * when the property is absent. Values pass through unchanged (no normalising).
 */
export function readCssVar(name: string, style?: CSSStyleDeclaration): string {
  const s = rootStyle(style);
  if (s === null) return "";
  return s.getPropertyValue(name).trim();
}

export interface ChartFont {
  /** The family list from the font variable, unchanged; null when absent. */
  readonly fontFamily: string | null;
  /** The size in CSS px when the size variable is a plain "<n>px" value; null otherwise. */
  readonly fontSize: number | null;
}

const PX = /^(\d+(?:\.\d+)?|\.\d+)px$/;

/**
 * Reads the chart font from design tokens (defaults: "--font-ui" and "--fs-micro",
 * the axis-tick size). A null member means "pass no option for it".
 */
export function readChartFont(opts?: {
  readonly familyVar?: string;
  readonly sizeVar?: string;
  readonly style?: CSSStyleDeclaration;
}): ChartFont {
  const style = rootStyle(opts?.style) ?? undefined;
  const family = readCssVar(opts?.familyVar ?? "--font-ui", style);
  const sizeText = readCssVar(opts?.sizeVar ?? "--fs-micro", style);
  const m = PX.exec(sizeText);
  const size = m === null ? null : Number(m[1]);
  return {
    fontFamily: family === "" ? null : family,
    fontSize: size !== null && Number.isFinite(size) && size > 0 ? size : null,
  };
}

// ---------------------------------------------------------------------------
// Palette
// ---------------------------------------------------------------------------

/** The §4.4.5 chart tokens, without the leading "--". */
export const CHART_TOKENS = [
  "bg",
  "surface",
  "line",
  "text",
  "text-muted",
  "accent",
  "up",
  "down",
  "up-fill",
  "down-fill",
  "series-1",
  "series-2",
  "series-3",
  "series-4",
  "series-5",
  "series-6",
  "series-7",
  "series-8",
] as const;

export type ChartToken = (typeof CHART_TOKENS)[number];

/** Token name (without "--") -> normalised colour, or null when unavailable. */
export type ChartPalette = Readonly<Record<ChartToken, string | null>>;

export interface ChartPaletteRead {
  readonly palette: ChartPalette;
  /** True when at least one token and its fallback both failed to normalise. */
  readonly unavailable: boolean;
}

/** The statement a chart shows when `unavailable` is true. */
export const THEME_UNAVAILABLE_TEXT = "Theme colours unavailable";

const TOKEN_SET: ReadonlySet<string> = new Set<string>(CHART_TOKENS);

/** The §4.4.5 fallback token of a chart token. */
export function fallbackToken(token: ChartToken): ChartToken {
  if (token.startsWith("series-")) return "accent";
  if (token.endsWith("-fill")) return "line";
  return "text";
}

/**
 * Reads every chart token through `toChartColor`. A token that normalises to
 * null takes its fallback token's normalised value; if that is also null the
 * entry stays null and `unavailable` is true. One warn per token per mount:
 * pass the mount's `warned` set (a fresh set is used when omitted). The log
 * record never contains the raw value.
 */
export function readChartPalette(opts?: {
  readonly warned?: Set<string>;
  readonly style?: CSSStyleDeclaration;
}): ChartPaletteRead {
  const style = rootStyle(opts?.style);
  const warned = opts?.warned ?? new Set<string>();
  const direct = new Map<ChartToken, string | null>();
  for (const t of CHART_TOKENS) {
    const raw = style === null ? "" : style.getPropertyValue(`--${t}`);
    direct.set(t, toChartColor(raw));
  }
  const out = {} as Record<ChartToken, string | null>;
  let unavailable = false;
  for (const t of CHART_TOKENS) {
    const own = direct.get(t) ?? null;
    if (own !== null) {
      out[t] = own;
      continue;
    }
    const fb = fallbackToken(t);
    const fbValue = fb === t ? null : (direct.get(fb) ?? null);
    out[t] = fbValue;
    if (fbValue === null) unavailable = true;
    if (!warned.has(t)) {
      warned.add(t);
      log.warn("chart theme variable is not a usable chart colour; using its fallback", {
        cssVar: `--${t}`,
        fallbackVar: `--${fb}`,
        fallbackUsable: fbValue !== null,
      });
    }
  }
  return { palette: out, unavailable };
}

/**
 * Resolves a stored drawing / indicator colour token name ("series-1",
 * "accent", "up-fill"; a leading "--" is accepted) against a palette.
 * Unknown names and unavailable tokens give null (pass no colour option).
 */
export function resolveColor(palette: ChartPalette, tokenName: string): string | null {
  const name = tokenName.startsWith("--") ? tokenName.slice(2) : tokenName;
  if (!TOKEN_SET.has(name)) return null;
  return palette[name as ChartToken];
}

// ---------------------------------------------------------------------------
// Theme watcher
// ---------------------------------------------------------------------------

export interface ThemeWatcher {
  /** Hidden: triggers only mark dirty. Visible again: one coalesced repaint if dirty. */
  setVisible(visible: boolean): void;
  /** Disconnects every observer and listener; no onRepaint call happens afterwards. */
  dispose(): void;
}

/** Event a theme switcher dispatches on `document` (SPEC-0020 cross-spec (a)). */
export const THEME_CHANGE_EVENT = "sentinel:themechange";

type FrameHandle = { readonly kind: "raf"; readonly id: number } | { readonly kind: "timeout"; readonly id: ReturnType<typeof setTimeout> };

function requestFrame(cb: () => void): FrameHandle {
  if (typeof globalThis.requestAnimationFrame === "function") {
    return { kind: "raf", id: globalThis.requestAnimationFrame(() => cb()) };
  }
  return { kind: "timeout", id: setTimeout(cb, 16) };
}

function cancelFrame(h: FrameHandle): void {
  if (h.kind === "raf") {
    if (typeof globalThis.cancelAnimationFrame === "function") globalThis.cancelAnimationFrame(h.id);
  } else {
    clearTimeout(h.id);
  }
}

/**
 * Watches the three theme-change triggers of §4.4.5 (attribute mutations of
 * <html> class / style / data-theme, the prefers-color-scheme media query,
 * and the "sentinel:themechange" document event) and calls `onRepaint` at
 * most once per animation frame. Starts visible.
 */
export function watchTheme(onRepaint: () => void): ThemeWatcher {
  let visible = true;
  let dirty = false;
  let disposed = false;
  let pending: FrameHandle | null = null;

  const flush = (): void => {
    pending = null;
    if (disposed) return;
    if (!visible) {
      dirty = true;
      return;
    }
    dirty = false;
    try {
      onRepaint();
    } catch (err) {
      log.error("chart theme repaint failed", { error: err instanceof Error ? err.message : String(err) });
    }
  };

  const schedule = (): void => {
    if (disposed || pending !== null) return;
    pending = requestFrame(flush);
  };

  const trigger = (): void => {
    if (disposed) return;
    if (!visible) {
      dirty = true;
      return;
    }
    schedule();
  };

  let observer: MutationObserver | null = null;
  const hasDocument = typeof document !== "undefined";
  if (hasDocument && typeof MutationObserver === "function") {
    observer = new MutationObserver(trigger);
    observer.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["class", "style", "data-theme"],
    });
  }

  let media: MediaQueryList | null = null;
  if (typeof globalThis.matchMedia === "function") {
    try {
      media = globalThis.matchMedia("(prefers-color-scheme: dark)");
    } catch {
      media = null;
    }
  }
  const onMedia = (): void => trigger();
  if (media !== null) {
    if (typeof media.addEventListener === "function") media.addEventListener("change", onMedia);
    else if (typeof media.addListener === "function") media.addListener(onMedia);
  }

  const onEvent = (): void => trigger();
  if (hasDocument) document.addEventListener(THEME_CHANGE_EVENT, onEvent);

  return {
    setVisible(v: boolean): void {
      if (disposed) return;
      visible = v;
      if (v && dirty) schedule();
    },
    dispose(): void {
      if (disposed) return;
      disposed = true;
      if (pending !== null) {
        cancelFrame(pending);
        pending = null;
      }
      observer?.disconnect();
      observer = null;
      if (media !== null) {
        if (typeof media.removeEventListener === "function") media.removeEventListener("change", onMedia);
        else if (typeof media.removeListener === "function") media.removeListener(onMedia);
        media = null;
      }
      if (hasDocument) document.removeEventListener(THEME_CHANGE_EVENT, onEvent);
    },
  };
}
