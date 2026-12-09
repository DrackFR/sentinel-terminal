// Registry/catalog suggestions for Builder inputs: a listbox on the kit popover, grouped by
// namespace, keyboard driven (↑/↓, Enter/Tab to accept, Esc to close, F1 opens the Reference),
// each row with a `?` that opens the Reference entry. Focus stays in the input while typing.
import { openPopover } from "../../../ui";
import { type Disposer, el } from "../shared/dom";
import type { SqqCatalog } from "./catalog";
import { isExpressionFn } from "./catalog";

export interface Suggestion {
  /** Text inserted in place of the typed token. */
  readonly insert: string;
  readonly label: string;
  readonly detail: string;
  readonly group: string;
  /** Registry name or field id for the `?` link (null: no Reference entry). */
  readonly ref: string | null;
}

export interface SuggestOptions {
  /** "token": complete the qualname before the caret; "whole": the whole value. */
  readonly mode: "token" | "whole";
  source(prefix: string): readonly Suggestion[];
  onAccept(value: string): void;
  openReference(name: string): void;
  /** Show every suggestion on ArrowDown even when nothing is typed. */
  readonly browse?: boolean;
}

const MAX = 240;
let seq = 0;

function tokenRange(input: HTMLInputElement, mode: "token" | "whole"): [number, number] {
  const caret = input.selectionStart ?? input.value.length;
  if (mode === "whole") return [0, input.value.length];
  const before = input.value.slice(0, caret);
  const m = /[A-Za-z_.][A-Za-z0-9_.]*$/.exec(before);
  const after = /^[A-Za-z0-9_.]*/.exec(input.value.slice(caret))?.[0] ?? "";
  return [m === null ? caret : caret - m[0].length, caret + after.length];
}

/** Attaches suggestions to `input` (anchored to `anchor`); disposed with `d`. */
export function attachSuggest(input: HTMLInputElement, anchor: HTMLElement, opts: SuggestOptions, d: Disposer): void {
  const id = `sqq-sg-${++seq}`;
  input.setAttribute("role", "combobox");
  input.setAttribute("aria-autocomplete", "list");
  input.setAttribute("aria-expanded", "false");
  input.setAttribute("aria-controls", id);
  let pop: { close(): void } | undefined;
  let list: HTMLElement | undefined;
  let items: Suggestion[] = [];
  let active = 0;
  let range: [number, number] = [0, 0];

  const close = (): void => {
    pop?.close();
  };
  const accept = (s: Suggestion): void => {
    const v = input.value;
    const next = v.slice(0, range[0]) + s.insert + v.slice(range[1]);
    input.value = next;
    const caret = range[0] + s.insert.length - (s.insert.endsWith("()") ? 1 : 0);
    input.setSelectionRange(caret, caret);
    close();
    opts.onAccept(next);
    input.focus();
  };
  const paintActive = (): void => {
    if (list === undefined) return;
    for (const row of list.querySelectorAll<HTMLElement>("[data-i]")) {
      const on = Number(row.dataset["i"]) === active;
      row.classList.toggle("is-active", on);
      row.setAttribute("aria-selected", String(on));
      if (on) {
        input.setAttribute("aria-activedescendant", row.id);
        row.scrollIntoView?.({ block: "nearest" });
      }
    }
  };
  const render = (): void => {
    if (items.length === 0) {
      close();
      return;
    }
    const box = list ?? el("div", "ui-listbox sqq-suggest");
    box.id = id;
    box.setAttribute("role", "listbox");
    const kids: HTMLElement[] = [];
    let group = "";
    items.forEach((s, i) => {
      if (s.group !== group) {
        group = s.group;
        kids.push(el("div", "sqq-suggest__group sq-label", group));
      }
      const row = el("div", "ui-listbox__item sqq-suggest__item");
      row.id = `${id}-${i}`;
      row.dataset["i"] = String(i);
      row.setAttribute("role", "option");
      row.append(el("span", "sqq-suggest__label", s.label), el("span", "sqq-suggest__detail", s.detail));
      row.title = s.detail !== "" ? `${s.label} · ${s.detail}` : s.label;
      const ref = s.ref;
      if (ref !== null) {
        const help = el("button", "sqq-suggest__help", "?");
        help.type = "button";
        help.tabIndex = -1;
        help.setAttribute("aria-label", `Reference: ${ref}`);
        help.addEventListener("click", (ev) => {
          ev.stopPropagation();
          close();
          opts.openReference(ref);
        });
        row.append(help);
      }
      row.addEventListener("click", () => accept(s));
      kids.push(row);
    });
    box.replaceChildren(...kids);
    if (list === undefined) {
      list = box;
      box.addEventListener("mousedown", (ev) => ev.preventDefault());
      input.setAttribute("aria-expanded", "true");
      pop = openPopover(anchor, box, {
        autoFocus: false,
        width: Math.max(240, anchor.getBoundingClientRect().width),
        className: "sqq-suggest-pop",
        onClose: () => {
          pop = undefined;
          list = undefined;
          input.setAttribute("aria-expanded", "false");
          input.removeAttribute("aria-activedescendant");
        },
      });
    }
    paintActive();
  };
  const refresh = (force: boolean): void => {
    range = tokenRange(input, opts.mode);
    const prefix = input.value.slice(range[0], range[1]);
    if (prefix === "" && !force) {
      close();
      return;
    }
    items = opts.source(prefix).slice(0, MAX);
    active = 0;
    render();
  };

  d.on(input, "input", () => refresh(false));
  d.on<KeyboardEvent>(input, "keydown", (ev) => {
    const open = pop !== undefined;
    if (ev.key === "ArrowDown" && !open && opts.browse === true) {
      ev.preventDefault();
      refresh(true);
      return;
    }
    if (!open) return;
    if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
      ev.preventDefault();
      active = (active + (ev.key === "ArrowDown" ? 1 : -1) + items.length) % items.length;
      paintActive();
    } else if (ev.key === "Enter" || ev.key === "Tab") {
      const s = items[active];
      if (s !== undefined) {
        ev.preventDefault();
        ev.stopPropagation();
        accept(s);
      }
    } else if (ev.key === "F1") {
      const ref = items[active]?.ref;
      if (ref !== undefined && ref !== null) {
        ev.preventDefault();
        close();
        opts.openReference(ref);
      }
    }
  });
  d.on(input, "blur", () => {
    // Clicking a row keeps focus (mousedown is prevented); a real blur closes the list.
    queueMicrotask(() => {
      if (document.activeElement !== input) close();
    });
  });
  d.add(close);
}

// ---- Sources ----

function rank(label: string, prefix: string): number {
  const l = label.toLowerCase();
  const p = prefix.toLowerCase();
  if (l === p) return 0;
  if (l.startsWith(p)) return 1;
  const tail = l.split(".").pop() ?? l;
  if (tail.startsWith(p)) return 2;
  return l.includes(p) ? 3 : 9;
}

/** Functions (expression namespaces, aliases included) and fields matching the typed token. */
export function expressionSource(cat: SqqCatalog, extraNames: () => readonly string[] = () => []): (prefix: string) => Suggestion[] {
  return (prefix) => {
    const out: { s: Suggestion; r: number; g: number }[] = [];
    const p = prefix.toLowerCase();
    let g = 0;
    for (const grp of cat.fieldGroups) {
      g += 1;
      for (const f of grp.entries) {
        const r = rank(f.id, p);
        if (r < 9) out.push({ s: { insert: f.params.length > 0 && !f.id.includes(".") ? `${f.id}()` : f.id, label: f.id, detail: f.unit, group: `Fields · ${grp.namespace}`, ref: f.id }, r, g });
      }
    }
    for (const grp of cat.fnGroups) {
      g += 1;
      for (const e of grp.entries) {
        const r = rank(e.name, p);
        if (r < 9) out.push({ s: { insert: `${e.name}()`, label: e.name, detail: e.alias_of !== null ? `→ ${e.alias_of}` : e.returns, group: `Functions · ${grp.namespace}`, ref: e.name }, r, g });
      }
    }
    for (const n of extraNames()) {
      const r = rank(n, p);
      if (r < 9 && n !== prefix) out.push({ s: { insert: n, label: n, detail: "binding", group: "Bindings", ref: null }, r, g: 0 });
    }
    // Best match quality first, then grouped (namespace order) for a readable list.
    const best = new Map<number, number>();
    for (const o of out) best.set(o.g, Math.min(best.get(o.g) ?? 9, o.r));
    out.sort((a, b) => (best.get(a.g) ?? 9) - (best.get(b.g) ?? 9) || a.g - b.g || a.r - b.r || (a.s.label < b.s.label ? -1 : 1));
    return out.map((o) => o.s);
  };
}

/** Field picker source (grouped by namespace). */
export function fieldSource(cat: SqqCatalog): (prefix: string) => Suggestion[] {
  return (prefix) =>
    cat.fieldGroups.flatMap((grp) =>
      grp.entries
        .filter((f) => prefix === "" || rank(f.id, prefix) < 9 || f.doc.toLowerCase().includes(prefix.toLowerCase()))
        .map((f) => ({ insert: f.id, label: f.id, detail: f.unit, group: grp.namespace, ref: f.id })),
    );
}

/** Function picker source: expression functions grouped by namespace (ts, xs, scalar, string, date, …). */
export function functionSource(cat: SqqCatalog): (prefix: string) => Suggestion[] {
  return (prefix) =>
    cat.fnGroups.flatMap((grp) =>
      grp.entries
        .filter((e) => isExpressionFn(e) && (prefix === "" || rank(e.name, prefix) < 9 || e.doc.toLowerCase().includes(prefix.toLowerCase())))
        .map((e) => ({ insert: e.name, label: e.name, detail: e.alias_of !== null ? `→ ${e.alias_of}` : e.returns, group: grp.namespace, ref: e.name })),
    );
}

/** Canonical identifier suggestions for universe arguments (Rule D1: prefixed literals only). */
export function identifierSource(prefixes: readonly string[]): (prefix: string) => Suggestion[] {
  return (prefix) =>
    prefixes
      .filter((p) => p.toLowerCase().startsWith(prefix.toLowerCase().slice(0, p.length)) || prefix === "")
      .map((p) => ({ insert: `${p}:`, label: `${p}:…`, detail: "canonical literal", group: "Identifiers", ref: null }));
}
