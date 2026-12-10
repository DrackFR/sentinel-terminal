// Launchpad toolbar (28px, SPEC-0020 §4.5), exactly as screens/01-launchpad.html:
//   Save screen · Screens ▾ | + Add component | ↶ ↷ | Page n of k ▾ | Lock layout · Snap 8px
//   ··· Desktop 16:9 ▾ · 100% ▾ | n panels
// plus the WS launchpad control panel body (one compact 30px row) built from the same actions.
import { type IconName, icon } from "../ui/icons";
import { openMenu } from "../ui/Menu";
import { attachTooltip } from "../ui/Tooltip";
import { PRESETS, type PresetId } from "./layout";
import { ZOOM_STEPS, zoomLabel } from "./LaunchpadView";
import type { WorkspaceModel } from "./workspace";

export interface ToolbarActions {
  readonly ws: WorkspaceModel;
  saveScreen(anchor: HTMLElement): void;
  openScreens(anchor: HTMLElement): void;
  addComponent(anchor: HTMLElement): void;
  openPageMenu(anchor: HTMLElement): void;
  /** Saved workspaces kept by the data host (batch F); absent on the demo / mock path. */
  openWorkspaces?(anchor: HTMLElement): void;
}

function tbtn(label: string | undefined, iconName: IconName | undefined, opts: { chevron?: boolean; className?: string; aria?: string } = {}): HTMLButtonElement {
  const b = document.createElement("button");
  b.type = "button";
  b.className = `tbtn${opts.className !== undefined ? ` ${opts.className}` : ""}`;
  if (iconName !== undefined) b.append(icon(iconName, 12));
  if (label !== undefined) {
    const s = document.createElement("span");
    s.className = "tbtn__label";
    s.textContent = label;
    b.append(s);
  }
  if (opts.chevron === true) b.append(icon("chevron-down", 10));
  if (opts.aria !== undefined) b.setAttribute("aria-label", opts.aria);
  return b;
}

function vsep(): HTMLElement {
  const s = document.createElement("span");
  s.className = "vsep";
  return s;
}

function setLabel(b: HTMLButtonElement, text: string): void {
  const s = b.querySelector(".tbtn__label");
  if (s !== null && s.textContent !== text) s.textContent = text;
}

/** Toolbar label of the page preset (prototype 01: "Desktop 16:9", prototype 02: "Ultrawide 32:9"). */
const PRESET_BUTTON_LABEL: Readonly<Record<PresetId, string>> = { "16:9": "Desktop 16:9", "32:9": "Ultrawide 32:9" };

/** Desktop ▾: tile presets, then Cascade panels (A1). */
export function openDesktopMenu(anchor: HTMLElement, ws: WorkspaceModel): { close(): void } {
  const layout = ws.activePage.layout;
  const locked = layout.locked;
  const reason = "Unlock the layout first";
  return openMenu(
    anchor,
    [
      ...(Object.keys(PRESETS) as PresetId[]).map((id) => ({
        id: `preset:${id}`,
        label: PRESETS[id].label,
        icon: "desktop" as const,
        checked: layout.preset.id === id,
        disabled: locked,
        disabledReason: reason,
        onSelect: () => {
          layout.tile(id);
        },
      })),
      { separator: true as const },
      { id: "cascade", label: "Cascade panels", icon: "layout" as const, disabled: locked || layout.panels.length === 0, disabledReason: reason, onSelect: () => void layout.cascade() },
    ],
    { width: 200, focusId: `preset:${layout.preset.id}` },
  );
}

/** Zoom ▾: Fit, 85% … 150%. */
export function openZoomMenu(anchor: HTMLElement, ws: WorkspaceModel): { close(): void } {
  const layout = ws.activePage.layout;
  return openMenu(
    anchor,
    ZOOM_STEPS.map((z) => ({ id: `zoom:${z}`, label: zoomLabel(z), checked: layout.zoom === z, onSelect: () => layout.setZoom(z) })),
    { width: 120, focusId: `zoom:${layout.zoom}` },
  );
}

export class LaunchpadToolbar {
  readonly el: HTMLElement;
  readonly addButton: HTMLButtonElement;
  private readonly undoBtn: HTMLButtonElement;
  private readonly redoBtn: HTMLButtonElement;
  private readonly pageBtn: HTMLButtonElement;
  private readonly pageMeta: HTMLElement;
  private readonly lockBtn: HTMLButtonElement;
  private readonly snapBtn: HTMLButtonElement;
  private readonly desktopBtn: HTMLButtonElement;
  private readonly zoomBtn: HTMLButtonElement;
  private readonly count: HTMLElement;
  private readonly detach: (() => void)[] = [];

  constructor(private readonly actions: ToolbarActions) {
    const el = document.createElement("div");
    el.className = "lp-toolbar";
    el.setAttribute("role", "toolbar");
    el.setAttribute("aria-label", "Launchpad");
    const ws = actions.ws;

    const save = tbtn("Save screen", "save");
    save.addEventListener("click", () => actions.saveScreen(save));
    const screens = tbtn("Screens", "layout", { chevron: true });
    screens.addEventListener("click", () => actions.openScreens(screens));
    this.addButton = tbtn("Add component", "plus", { className: "add" });
    this.addButton.addEventListener("click", () => actions.addComponent(this.addButton));
    this.undoBtn = tbtn(undefined, "undo", { className: "icon", aria: "Undo layout change" });
    this.undoBtn.addEventListener("click", () => void ws.activePage.layout.undo());
    this.redoBtn = tbtn(undefined, "redo", { className: "icon", aria: "Redo layout change" });
    this.redoBtn.addEventListener("click", () => void ws.activePage.layout.redo());
    this.detach.push(attachTooltip(this.undoBtn, "Undo (Ctrl Z)"), attachTooltip(this.redoBtn, "Redo (Ctrl Shift Z)"));

    this.pageBtn = tbtn("Page 1", undefined);
    this.pageMeta = document.createElement("span");
    this.pageMeta.className = "meta";
    this.pageBtn.append(this.pageMeta, icon("chevron-down", 10));
    this.pageBtn.addEventListener("click", () => actions.openPageMenu(this.pageBtn));

    this.lockBtn = tbtn("Lock layout", "lock");
    this.lockBtn.addEventListener("click", () => {
      const l = ws.activePage.layout;
      l.setLocked(!l.locked);
    });
    this.snapBtn = tbtn("Snap 8px", "snap");
    this.snapBtn.addEventListener("click", () => {
      const l = ws.activePage.layout;
      l.setSnap(!l.snap);
    });

    const right = document.createElement("div");
    right.className = "tb-right";
    this.desktopBtn = tbtn("Desktop 16:9", "desktop", { chevron: true });
    this.desktopBtn.dataset["action"] = "desktop";
    this.desktopBtn.addEventListener("click", () => openDesktopMenu(this.desktopBtn, ws));
    this.zoomBtn = tbtn("100%", undefined, { chevron: true, aria: "Zoom" });
    this.zoomBtn.dataset["action"] = "zoom";
    this.zoomBtn.addEventListener("click", () => openZoomMenu(this.zoomBtn, ws));
    this.count = document.createElement("span");
    this.count.className = "count";
    this.detach.push(attachTooltip(this.count, "max 12 per page"));
    right.append(this.desktopBtn, this.zoomBtn, vsep(), this.count);

    el.append(save, screens, vsep(), this.addButton, vsep(), this.undoBtn, this.redoBtn, vsep(), this.pageBtn, vsep(), this.lockBtn, this.snapBtn, right);
    this.el = el;
    this.refresh();
  }

  /** Re-reads the active tab/page (cheap; only changed text and classes are written). */
  refresh(): void {
    const ws = this.actions.ws;
    const tab = ws.activeTab;
    const layout = ws.activePage.layout;
    const toggle = (b: HTMLButtonElement, cls: string, on: boolean): void => {
      if (b.classList.contains(cls) !== on) b.classList.toggle(cls, on);
    };
    // Undo and redo are refused on a locked page (they would move, open or close panels).
    const noUndo = layout.locked || layout.undoDepth === 0;
    const noRedo = layout.locked || layout.redoDepth === 0;
    toggle(this.undoBtn, "disabled", noUndo);
    toggle(this.redoBtn, "disabled", noRedo);
    this.undoBtn.disabled = noUndo;
    this.redoBtn.disabled = noRedo;
    setLabel(this.pageBtn, `Page ${tab.activePageIndex + 1}`);
    const meta = `of ${tab.pages.length}`;
    if (this.pageMeta.textContent !== meta) this.pageMeta.textContent = meta;
    toggle(this.lockBtn, "on", layout.locked);
    this.lockBtn.setAttribute("aria-pressed", String(layout.locked));
    toggle(this.snapBtn, "on", layout.snap);
    this.snapBtn.setAttribute("aria-pressed", String(layout.snap));
    setLabel(this.desktopBtn, PRESET_BUTTON_LABEL[layout.preset.id]);
    setLabel(this.zoomBtn, zoomLabel(layout.zoom));
    const n = layout.panels.length;
    const text = `${n} ${n === 1 ? "panel" : "panels"}`;
    if (this.count.textContent !== text) this.count.textContent = text;
  }

  destroy(): void {
    for (const d of this.detach) d();
    this.el.remove();
  }
}

/** Body of the WS launchpad control panel: Save screen, Screens ▾, Add component field, screens
 *  folder, undo/redo, page segmented (Page 1, 2, …), Desktop and + (new page). */
export function buildLaunchpadControls(actions: ToolbarActions): { readonly el: HTMLElement; refresh(): void; destroy(): void } {
  const ws = actions.ws;
  const row = document.createElement("div");
  row.className = "ws-row";
  const save = tbtn("Save screen", "save");
  save.addEventListener("click", () => actions.saveScreen(save));
  const screens = tbtn("Screens", undefined, { chevron: true });
  screens.addEventListener("click", () => actions.openScreens(screens));
  const field = document.createElement("button");
  field.type = "button";
  field.className = "ws-add";
  field.append(icon("plus", 10), document.createTextNode("Add component"));
  field.addEventListener("click", () => actions.addComponent(field));
  const openWs = actions.openWorkspaces;
  const workspaces = openWs !== undefined ? tbtn("Workspaces", undefined, { chevron: true }) : undefined;
  if (workspaces !== undefined && openWs !== undefined) workspaces.addEventListener("click", () => openWs(workspaces));
  const folder = tbtn(undefined, "folder", { className: "icon", aria: "Saved screens" });
  folder.addEventListener("click", () => actions.openScreens(folder));
  const undo = tbtn(undefined, "undo", { className: "icon", aria: "Undo layout change" });
  undo.addEventListener("click", () => void ws.activePage.layout.undo());
  const redo = tbtn(undefined, "redo", { className: "icon", aria: "Redo layout change" });
  redo.addEventListener("click", () => void ws.activePage.layout.redo());
  const seg = document.createElement("span");
  seg.className = "ws-seg";
  seg.setAttribute("role", "tablist");
  seg.addEventListener("click", (ev) => {
    const item = (ev.target as HTMLElement).closest<HTMLElement>("[data-page]");
    if (item !== null) ws.activatePage(Number(item.dataset["page"]));
  });
  const desktop = tbtn("Desktop", "desktop");
  desktop.addEventListener("click", () => openDesktopMenu(desktop, ws));
  const add = tbtn(undefined, "plus", { className: "icon", aria: "New page" });
  add.addEventListener("click", () => void ws.addPage());
  const sep = vsep();
  row.append(save, screens, ...(workspaces !== undefined ? [workspaces] : []), field, folder, sep, undo, redo, seg, desktop, add);
  let segKey = "";
  const refresh = (): void => {
    const tab = ws.activeTab;
    const layout = ws.activePage.layout;
    undo.classList.toggle("disabled", layout.locked || layout.undoDepth === 0);
    redo.classList.toggle("disabled", layout.locked || layout.redoDepth === 0);
    undo.disabled = layout.locked || layout.undoDepth === 0;
    redo.disabled = layout.locked || layout.redoDepth === 0;
    const key = `${tab.pages.length}|${tab.activePageIndex}`;
    if (key !== segKey) {
      segKey = key;
      seg.replaceChildren(
        ...tab.pages.map((_, i) => {
          const s = document.createElement("span");
          s.className = i === tab.activePageIndex ? "is-on" : "";
          s.dataset["page"] = String(i);
          s.setAttribute("role", "tab");
          s.setAttribute("aria-selected", String(i === tab.activePageIndex));
          s.textContent = i === 0 ? "Page 1" : String(i + 1);
          return s;
        }),
      );
    }
  };
  refresh();
  return { el: row, refresh, destroy: () => row.remove() };
}
