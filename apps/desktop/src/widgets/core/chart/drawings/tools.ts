// Left drawing toolbar tool table (SPEC-0008 §4.4). Pure data + shortcut resolution.
import type { MagnetMode } from "./model";
import type { DrawingKind } from "./types";

export type ToolId =
  | "cursor"
  | "trend"
  | "channel"
  | "fib"
  | "shapes"
  | "text"
  | "measure"
  | "zoom"
  | "magnet"
  | "lock"
  | "hide"
  | "remove";

export type ToolAction =
  | "cursor-cross"
  | "cursor-dot"
  | "cursor-arrow"
  | "zoom-box"
  | "zoom-reset"
  | "magnet-off"
  | "magnet-weak"
  | "magnet-strong"
  | "lock-toggle"
  | "hide-toggle"
  | "remove-selected"
  | "remove-all";

/** A flyout entry: either a drawing kind to place, or an action. */
export type SubTool =
  | { readonly id: string; readonly label: string; readonly kind: DrawingKind; readonly shortcut?: string }
  | { readonly id: string; readonly label: string; readonly action: ToolAction; readonly shortcut?: string };

export interface DrawingTool {
  /** 1-based position, top to bottom. */
  readonly order: number;
  readonly id: ToolId;
  readonly label: string;
  readonly subTools: readonly SubTool[];
  /** Display shortcut, e.g. "Alt+V"; "Delete" for Remove. */
  readonly shortcut: string;
  /** Sub-tool selected by the tool shortcut; null = the tool's cycle (Magnet: Off → Weak → Strong). */
  readonly shortcutSubTool: string | null;
  /** Hairline icon hint for the toolbar renderer. */
  readonly icon: string;
}

export const DRAWING_TOOLS: readonly DrawingTool[] = [
  {
    order: 1,
    id: "cursor",
    label: "Cursor",
    subTools: [
      { id: "cursor-cross", label: "Cross", action: "cursor-cross" },
      { id: "cursor-dot", label: "Dot", action: "cursor-dot" },
      { id: "cursor-arrow", label: "Arrow", action: "cursor-arrow" },
    ],
    shortcut: "Alt+V",
    shortcutSubTool: "cursor-cross",
    icon: "crosshair",
  },
  {
    order: 2,
    id: "trend",
    label: "Trend line",
    subTools: [
      { id: "trend", label: "Trend line", kind: "trend", shortcut: "Alt+T" },
      { id: "ray", label: "Ray", kind: "ray" },
      { id: "extended", label: "Extended line", kind: "extended" },
      { id: "hline", label: "Horizontal line", kind: "hline", shortcut: "Alt+H" },
      { id: "hray", label: "Horizontal ray", kind: "hray" },
      { id: "vline", label: "Vertical line", kind: "vline" },
    ],
    shortcut: "Alt+T",
    shortcutSubTool: "trend",
    icon: "trend-line",
  },
  {
    order: 3,
    id: "channel",
    label: "Channel",
    subTools: [{ id: "channel", label: "Parallel channel", kind: "channel" }],
    shortcut: "Alt+P",
    shortcutSubTool: "channel",
    icon: "parallel-channel",
  },
  {
    order: 4,
    id: "fib",
    label: "Fibonacci",
    subTools: [
      { id: "fib-retracement", label: "Retracement", kind: "fib-retracement" },
      { id: "fib-extension", label: "Extension", kind: "fib-extension" },
    ],
    shortcut: "Alt+F",
    shortcutSubTool: "fib-retracement",
    icon: "fibonacci",
  },
  {
    order: 5,
    id: "shapes",
    label: "Shapes",
    subTools: [
      { id: "rect", label: "Rectangle", kind: "rect" },
      { id: "ellipse", label: "Ellipse", kind: "ellipse" },
      { id: "triangle", label: "Triangle", kind: "triangle" },
      { id: "path", label: "Path", kind: "path" },
    ],
    shortcut: "Alt+R",
    shortcutSubTool: "rect",
    icon: "rectangle",
  },
  {
    order: 6,
    id: "text",
    label: "Text",
    subTools: [
      { id: "text", label: "Text", kind: "text" },
      { id: "price-note", label: "Price note", kind: "price-note" },
    ],
    shortcut: "Alt+X",
    shortcutSubTool: "text",
    icon: "text",
  },
  {
    order: 7,
    id: "measure",
    label: "Measure",
    subTools: [{ id: "measure", label: "Price/date range", kind: "measure" }],
    shortcut: "Alt+M",
    shortcutSubTool: "measure",
    icon: "ruler",
  },
  {
    order: 8,
    id: "zoom",
    label: "Zoom",
    subTools: [
      { id: "zoom-box", label: "Box zoom in", action: "zoom-box" },
      { id: "zoom-reset", label: "Reset zoom", action: "zoom-reset" },
    ],
    shortcut: "Alt+Z",
    shortcutSubTool: "zoom-box",
    icon: "zoom-in",
  },
  {
    order: 9,
    id: "magnet",
    label: "Magnet",
    subTools: [
      { id: "magnet-off", label: "Off", action: "magnet-off" },
      { id: "magnet-weak", label: "Weak", action: "magnet-weak" },
      { id: "magnet-strong", label: "Strong", action: "magnet-strong" },
    ],
    shortcut: "Alt+G",
    shortcutSubTool: null,
    icon: "magnet",
  },
  {
    order: 10,
    id: "lock",
    label: "Lock",
    subTools: [{ id: "lock-toggle", label: "Lock / unlock all drawings", action: "lock-toggle" }],
    shortcut: "Alt+L",
    shortcutSubTool: "lock-toggle",
    icon: "lock",
  },
  {
    order: 11,
    id: "hide",
    label: "Hide",
    subTools: [{ id: "hide-toggle", label: "Show / hide all drawings", action: "hide-toggle" }],
    shortcut: "Alt+D",
    shortcutSubTool: "hide-toggle",
    icon: "eye",
  },
  {
    order: 12,
    id: "remove",
    label: "Remove",
    subTools: [
      { id: "remove-selected", label: "Remove selected", action: "remove-selected", shortcut: "Delete" },
      { id: "remove-all", label: "Remove all", action: "remove-all" },
    ],
    shortcut: "Delete",
    shortcutSubTool: "remove-selected",
    icon: "trash",
  },
];

/** Magnet tooltip wording for the Weak radius. */
export const MAGNET_SUBTOOL_HINTS: Readonly<Record<MagnetMode, string>> = {
  off: "Off",
  weak: "Snap within 8 px",
  strong: "Always snap to O/H/L/C",
};

/** Magnet cycle for Alt+G: Off → Weak → Strong → Off. */
export function nextMagnetMode(mode: MagnetMode): MagnetMode {
  return mode === "off" ? "weak" : mode === "weak" ? "strong" : "off";
}

export interface ToolKeyLike {
  readonly altKey: boolean;
  readonly key: string;
  readonly code: string;
  readonly ctrlKey?: boolean;
  readonly metaKey?: boolean;
  readonly shiftKey?: boolean;
}

export interface ToolShortcutHit {
  readonly toolId: ToolId;
  /** Sub-tool id, or null for the tool's cycle (Magnet). */
  readonly subToolId: string | null;
}

const ALT_LETTERS: Readonly<Record<string, ToolShortcutHit>> = {
  V: { toolId: "cursor", subToolId: "cursor-cross" },
  T: { toolId: "trend", subToolId: "trend" },
  H: { toolId: "trend", subToolId: "hline" },
  P: { toolId: "channel", subToolId: "channel" },
  F: { toolId: "fib", subToolId: "fib-retracement" },
  R: { toolId: "shapes", subToolId: "rect" },
  X: { toolId: "text", subToolId: "text" },
  M: { toolId: "measure", subToolId: "measure" },
  Z: { toolId: "zoom", subToolId: "zoom-box" },
  G: { toolId: "magnet", subToolId: null },
  L: { toolId: "lock", subToolId: "lock-toggle" },
  D: { toolId: "hide", subToolId: "hide-toggle" },
};

/**
 * Resolves a key event to a tool. Alt+letter (no Ctrl/Meta/Shift) uses the physical `code`
 * ("KeyV") first, then `key`, so layouts where Alt changes the character still work.
 * Delete or Backspace without modifiers → Remove selected. Anything else → null.
 */
export function resolveToolShortcut(ev: ToolKeyLike): ToolShortcutHit | null {
  if (ev.ctrlKey === true || ev.metaKey === true || ev.shiftKey === true) return null;
  if (ev.altKey) {
    const fromCode = /^Key([A-Z])$/.exec(ev.code)?.[1];
    const letter = fromCode ?? (ev.key.length === 1 ? ev.key.toUpperCase() : "");
    return ALT_LETTERS[letter] ?? null;
  }
  if (ev.key === "Delete" || ev.key === "Backspace") return { toolId: "remove", subToolId: "remove-selected" };
  return null;
}
