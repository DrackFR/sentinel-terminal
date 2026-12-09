// Chart accessibility shared by every chart renderer (SPEC-0016 §4.5; review round 3, item 3):
//   - the chart is ONE focus stop (tabindex 0) whose accessible name is the output title and
//     subtitle (ids the dot-app host exposes as `data-sq-labelledby` on the output body) followed
//     by the chart kind and its keys;
//   - arrow keys move a focused point (the renderer's job) and a polite live region announces it;
//   - "Open as table" (key T, or the button) shows the same Arrow buffer through the Table renderer
//     (kit DataTable) in place of the plot, and "Back to chart" returns.
// The button is not a second tab stop while the chart shows (tabindex −1; T is the keyboard path).
import { Button } from "../../../../ui";
import { Disposer, el } from "../../shared/dom";
import type { OutputRenderer, OutputRendererHandle } from "../contracts";

let seq = 0;
function nextId(prefix: string): string {
  seq += 1;
  return `${prefix}-${seq}`;
}

/** The ids (space-separated) of the output title and subtitle, when a host exposes them. */
export function hostLabelIds(container: HTMLElement): string | undefined {
  const at = container.closest<HTMLElement>("[data-sq-labelledby]");
  const ids = at?.dataset["sqLabelledby"]?.trim() ?? "";
  return ids !== "" ? ids : undefined;
}

/** Accessible name of an element from its `aria-labelledby` ids (or `aria-label`); tests and tools. */
export function accessibleName(node: Element): string {
  const ids = node.getAttribute("aria-labelledby");
  if (ids !== null && ids.trim() !== "") {
    return ids
      .trim()
      .split(/\s+/)
      .map((id) => node.ownerDocument.getElementById(id)?.textContent?.trim() ?? "")
      .filter((t) => t !== "")
      .join(" · ");
  }
  return node.getAttribute("aria-label") ?? "";
}

export interface ChartA11y {
  /** Announces a focused point (series, x, value) through the polite live region. */
  announce(text: string): void;
  /** True when `ev` is the "open as table" key. */
  isTableKey(ev: KeyboardEvent): boolean;
  /** Toggles the table view (no-op without a data source). */
  toggleTable(): void;
  readonly tableOpen: boolean;
  setVisible(visible: boolean): void;
  dispose(): void;
}

export interface ChartA11yOptions {
  /** e.g. "Bar chart". */
  readonly kindLabel: string;
  /** Elements hidden while the table view shows (legend, plot). */
  readonly chartParts: readonly HTMLElement[];
  /** Current Arrow buffer of the output (the table view decodes the same bytes). */
  readonly data?: () => ArrayBuffer;
  /** The Table renderer (injected: the Table renderer itself draws a compact chart). */
  readonly table?: OutputRenderer;
  /** Called after the table view closes (repaint, refocus). */
  readonly onChartShown?: () => void;
}

/**
 * Wires the focus stop `focusEl` (already in `root`), the live region and the table view toggle.
 * `container` is the renderer's container (the host's output body).
 */
export function chartA11y(container: HTMLElement, root: HTMLElement, focusEl: HTMLElement, o: ChartA11yOptions): ChartA11y {
  const d = new Disposer();
  const hasTable = o.data !== undefined && o.table !== undefined;
  const keys = `Arrow keys move between points${hasTable ? "; T opens the data as a table" : ""}.`;
  const kind = el("span", "sq-sr-only", `${o.kindLabel}. ${keys}`);
  kind.id = nextId("sq-chart-name");
  const live = el("span", "sq-sr-only");
  live.setAttribute("aria-live", "polite");
  live.setAttribute("aria-atomic", "true");
  root.append(kind, live);
  focusEl.tabIndex = 0;
  focusEl.setAttribute("role", "application");
  const ids = hostLabelIds(container);
  focusEl.setAttribute("aria-labelledby", ids !== undefined ? `${ids} ${kind.id}` : kind.id);
  if (hasTable) focusEl.setAttribute("aria-keyshortcuts", "T");

  let open = false;
  let table: OutputRendererHandle | undefined;
  let tableHost: HTMLElement | undefined;
  let visible = true;
  const button = hasTable
    ? d.own(
        Button({
          label: "Open as table",
          variant: "ghost",
          size: "sm",
          onClick: () => toggle(),
        }),
      )
    : undefined;
  if (button !== undefined) {
    const tools = el("div", "sq-chart__tools");
    // The kit Button rewrites its class list on update: the hook is a data attribute.
    button.el.dataset["sqAction"] = "chart-table";
    button.el.tabIndex = -1;
    tools.append(button.el);
    root.prepend(tools);
  }

  const toggle = (): void => {
    if (o.data === undefined || o.table === undefined || button === undefined) return;
    if (!open) {
      open = true;
      for (const p of o.chartParts) p.hidden = true;
      tableHost = el("div", "sq-chart__table");
      root.append(tableHost);
      table = o.table.render(tableHost, o.data(), { size: "xs" });
      if (!visible) table.setVisible(false);
      button.update({ label: "Back to chart" });
      button.el.tabIndex = 0;
      root.classList.add("is-table");
      button.el.focus();
      live.textContent = "Showing the chart data as a table.";
      return;
    }
    open = false;
    table?.dispose();
    table = undefined;
    tableHost?.remove();
    tableHost = undefined;
    for (const p of o.chartParts) p.hidden = false;
    button.update({ label: "Open as table" });
    button.el.tabIndex = -1;
    root.classList.remove("is-table");
    o.onChartShown?.();
    focusEl.focus();
  };

  return {
    announce(text) {
      if (live.textContent !== text) live.textContent = text;
    },
    isTableKey: (ev) => hasTable && !ev.ctrlKey && !ev.metaKey && !ev.altKey && (ev.key === "t" || ev.key === "T"),
    toggleTable: toggle,
    get tableOpen() {
      return open;
    },
    setVisible(v) {
      visible = v;
      table?.setVisible(v);
    },
    dispose() {
      table?.dispose();
      table = undefined;
      tableHost?.remove();
      d.dispose();
      kind.remove();
      live.remove();
    },
  };
}
