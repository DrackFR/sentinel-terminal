// QM toolbar (SPEC-0008 §4.5 "Toolbar"): list Select (qm.lists), add-security input (canonical FIGI,
// a symbol through C5, or a pasted block per §4.5.1 "Paste"), Segmented Quote | Performance and the
// filter input. Composes the ui kit only.
import { PanelToolbar, Segmented, Select, TextInput, type UiComponent } from "../../../ui";
import type { QmViewMode } from "./grid-columns";

export const ADD_PLACEHOLDER = "Add security: FIGI or symbol";
export const FILTER_PLACEHOLDER = "Filter";
export const VIEW_ITEMS: readonly { readonly id: QmViewMode; readonly label: string }[] = [
  { id: "quote", label: "Quote" },
  { id: "performance", label: "Performance" },
];

export interface QmToolbarProps {
  readonly lists: readonly string[];
  readonly active: string;
  readonly mode: QmViewMode;
  readonly onSelectList: (name: string) => void;
  /** Text typed (Enter) or pasted into the add field. */
  readonly onAdd: (text: string) => void;
  readonly onMode: (mode: QmViewMode) => void;
  readonly onFilter: (text: string) => void;
}

export interface QmToolbar {
  readonly el: HTMLElement;
  readonly addInput: HTMLInputElement;
  readonly filterInput: HTMLInputElement;
  setLists(names: readonly string[], active: string): void;
  setMode(mode: QmViewMode): void;
  setDisabled(disabled: boolean): void;
  focusFilter(): void;
  destroy(): void;
}

export function createQmToolbar(props: QmToolbarProps): QmToolbar {
  const options = (names: readonly string[]): { value: string; label: string }[] => names.map((n) => ({ value: n, label: n }));
  const select = Select<string>({
    options: options(props.lists.length > 0 ? props.lists : [props.active]),
    value: props.active,
    label: "Quote list",
    onChange: (v) => props.onSelectList(v),
  });
  select.el.classList.add("ui-select--sm", "qm__list");
  const add: UiComponent<unknown> & { readonly input: HTMLInputElement } = TextInput({
    value: "",
    size: "sm",
    placeholder: ADD_PLACEHOLDER,
    label: "Add security",
    onCommit: (v) => {
      if (v.trim() === "") return;
      props.onAdd(v);
      add.input.value = "";
    },
  });
  add.el.classList.add("qm__add");
  const onPaste = (ev: ClipboardEvent): void => {
    const text = ev.clipboardData?.getData("text") ?? "";
    // A pasted block (several tokens or lines) is added at once through the §4.5.1 paste rules.
    if (!/[\s,;"]/.test(text.trim())) return;
    ev.preventDefault();
    props.onAdd(text);
  };
  add.input.addEventListener("paste", onPaste);
  const seg = Segmented({
    items: VIEW_ITEMS.map((i) => ({ id: i.id, label: i.label })),
    activeId: props.mode,
    size: "sm",
    onSelect: (id) => props.onMode(id === "performance" ? "performance" : "quote"),
  });
  const filter = TextInput({
    value: "",
    size: "sm",
    placeholder: FILTER_PLACEHOLDER,
    label: "Filter",
    onInput: (v) => props.onFilter(v),
    onCancel: () => {
      filter.input.value = "";
      props.onFilter("");
    },
  });
  filter.el.classList.add("qm__filter");
  const bar = PanelToolbar({ left: [select.el, add.el, seg.el], right: [filter.el] });
  bar.el.classList.add("qm__toolbar");

  const setDisabled = (disabled: boolean): void => {
    bar.el.setAttribute("aria-disabled", String(disabled));
    bar.el.classList.toggle("is-disabled", disabled);
    for (const c of Array.from(bar.el.querySelectorAll<HTMLButtonElement | HTMLInputElement>("button, input"))) c.disabled = disabled;
  };

  return {
    el: bar.el,
    addInput: add.input,
    filterInput: filter.input,
    setLists(names, active) {
      select.update({ options: options(names.length > 0 ? names : [active]), value: active });
    },
    setMode(mode) {
      seg.update({ activeId: mode });
    },
    setDisabled,
    focusFilter() {
      filter.input.focus();
      filter.input.select();
    },
    destroy() {
      add.input.removeEventListener("paste", onPaste);
      select.destroy();
      add.destroy();
      seg.destroy();
      filter.destroy();
      bar.destroy();
    },
  };
}
