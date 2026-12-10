// WS saved workspaces (batch F): named snapshots of every tab, page and panel, kept by the data
// host (user.state ns `ws.layouts`, Rule S4). Save, load (replaces the open tabs), rename, delete.
import { Button } from "../ui/Button";
import { openPopover, type PopoverHandle } from "../ui/popover";
import { TextInput } from "../ui/TextInput";
import { type PersistedWorkspaceV1, validateWorkspace } from "./persistence";
import type { WorkspaceBridge } from "./workspace-bridge";

export const WS_LAYOUTS_NS = "ws.layouts";
export const WS_NAME_MAX = 64;

export interface SavedWorkspaceDoc {
  v: 1;
  name: string;
  savedAtUtc: string;
  workspace: PersistedWorkspaceV1;
}

export interface LayoutStore {
  stateList(ns: string): Promise<{ key: string; value_json: string; updated_at: string }[]>;
  statePut(ns: string, key: string, value: unknown): Promise<void>;
  stateDelete(ns: string, key: string): Promise<void>;
}

export interface SavedWorkspace {
  readonly name: string;
  readonly savedAtUtc: string;
  readonly tabs: number;
  readonly panels: number;
  readonly workspace: PersistedWorkspaceV1 | undefined;
}

export function cleanName(raw: string): string {
  return raw.replace(/[\u0000-\u001f\u007f]/g, "").trim().slice(0, WS_NAME_MAX);
}

/** Lists saved workspaces; a corrupt entry is listed with `workspace: undefined` (not loadable). */
export async function listSaved(store: LayoutStore): Promise<SavedWorkspace[]> {
  const rows = await store.stateList(WS_LAYOUTS_NS);
  return rows.map((r) => {
    let doc: Partial<SavedWorkspaceDoc> | undefined;
    try {
      doc = JSON.parse(r.value_json) as Partial<SavedWorkspaceDoc>;
    } catch {
      doc = undefined;
    }
    const ws = validateWorkspace(doc?.workspace);
    return {
      name: r.key,
      savedAtUtc: typeof doc?.savedAtUtc === "string" ? doc.savedAtUtc : r.updated_at,
      tabs: ws?.tabs.length ?? 0,
      panels: ws?.tabs.reduce((n, t) => n + t.pages.reduce((m, p) => m + p.panels.length, 0), 0) ?? 0,
      workspace: ws,
    };
  });
}

export async function saveCurrent(store: LayoutStore, bridge: WorkspaceBridge, name: string, now: () => Date = () => new Date()): Promise<void> {
  const n = cleanName(name);
  if (n === "") throw new Error("empty name");
  const doc: SavedWorkspaceDoc = { v: 1, name: n, savedAtUtc: now().toISOString(), workspace: bridge.snapshot() };
  await store.statePut(WS_LAYOUTS_NS, n, doc);
}

export async function renameSaved(store: LayoutStore, from: SavedWorkspace, to: string): Promise<void> {
  const n = cleanName(to);
  if (n === "" || n === from.name || from.workspace === undefined) return;
  await store.statePut(WS_LAYOUTS_NS, n, { v: 1, name: n, savedAtUtc: from.savedAtUtc, workspace: from.workspace } satisfies SavedWorkspaceDoc);
  await store.stateDelete(WS_LAYOUTS_NS, from.name);
}

export function openWorkspacesMenu(anchor: HTMLElement, store: LayoutStore, bridge: WorkspaceBridge, flash: (text: string) => void): PopoverHandle {
  const root = document.createElement("div");
  root.className = "save-screen ws-saved";
  const label = document.createElement("div");
  label.className = "save-screen__label";
  label.textContent = "Saved workspaces";
  const list = document.createElement("div");
  list.className = "ws-saved__list";
  const msg = document.createElement("div");
  msg.className = "ws-saved__msg";
  let saved: SavedWorkspace[] = [];
  let handle: PopoverHandle | undefined;

  const refresh = async (): Promise<void> => {
    try {
      saved = await listSaved(store);
      msg.textContent = "";
    } catch {
      saved = [];
      msg.textContent = "Data host offline.";
    }
    render();
  };

  const act = async (fn: () => Promise<void>, done: string): Promise<void> => {
    try {
      await fn();
      msg.textContent = done;
    } catch {
      msg.textContent = "The data host refused or is offline.";
    }
    await refresh();
  };

  const row = (s: SavedWorkspace): HTMLElement => {
    const r = document.createElement("div");
    r.className = "ws-saved__row";
    const name = document.createElement("span");
    name.className = "ws-saved__name";
    name.textContent = s.name;
    const meta = document.createElement("span");
    meta.className = "ws-saved__meta";
    meta.textContent = s.workspace === undefined ? "unreadable" : `${s.tabs} tabs · ${s.panels} panels · ${s.savedAtUtc.slice(0, 16).replace("T", " ")}`;
    const mk = (text: string, fn: () => void, disabled = false): HTMLButtonElement => {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "tbtn";
      b.textContent = text;
      b.disabled = disabled;
      b.addEventListener("click", fn);
      return b;
    };
    const load = mk(
      "Load",
      () => {
        if (s.workspace !== undefined && bridge.apply(s.workspace)) {
          flash(`Workspace “${s.name}” loaded`);
          handle?.close();
        } else {
          msg.textContent = "That workspace cannot be loaded.";
        }
      },
      s.workspace === undefined,
    );
    const rename = mk(
      "Rename",
      () => {
        const to = cleanName(input.input.value);
        if (to === "") {
          msg.textContent = "Type the new name in the field above, then Rename.";
          return;
        }
        void act(() => renameSaved(store, s, to), `Renamed to “${to}”`);
      },
      s.workspace === undefined,
    );
    const del = mk("Delete", () => void act(() => store.stateDelete(WS_LAYOUTS_NS, s.name), `Deleted “${s.name}”`));
    r.append(name, meta, load, rename, del);
    return r;
  };

  const render = (): void => {
    list.replaceChildren();
    if (saved.length === 0) {
      const e = document.createElement("div");
      e.className = "ws-saved__meta";
      e.textContent = "No saved workspaces.";
      list.append(e);
    }
    for (const s of saved) list.append(row(s));
  };

  const save = (): void => {
    const n = cleanName(input.input.value);
    if (n === "") return;
    void act(() => saveCurrent(store, bridge, n), `Saved “${n}”`);
  };
  const input = TextInput({ value: "", size: "md", label: "Workspace name", placeholder: "Workspace name", onCommit: () => save() });
  input.input.maxLength = WS_NAME_MAX;
  input.input.addEventListener("keydown", (ev) => ev.stopPropagation());
  const btn = Button({ label: "Save current", variant: "primary", size: "sm", onClick: () => save() });
  const top = document.createElement("div");
  top.className = "save-screen__row";
  top.append(input.el, btn.el);
  root.append(label, top, msg, list);
  handle = openPopover(anchor, root, {
    width: 420,
    autoFocus: false,
    onClose: () => {
      input.destroy();
      btn.destroy();
    },
  });
  input.input.focus();
  void refresh();
  return handle;
}
