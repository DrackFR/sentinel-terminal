// QM settings (Panel Host setSettingsRenderer, SPEC-0008 §4.1 / §4.5.1): Quote column set (hide and
// reorder with placeKey; Symbol and Last cannot be hidden; at most 14 keys) and list management
// (create, rename, delete, export JSON / text, import). Composes the ui kit only.
import { Button, Checkbox, Statement, TextInput, type UiComponent } from "../../../ui";
import { columnByKey, KNOWN_COLUMN_KEYS, NEVER_HIDDEN_KEYS, hideColumn, placeKey, showColumn, visibleColumns } from "./lists/columns";

export interface QmSettingsDeps {
  getCols(): readonly string[] | null;
  setCols(cols: string[]): void;
  listName(): string;
  /** Each returns a statement to show, or null on success. */
  createList(raw: string): Promise<string | null>;
  renameList(raw: string): Promise<string | null>;
  deleteList(): Promise<string | null>;
  exportJson(): Promise<string>;
  exportText(): string;
  importText(text: string): Promise<string | null>;
}

type Part = { destroy(): void };

function section(title: string): HTMLElement {
  const s = document.createElement("section");
  s.className = "qm-settings__section";
  const h = document.createElement("div");
  h.className = "qm-settings__title";
  h.textContent = title;
  s.append(h);
  return s;
}

function textarea(label: string, readOnly: boolean): HTMLTextAreaElement {
  const t = document.createElement("textarea");
  t.className = "qm-settings__text";
  t.rows = 4;
  t.spellcheck = false;
  t.readOnly = readOnly;
  t.setAttribute("aria-label", label);
  return t;
}

export function renderQmSettings(container: HTMLElement, deps: QmSettingsDeps): () => void {
  const root = document.createElement("div");
  root.className = "qm-settings";
  container.append(root);
  let parts: Part[] = [];
  const note = document.createElement("div");
  note.className = "qm-settings__note";
  note.setAttribute("role", "status");
  let noteParts: Part[] = [];
  const say = (text: string | null): void => {
    for (const p of noteParts) p.destroy();
    noteParts = [];
    note.replaceChildren();
    if (text === null || text === "") return;
    const st = Statement({ lead: text, size: "sm" });
    noteParts.push(st);
    note.append(st.el);
  };
  const run = (p: Promise<string | null>): void => {
    void p.then(say, () => say("The list could not be saved."));
  };

  const columnsSection = section("Columns");
  const colList = document.createElement("div");
  colList.className = "qm-settings__cols";
  columnsSection.append(colList);

  const renderColumns = (): void => {
    for (const p of parts) p.destroy();
    parts = [];
    colList.replaceChildren();
    const visible = visibleColumns(deps.getCols());
    const order = [...visible, ...[...KNOWN_COLUMN_KEYS].filter((k) => !visible.includes(k))];
    order.forEach((key) => {
      const row = document.createElement("div");
      row.className = "qm-settings__col";
      const col = columnByKey(key);
      const shown = visible.includes(key);
      const label = col === undefined ? key : col.header === "" ? col.title : col.header;
      const cb = Checkbox({
        checked: shown,
        label,
        disabled: NEVER_HIDDEN_KEYS.includes(key),
        onChange: (on) => {
          const cur = deps.getCols();
          deps.setCols(on ? showColumn(cur, key) : hideColumn(cur, key));
          renderColumns();
        },
      });
      parts.push(cb);
      row.append(cb.el);
      if (shown) {
        const at = visible.indexOf(key);
        const up = Button({
          label: "Move up",
          icon: "chevron-left",
          iconOnly: true,
          variant: "ghost",
          size: "sm",
          disabled: at === 0,
          onClick: () => {
            deps.setCols(placeKey(visibleColumns(deps.getCols()), key, at - 1));
            renderColumns();
          },
        });
        const down = Button({
          label: "Move down",
          icon: "chevron-right",
          iconOnly: true,
          variant: "ghost",
          size: "sm",
          disabled: at === visible.length - 1,
          onClick: () => {
            deps.setCols(placeKey(visibleColumns(deps.getCols()), key, at + 1));
            renderColumns();
          },
        });
        parts.push(up, down);
        row.append(up.el, down.el);
      }
      colList.append(row);
    });
  };
  renderColumns();

  const listsSection = section("Lists");
  const current = document.createElement("div");
  current.className = "qm-settings__current";
  const fixed: Part[] = [];
  const showCurrent = (): void => {
    current.textContent = `Current list: ${deps.listName()}`;
  };
  showCurrent();
  const field = (placeholder: string, action: string, go: (v: string) => Promise<string | null>): HTMLElement => {
    const row = document.createElement("div");
    row.className = "qm-settings__row";
    const input: UiComponent<unknown> & { readonly input: HTMLInputElement } = TextInput({ value: "", size: "sm", placeholder, label: placeholder });
    const btn = Button({
      label: action,
      variant: "glass",
      size: "sm",
      onClick: () =>
        run(
          go(input.input.value).then((s) => {
            if (s === null) input.input.value = "";
            showCurrent();
            return s;
          }),
        ),
    });
    fixed.push(input, btn);
    row.append(input.el, btn.el);
    return row;
  };
  const del = Button({
    label: "Delete list",
    variant: "outline",
    size: "sm",
    onClick: () => run(deps.deleteList().then((s) => (showCurrent(), s))),
  });
  fixed.push(del);
  listsSection.append(current, field("New list name", "Create", deps.createList), field("Rename to", "Rename", deps.renameList), del.el);

  const ioSection = section("Export and import");
  const out = textarea("Export", true);
  const copy = (text: string): void => {
    out.value = text;
    out.select();
    const clip = (globalThis.navigator as Navigator | undefined)?.clipboard;
    if (clip !== undefined) void clip.writeText(text).catch(() => undefined);
  };
  const expJson = Button({ label: "Export JSON", variant: "glass", size: "sm", onClick: () => void deps.exportJson().then(copy) });
  const expText = Button({ label: "Export text", variant: "glass", size: "sm", onClick: () => copy(deps.exportText()) });
  const inp = textarea("Import", false);
  inp.placeholder = "Paste a list export, QM @NAME lines or symbols";
  const imp = Button({
    label: "Import",
    variant: "glass",
    size: "sm",
    onClick: () => run(deps.importText(inp.value).then((s) => (showCurrent(), s))),
  });
  fixed.push(expJson, expText, imp);
  const btnRow = document.createElement("div");
  btnRow.className = "qm-settings__row";
  btnRow.append(expJson.el, expText.el);
  ioSection.append(btnRow, out, inp, imp.el);

  root.append(columnsSection, listsSection, ioSection, note);
  return () => {
    for (const p of [...parts, ...fixed, ...noteParts]) p.destroy();
    parts = [];
    noteParts = [];
    root.remove();
  };
}
