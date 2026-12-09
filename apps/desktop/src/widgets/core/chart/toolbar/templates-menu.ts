// Chart templates (SPEC-0008 §4.4 "Templates", "Save ▾"): stored through C4 (or its fallback) in
// namespace `chart.templates`, key = template name. The store has no key listing, so the names are
// kept in an index key `__index` (a JSON array), like the quote-list order key.
import type { UserStateStore } from "../../../../registry/contracts";
import { getLogger } from "../../../../telemetry/logger";
import { Button, Statement, TextInput, openMenu, openPopover } from "../../../../ui";
import type { MenuItem } from "../../../../ui";
import type { ChartTemplateV1, TemplateValidation } from "../templates";
import { TEMPLATE_NAMESPACE, parseTemplate, serializeTemplate } from "../templates";

const log = getLogger("widgets.core");

export const TEMPLATE_INDEX_KEY = "__index";
export const TEMPLATE_NAME_MAX = 40;
export const TEMPLATE_NAME_STATEMENT = "Use 1–40 characters for the template name.";

export interface TemplateStore {
  names(): Promise<string[]>;
  load(name: string): Promise<TemplateValidation | null>;
  save(name: string, template: ChartTemplateV1): Promise<void>;
  remove(name: string): Promise<void>;
}

/** Trimmed name, or null when empty, too long or the reserved index key. */
export function cleanTemplateName(raw: string): string | null {
  const name = raw.trim();
  if (name.length === 0 || name.length > TEMPLATE_NAME_MAX || name === TEMPLATE_INDEX_KEY) return null;
  return name;
}

export function createTemplateStore(store: () => UserStateStore): TemplateStore {
  const readIndex = async (): Promise<string[]> => {
    try {
      const raw = await store().get(TEMPLATE_NAMESPACE, TEMPLATE_INDEX_KEY);
      if (raw === undefined) return [];
      const v: unknown = JSON.parse(raw);
      return Array.isArray(v) ? v.filter((x): x is string => typeof x === "string" && cleanTemplateName(x) === x) : [];
    } catch {
      log.warn("chart template index unreadable");
      return [];
    }
  };
  return {
    names: readIndex,
    async load(name) {
      const raw = await store().get(TEMPLATE_NAMESPACE, name);
      return raw === undefined ? null : parseTemplate(raw);
    },
    async save(name, template) {
      await store().put(TEMPLATE_NAMESPACE, name, serializeTemplate(template));
      const names = await readIndex();
      if (!names.includes(name)) {
        names.push(name);
        await store().put(TEMPLATE_NAMESPACE, TEMPLATE_INDEX_KEY, JSON.stringify(names));
      }
    },
    async remove(name) {
      await store().delete(TEMPLATE_NAMESPACE, name);
      const names = (await readIndex()).filter((n) => n !== name);
      await store().put(TEMPLATE_NAMESPACE, TEMPLATE_INDEX_KEY, JSON.stringify(names));
    },
  };
}

export interface Closable {
  readonly el: HTMLElement;
  close(): void;
}

/** "Save template as…": a name field and a Save button; invalid names show a statement. */
export function openSaveAsPopover(anchor: HTMLElement, opts: { initial: string; onSave(name: string): void }): Closable {
  const root = document.createElement("div");
  root.className = "chart-tpl-save";
  const label = document.createElement("div");
  label.className = "ui-menu__label";
  label.textContent = "Template name";
  let value = opts.initial;
  const msg = document.createElement("div");
  msg.className = "chart-tpl-save__msg";
  const submit = (): void => {
    const name = cleanTemplateName(value);
    if (name === null) {
      msg.replaceChildren(Statement({ lead: TEMPLATE_NAME_STATEMENT, size: "sm" }).el);
      return;
    }
    handle.close();
    opts.onSave(name);
  };
  const input = TextInput({ value, size: "sm", label: "Template name", onInput: (v) => (value = v), onCommit: () => submit() });
  const btn = Button({ label: "Save", variant: "glass", size: "sm", onClick: () => submit() });
  root.append(label, input.el, msg, btn.el);
  const handle = openPopover(anchor, root, {
    width: 220,
    align: "end",
    onClose: () => {
      input.destroy();
      btn.destroy();
    },
  });
  input.input.focus();
  return handle;
}

/** "Load template": one menu item per stored name. */
export function openLoadMenu(anchor: HTMLElement, names: readonly string[], active: string | null, onLoad: (name: string) => void): Closable {
  const items: MenuItem[] =
    names.length === 0
      ? [{ id: "none", label: "No templates saved", disabled: true, onSelect: () => undefined }]
      : names.map((n) => ({ id: `tpl:${n}`, label: n, checked: n === active, onSelect: () => onLoad(n) }));
  return openMenu(anchor, items, { align: "end" });
}

/** "Manage templates": the stored names, each with Delete. */
export function openManagePopover(anchor: HTMLElement, names: readonly string[], onDelete: (name: string) => void): Closable {
  const root = document.createElement("div");
  root.className = "chart-tpl-manage";
  const parts: { destroy(): void }[] = [];
  const render = (list: readonly string[]): void => {
    for (const p of parts.splice(0)) p.destroy();
    const kids: HTMLElement[] = [];
    const head = document.createElement("div");
    head.className = "ui-menu__label";
    head.textContent = "Templates";
    kids.push(head);
    if (list.length === 0) {
      const st = Statement({ lead: "No templates saved.", rest: "Use Save template as… to create one.", size: "sm" });
      parts.push(st);
      kids.push(st.el);
    }
    for (const name of list) {
      const row = document.createElement("div");
      row.className = "chart-tpl-manage__row";
      const text = document.createElement("span");
      text.className = "chart-tpl-manage__name";
      text.textContent = name;
      const del = Button({
        label: "Delete",
        variant: "ghost",
        size: "sm",
        onClick: () => {
          onDelete(name);
          render(list.filter((n) => n !== name));
        },
      });
      parts.push(del);
      row.append(text, del.el);
      kids.push(row);
    }
    root.replaceChildren(...kids);
  };
  render(names);
  return openPopover(anchor, root, {
    width: 240,
    align: "end",
    onClose: () => {
      for (const p of parts.splice(0)) p.destroy();
    },
  });
}
