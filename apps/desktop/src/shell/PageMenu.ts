// Page n of k ▾ (SPEC-0020 §4.5): switch, add (up to 8), rename, delete with confirm.
import { Button } from "../ui/Button";
import { openMenu } from "../ui/Menu";
import { openPopover } from "../ui/popover";
import { Statement } from "../ui/Statement";
import { TextInput } from "../ui/TextInput";
import { MAX_PAGES_PER_TAB, type WorkspaceModel } from "./workspace";

function renamePopover(anchor: HTMLElement, ws: WorkspaceModel, index: number): void {
  const page = ws.activeTab.pages[index];
  if (page === undefined) return;
  let close = (): void => undefined;
  const input = TextInput({
    value: page.name,
    label: "Page name",
    onCommit: (v) => {
      if (ws.renamePage(index, v)) close();
    },
  });
  input.input.addEventListener("keydown", (ev) => ev.stopPropagation());
  const h = openPopover(anchor, input.el, { width: 220, autoFocus: false, onClose: () => input.destroy() });
  close = h.close;
  input.input.focus();
  input.input.select();
}

function confirmDelete(anchor: HTMLElement, ws: WorkspaceModel, index: number): void {
  const page = ws.activeTab.pages[index];
  if (page === undefined) return;
  const box = document.createElement("div");
  box.className = "confirm";
  const st = Statement({ lead: `Delete ${page.name}?`, rest: `Its ${page.layout.panels.length} panels close.`, size: "sm" });
  let close = (): void => undefined;
  const yes = Button({ label: "Delete page", variant: "glass", size: "sm", onClick: () => {
    ws.removePage(index);
    close();
  } });
  yes.el.classList.add("is-danger");
  const no = Button({ label: "Cancel", variant: "ghost", size: "sm", onClick: () => close() });
  const row = document.createElement("div");
  row.className = "confirm__row";
  row.append(yes.el, no.el);
  box.append(st.el, row);
  const h = openPopover(anchor, box, {
    width: 240,
    onClose: () => {
      st.destroy();
      yes.destroy();
      no.destroy();
    },
  });
  close = h.close;
}

export function openPageMenu(anchor: HTMLElement, ws: WorkspaceModel): { close(): void } {
  const tab = ws.activeTab;
  const idx = tab.activePageIndex;
  return openMenu(
    anchor,
    [
      ...tab.pages.map((p, i) => ({ id: `page:${i}`, label: p.name, checked: i === idx, shortcut: `${p.layout.panels.length}`, onSelect: () => ws.activatePage(i) })),
      { separator: true as const },
      { id: "add", label: "Add page", icon: "plus" as const, disabled: tab.pages.length >= MAX_PAGES_PER_TAB, disabledReason: "8 pages per tab", onSelect: () => ws.addPage() },
      { id: "rename", label: "Rename page", icon: "pen" as const, onSelect: () => renamePopover(anchor, ws, idx) },
      { id: "delete", label: "Delete page", icon: "close" as const, danger: true, disabled: tab.pages.length <= 1, disabledReason: "A tab keeps at least one page", onSelect: () => confirmDelete(anchor, ws, idx) },
    ],
    { width: 200, focusId: `page:${idx}` },
  );
}
