// Read-only demo notebook preview (SPEC-0016 §4.3.2, M1): code cells highlighted in the code font
// with an execution-count gutter, markdown through the shared safe renderer, outputs as text
// summaries. Clearly a preview — live notebooks arrive with the embedded notebook engine (M3).
import { Statement } from "../../../ui";
import { renderMarkdown } from "../shared/markdown";
import { Disposer, el } from "../shared/dom";
import type { NotebookSnapshot } from "./extension-contract";
import { highlightCell } from "./highlight";

/**
 * Renders a text output summary. Whitespace-aligned tables (pandas-style frames) become a small
 * grid so columns line up without a fixed-width face; any other text stays preformatted.
 */
export function outputBlock(text: string): HTMLElement {
  const lines = text.split("\n");
  const cells = lines.map((l) => l.trim().split(/\s{2,}/));
  const counts = cells.map((c) => c.length);
  const n = Math.max(...counts);
  const body = cells.filter((c) => c.length === n);
  if (n < 2 || body.length < 2) return el("pre", "sq-code sq-nb__out", text);
  const grid = el("div", "sq-nb__out sq-nb__grid");
  grid.style.setProperty("grid-template-columns", `repeat(${n}, max-content)`);
  const tail: string[] = [];
  cells.forEach((c, i) => {
    if (c.length === n || (i === 0 && c.length === n - 1)) {
      const row = c.length === n ? c : ["", ...c];
      row.forEach((v) => {
        const cell = el("span", `sq-nb__gcell${i === 0 ? " is-head" : ""}${/^[-+−]?[\d.,]+%?$/.test(v) ? " is-num" : ""}`, v);
        grid.append(cell);
      });
    } else if ((lines[i] ?? "").trim() !== "") tail.push(lines[i] ?? "");
  });
  if (tail.length === 0) return grid;
  const box = el("div", "sq-nb__outbox");
  box.append(grid, el("div", "sq-nb__out sq-nb__outtail", tail.join("\n")));
  return box;
}

export interface NotebookPreview {
  readonly el: HTMLElement;
  show(snapshot: NotebookSnapshot, counts: ReadonlyMap<string, number>): void;
  /** Present mode hides code cells (outputs and markdown stay). */
  setPresent(on: boolean): void;
  selection(): readonly string[];
  onSelectionChange(cb: (ids: readonly string[]) => void): void;
  destroy(): void;
}

export function createNotebookPreview(): NotebookPreview {
  const d = new Disposer();
  const root = el("div", "sq-nb");
  root.dataset["sqNotebookPreview"] = "";
  const banner = el("div", "sq-nb__banner");
  const st = d.own(Statement({ lead: "Read-only preview.", rest: "Live notebooks arrive with the embedded notebook engine.", size: "sm" }));
  banner.append(st.el);
  const cellsHost = el("div", "sq-nb__cells");
  cellsHost.setAttribute("role", "list");
  root.append(banner, cellsHost);
  let selected: string[] = [];
  let listener: ((ids: readonly string[]) => void) | undefined;

  const paintSelection = (): void => {
    for (const c of cellsHost.querySelectorAll<HTMLElement>(".sq-nb__cell")) {
      const on = selected.includes(c.dataset["cellId"] ?? "");
      c.classList.toggle("is-selected", on);
      c.setAttribute("aria-selected", String(on));
    }
  };
  const select = (id: string, extend: boolean): void => {
    selected = extend ? (selected.includes(id) ? selected.filter((x) => x !== id) : [...selected, id]) : [id];
    paintSelection();
    listener?.(selected);
  };
  d.on<MouseEvent>(cellsHost, "click", (ev) => {
    const cell = (ev.target as HTMLElement).closest<HTMLElement>(".sq-nb__cell");
    const id = cell?.dataset["cellId"];
    if (id !== undefined) select(id, ev.ctrlKey || ev.metaKey || ev.shiftKey);
  });
  d.on<KeyboardEvent>(cellsHost, "keydown", (ev) => {
    const cells = [...cellsHost.querySelectorAll<HTMLElement>(".sq-nb__cell")].filter((c) => !c.hidden);
    const i = cells.indexOf(document.activeElement as HTMLElement);
    if (ev.key === "ArrowDown" || ev.key === "ArrowUp" || ev.key === "j" || ev.key === "k") {
      ev.preventDefault();
      const next = cells[Math.max(0, Math.min(cells.length - 1, i + (ev.key === "ArrowDown" || ev.key === "j" ? 1 : -1)))];
      next?.focus();
    } else if ((ev.key === "Enter" || ev.key === " ") && i >= 0) {
      ev.preventDefault();
      const id = cells[i]?.dataset["cellId"];
      if (id !== undefined) select(id, ev.shiftKey);
    }
  });

  return {
    el: root,
    show(snap, counts) {
      cellsHost.replaceChildren();
      selected = selected.filter((id) => snap.cells.some((c) => c.id === id));
      snap.cells.forEach((c, i) => {
        const cell = el("article", `sq-nb__cell sq-nb__cell--${c.type}`);
        cell.dataset["cellId"] = c.id;
        cell.setAttribute("role", "listitem");
        cell.tabIndex = i === 0 ? 0 : -1;
        cell.setAttribute("aria-label", `${c.type} cell ${i + 1}`);
        const gutter = el("div", "sq-nb__gutter");
        const body = el("div", "sq-nb__body");
        if (c.type === "markdown") {
          const md = el("div", "sq-nb__md sq-md");
          md.append(renderMarkdown(c.source));
          body.append(md);
        } else {
          const n = counts.get(c.id);
          gutter.textContent = c.type === "code" ? `[${n === undefined ? " " : String(n)}]:` : "";
          const src = el("pre", "sq-code sq-nb__src");
          if (c.type === "code") highlightCell(c.source, src);
          else src.textContent = c.source;
          body.append(src);
          if (c.outputSummary !== undefined && c.outputSummary !== "") {
            body.append(outputBlock(c.outputSummary));
          }
        }
        cell.append(gutter, body);
        cellsHost.append(cell);
      });
      paintSelection();
    },
    setPresent(on) {
      root.classList.toggle("is-present", on);
    },
    selection: () => [...selected],
    onSelectionChange(cb) {
      listener = cb;
    },
    destroy() {
      d.dispose();
      root.remove();
    },
  };
}
