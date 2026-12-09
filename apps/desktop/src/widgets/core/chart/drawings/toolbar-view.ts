// Left drawing toolbar (SPEC-0008 §4.4 "Left drawing toolbar"): 32 px vertical rail with the 12 tools
// of DRAWING_TOOLS in order. Hairline ui-kit icons where one exists, else a short text glyph. The
// active tool gets the --accent-dim fill and an accent left rule; toggles (magnet, lock, hide) turn
// accent while on. Sub-tools open as a flyout ui-kit Menu (corner mark, or right click).
import { type IconName, type MenuItem, attachTooltip, icon, openMenu } from "../../../../ui";
import type { MagnetMode } from "./model";
import { DRAWING_TOOLS, type DrawingTool, MAGNET_SUBTOOL_HINTS, type ToolId } from "./tools";
import "./drawings.css";

export interface ToolbarState {
  /** The pointer tool in use (cursor, a drawing tool or zoom). */
  readonly activeTool: ToolId;
  /** The remembered sub-tool of each tool (the one a plain click activates). */
  readonly currentSub: Readonly<Partial<Record<ToolId, string>>>;
  readonly magnet: MagnetMode;
  readonly lockedAll: boolean;
  readonly hiddenAll: boolean;
  readonly hasSelection: boolean;
  readonly hasItems: boolean;
}

export interface ToolbarCallbacks {
  /** A plain click on a tool button. */
  activate(toolId: ToolId): void;
  /** A flyout entry was chosen. */
  choose(toolId: ToolId, subToolId: string): void;
}

export interface ToolbarView {
  readonly el: HTMLElement;
  update(state: ToolbarState): void;
  /** Opens the sub-tool flyout of a tool. */
  openFlyout(toolId: ToolId): void;
  /** Opens the "Remove all" confirmation Menu next to the Remove tool. */
  confirmRemoveAll(onConfirm: () => void): void;
  button(toolId: ToolId): HTMLButtonElement | undefined;
  /** Closes any open flyout. */
  closeMenus(): void;
  dispose(): void;
}

/** ui-kit icon when one fits, else a short text glyph. */
const GLYPHS: Readonly<Record<ToolId, { readonly icon?: IconName; readonly text?: string }>> = {
  cursor: { icon: "plus" },
  trend: { text: "╱" },
  channel: { text: "⫽" },
  fib: { text: "≡" },
  shapes: { text: "▭" },
  text: { text: "T" },
  measure: { text: "↕" },
  zoom: { icon: "zoom" },
  magnet: { text: "∩" },
  lock: { icon: "lock" },
  hide: { text: "◉" },
  remove: { icon: "close" },
};

/** Tools whose plain click activates a pointer mode (shown with the active fill). */
const MODE_TOOLS: ReadonlySet<ToolId> = new Set<ToolId>(["cursor", "trend", "channel", "fib", "shapes", "text", "measure", "zoom"]);
/** Separators after these tools, and a spacer before Remove (as in the prototype). */
const SEPARATE_AFTER: ReadonlySet<ToolId> = new Set<ToolId>(["text", "zoom"]);

function toolTip(t: DrawingTool): string {
  return `${t.label} (${t.shortcut})`;
}

export function createToolbarView(container: HTMLElement, cb: ToolbarCallbacks): ToolbarView {
  const root = document.createElement("div");
  root.className = "dl-toolbar";
  root.setAttribute("role", "toolbar");
  root.setAttribute("aria-orientation", "vertical");
  root.setAttribute("aria-label", "Drawing tools");
  const buttons = new Map<ToolId, HTMLButtonElement>();
  const glyphSlots = new Map<ToolId, HTMLElement>();
  const detach: (() => void)[] = [];
  let menu: { close(): void } | null = null;
  let state: ToolbarState | null = null;

  const closeMenus = (): void => {
    const m = menu;
    menu = null;
    m?.close();
  };

  const showMenu = (anchor: HTMLElement, items: readonly MenuItem[]): void => {
    closeMenus();
    const handle = openMenu(anchor, items, {
      placement: "right",
      onClose: () => {
        if (menu === handle) menu = null;
      },
    });
    menu = handle;
  };

  const flyoutItems = (t: DrawingTool): MenuItem[] => {
    const cur = state?.currentSub[t.id] ?? t.shortcutSubTool;
    return t.subTools.map((s): MenuItem => {
      let checked: boolean | undefined;
      let shortcut = s.shortcut;
      let disabled = false;
      let disabledReason: string | undefined;
      if (t.id === "magnet") {
        const mode = s.id.slice("magnet-".length) as MagnetMode;
        checked = state?.magnet === mode;
        if (mode !== "off") shortcut = MAGNET_SUBTOOL_HINTS[mode];
      } else if (t.id === "cursor" || (t.subTools.length > 1 && "kind" in s)) {
        checked = s.id === cur;
      }
      if (s.id === "remove-selected" && state?.hasSelection !== true) {
        disabled = true;
        disabledReason = "Select a drawing first";
      }
      if (s.id === "remove-all" && state?.hasItems !== true) {
        disabled = true;
        disabledReason = "No drawings on this chart";
      }
      return {
        id: s.id,
        label: s.label,
        ...(shortcut !== undefined ? { shortcut } : {}),
        ...(checked !== undefined ? { checked } : {}),
        ...(disabled ? { disabled } : {}),
        ...(disabledReason !== undefined ? { disabledReason } : {}),
        ...(s.id === "remove-all" ? { danger: true } : {}),
        onSelect: () => cb.choose(t.id, s.id),
      };
    });
  };

  const openFlyout = (id: ToolId): void => {
    const t = DRAWING_TOOLS.find((x) => x.id === id);
    const btn = buttons.get(id);
    if (t === undefined || btn === undefined) return;
    showMenu(btn, flyoutItems(t));
  };

  for (const t of DRAWING_TOOLS) {
    if (t.id === "remove") {
      const spacer = document.createElement("span");
      spacer.className = "dl-spacer";
      root.append(spacer);
    }
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "dl-tool";
    btn.dataset["tool"] = t.id;
    btn.setAttribute("aria-label", t.label);
    btn.setAttribute("aria-keyshortcuts", t.shortcut);
    const slot = document.createElement("span");
    slot.className = "dl-tool__glyph";
    const g = GLYPHS[t.id];
    if (g.icon !== undefined) slot.append(icon(g.icon, 14));
    else slot.textContent = g.text ?? t.label.slice(0, 1);
    btn.append(slot);
    glyphSlots.set(t.id, slot);
    const hasFlyout = t.subTools.length > 1;
    if (hasFlyout) {
      const more = document.createElement("span");
      more.className = "dl-tool__more";
      more.dataset["more"] = t.id;
      more.setAttribute("aria-hidden", "true");
      btn.append(more);
      btn.setAttribute("aria-haspopup", "menu");
    }
    const onClick = (ev: MouseEvent): void => {
      const target = ev.target as HTMLElement | null;
      if (t.id === "remove" || (hasFlyout && target !== null && target.closest(".dl-tool__more") !== null)) {
        openFlyout(t.id);
        return;
      }
      closeMenus();
      cb.activate(t.id);
    };
    const onContext = (ev: MouseEvent): void => {
      if (!hasFlyout) return;
      ev.preventDefault();
      openFlyout(t.id);
    };
    btn.addEventListener("click", onClick);
    btn.addEventListener("contextmenu", onContext);
    detach.push(() => {
      btn.removeEventListener("click", onClick);
      btn.removeEventListener("contextmenu", onContext);
    });
    detach.push(attachTooltip(btn, toolTip(t)));
    buttons.set(t.id, btn);
    root.append(btn);
    if (SEPARATE_AFTER.has(t.id)) {
      const sep = document.createElement("span");
      sep.className = "dl-sep";
      sep.setAttribute("role", "separator");
      root.append(sep);
    }
  }
  container.append(root);

  const update = (next: ToolbarState): void => {
    state = next;
    for (const t of DRAWING_TOOLS) {
      const btn = buttons.get(t.id);
      if (btn === undefined) continue;
      const active = MODE_TOOLS.has(t.id) && next.activeTool === t.id;
      const on =
        (t.id === "magnet" && next.magnet !== "off") ||
        (t.id === "lock" && next.lockedAll) ||
        (t.id === "hide" && next.hiddenAll);
      btn.classList.toggle("is-active", active);
      btn.classList.toggle("is-on", on);
      if (MODE_TOOLS.has(t.id)) btn.setAttribute("aria-pressed", active ? "true" : "false");
      else if (t.id !== "remove") btn.setAttribute("aria-pressed", on ? "true" : "false");
    }
    const lockSlot = glyphSlots.get("lock");
    if (lockSlot !== undefined) {
      const want: IconName = next.lockedAll ? "lock" : "unlock";
      if (lockSlot.dataset["icon"] !== want) {
        lockSlot.dataset["icon"] = want;
        lockSlot.replaceChildren(icon(want, 14));
      }
    }
    const hideSlot = glyphSlots.get("hide");
    if (hideSlot !== undefined) hideSlot.textContent = next.hiddenAll ? "○" : "◉";
  };

  return {
    el: root,
    update,
    openFlyout,
    confirmRemoveAll(onConfirm: () => void): void {
      const btn = buttons.get("remove");
      if (btn === undefined) return;
      showMenu(btn, [
        { section: "Remove all drawings?" },
        { id: "confirm-remove-all", label: "Remove all", danger: true, onSelect: onConfirm },
        { id: "cancel-remove-all", label: "Cancel", onSelect: () => undefined },
      ]);
    },
    button: (id: ToolId) => buttons.get(id),
    closeMenus,
    dispose(): void {
      closeMenus();
      for (const d of detach.splice(0)) d();
      root.remove();
      buttons.clear();
      glyphSlots.clear();
    },
  };
}
