// Save screen popover and Screens ▾ menu (SPEC-0020 §4.5): a screen loads into the current page
// (one undo entry) or opens in a new tab.
import { Button } from "../ui/Button";
import { openMenu, type MenuItem } from "../ui/Menu";
import { openPopover, type PopoverHandle } from "../ui/popover";
import { TextInput } from "../ui/TextInput";
import type { WorkspaceModel } from "./workspace";

export function openSaveScreen(anchor: HTMLElement, ws: WorkspaceModel, onSaved?: (name: string) => void): PopoverHandle {
  const root = document.createElement("div");
  root.className = "save-screen";
  const label = document.createElement("div");
  label.className = "save-screen__label";
  label.textContent = "Save screen";
  const suggested = ws.activeTab.title === "New tab" ? `Screen ${ws.screens.length + 1}` : ws.activeTab.title;
  let handle: PopoverHandle | undefined;
  const save = (): void => {
    const name = input.input.value.trim();
    if (name === "") return;
    ws.saveScreen(name);
    handle?.close();
    onSaved?.(name);
  };
  const input = TextInput({
    value: suggested,
    size: "md",
    label: "Screen name",
    onInput: (v) => btn.update({ label: ws.screens.some((s) => s.name === v.trim()) ? "Replace" : "Save" }),
    onCommit: () => save(),
  });
  const btn = Button({ label: ws.screens.some((s) => s.name === suggested) ? "Replace" : "Save", variant: "primary", size: "sm", onClick: () => save() });
  const row = document.createElement("div");
  row.className = "save-screen__row";
  row.append(input.el, btn.el);
  root.append(label, row);
  input.input.addEventListener("keydown", (ev) => ev.stopPropagation());
  handle = openPopover(anchor, root, {
    width: 280,
    autoFocus: false,
    onClose: () => {
      input.destroy();
      btn.destroy();
    },
  });
  input.input.focus();
  input.input.select();
  return handle;
}

export function openScreensMenu(anchor: HTMLElement, ws: WorkspaceModel, opts: { onLoaded?: (target: "current-page" | "new-tab") => void } = {}): { close(): void } {
  const items: MenuItem[] = [];
  if (ws.screens.length === 0) {
    items.push({ id: "none", label: "No saved screens", disabled: true, onSelect: () => undefined });
  } else {
    items.push({ section: "Load into this page" });
    for (const s of ws.screens) {
      items.push({
        id: `load:${s.name}`,
        label: s.name,
        icon: "layout",
        shortcut: `${s.page.panels.length}`,
        disabled: ws.activePage.layout.locked,
        disabledReason: "Unlock the layout first",
        onSelect: () => {
          if (ws.loadScreen(s.name, "current-page")) opts.onLoaded?.("current-page");
        },
      });
    }
    items.push({ separator: true }, { section: "Open in new tab" });
    for (const s of ws.screens) {
      items.push({
        id: `tab:${s.name}`,
        label: s.name,
        icon: "plus",
        onSelect: () => {
          if (ws.loadScreen(s.name, "new-tab")) opts.onLoaded?.("new-tab");
        },
      });
    }
  }
  return openMenu(anchor, items, { width: 240 });
}
