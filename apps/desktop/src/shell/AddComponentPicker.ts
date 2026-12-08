// "+ Add component" picker (SPEC-0020 §4.5): ranked catalog filter (rankCommands, same tiers, fold
// and recency as the palette), domain tabs, Widget / Placeholder chip from the registry.
import { COMMANDS, type CommandSpec, DOMAINS } from "../command-bar/catalog";
import { rankCommands, recencyFromLines } from "../command-bar/search";
import type { Registry } from "../registry/bootstrap";
import { openPopover, type PopoverHandle } from "../ui/popover";
import { Tabs } from "../ui/Tabs";
import { TextInput } from "../ui/TextInput";
import { pendingFreshness } from "./FreshnessBadge";
import type { PanelSpec, PanelState } from "./layout";

const DOMAIN_SHORT: readonly string[] = ["Core", "Equities", "Charting", "Macro", "Derivatives", "News", "AI"];

/**
 * Pure PanelSpec builder from a catalog entry. A security-scope command adopts the focused panel's
 * symbol when its asset class applies; otherwise it opens without a symbol (empty selector).
 */
export function panelSpecFromCatalog(entry: CommandSpec, focused?: PanelState): PanelSpec {
  const spec: PanelSpec = { commandCode: entry.code, invokedCode: entry.code, title: entry.title, freshness: pendingFreshness() };
  if (entry.scope === "global" || focused?.symbol === undefined) return spec;
  const cls = focused.assetClass;
  if (cls !== undefined && !(entry.assetClasses as readonly string[]).includes(cls)) return spec;
  spec.symbol = focused.symbol;
  if (focused.figi !== undefined) spec.figi = focused.figi;
  if (focused.exchange !== undefined) spec.exchange = focused.exchange;
  if (cls !== undefined) spec.assetClass = cls;
  return spec;
}

export interface PickerOptions {
  registry: Registry;
  recentLines(): readonly string[];
  initial?: string;
  onPick(entry: CommandSpec): void;
  onClose?(): void;
}

export function openAddComponentPicker(anchor: HTMLElement, opts: PickerOptions): PopoverHandle {
  const root = document.createElement("div");
  root.className = "picker";
  root.setAttribute("role", "dialog");
  root.setAttribute("aria-label", "Add component");
  let domain = -1;
  let selected = 0;
  let rows: CommandSpec[] = [];
  const list = document.createElement("div");
  list.className = "picker__list";
  list.setAttribute("role", "listbox");
  const count = document.createElement("div");
  count.className = "picker__count";
  const input = TextInput({ value: opts.initial ?? "", placeholder: "Filter functions", size: "md", label: "Filter functions", onInput: () => refresh() });
  input.el.classList.add("picker__input");
  const tabs = Tabs({
    items: [{ id: "all", label: "All" }, ...DOMAINS.map((_, i) => ({ id: String(i), label: DOMAIN_SHORT[i] ?? `D${i}` }))],
    activeId: "all",
    size: "function",
    onSelect: (id) => {
      domain = id === "all" ? -1 : Number(id);
      refresh();
    },
  });
  tabs.el.classList.add("picker__tabs");
  root.append(input.el, tabs.el, list, count);

  const render = (): void => {
    list.replaceChildren(
      ...rows.map((c, i) => {
        const row = document.createElement("div");
        row.className = `picker__row${i === selected ? " is-selected" : ""}`;
        row.setAttribute("role", "option");
        row.setAttribute("aria-selected", String(i === selected));
        row.dataset["code"] = c.code;
        const chip = document.createElement("span");
        chip.className = "ui-chip ui-chip--code";
        chip.textContent = c.code;
        const title = document.createElement("span");
        title.className = "picker__title";
        title.textContent = c.title;
        const meta = document.createElement("span");
        meta.className = "picker__meta";
        meta.textContent = `${c.aliases.length > 0 ? `${c.aliases.join(", ")} \u00b7 ` : ""}${c.scope}`;
        const kind = document.createElement("span");
        const has = opts.registry.findWidget(c.code) !== undefined;
        kind.className = `ui-chip ui-chip--tag${has ? " ui-chip--accent" : ""}`;
        kind.textContent = has ? "Widget" : "Placeholder";
        row.append(chip, title, meta, kind);
        return row;
      }),
    );
    count.textContent = `${rows.length} of ${COMMANDS.length} functions`;
  };
  const refresh = (): void => {
    const q = input.input.value;
    const inDomain = (c: CommandSpec): boolean => domain < 0 || c.domainIndex === domain;
    rows =
      q.trim() === ""
        ? COMMANDS.filter(inDomain)
        : rankCommands(q, COMMANDS, { limit: COMMANDS.length, filter: inDomain, recency: recencyFromLines(opts.recentLines()) }).map((r) => r.command);
    selected = 0;
    render();
  };
  let handle: PopoverHandle | undefined;
  const pick = (c: CommandSpec | undefined): void => {
    if (c === undefined) return;
    handle?.close();
    opts.onPick(c);
  };
  list.addEventListener("mousedown", (ev) => {
    const row = (ev.target as HTMLElement).closest<HTMLElement>("[data-code]");
    if (row === null) return;
    ev.preventDefault();
    pick(rows.find((c) => c.code === row.dataset["code"]));
  });
  input.input.addEventListener("keydown", (ev) => {
    if (ev.key === "ArrowDown" || ev.key === "ArrowUp") {
      ev.preventDefault();
      const n = rows.length;
      if (n > 0) selected = (selected + (ev.key === "ArrowDown" ? 1 : -1) + n) % n;
      render();
      list.querySelector(".is-selected")?.scrollIntoView?.({ block: "nearest" });
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      pick(rows[selected]);
    }
    ev.stopPropagation();
  });
  refresh();
  handle = openPopover(anchor, root, {
    width: 560,
    autoFocus: false,
    onClose: () => {
      input.destroy();
      tabs.destroy();
      opts.onClose?.();
    },
  });
  input.input.focus();
  return handle;
}
