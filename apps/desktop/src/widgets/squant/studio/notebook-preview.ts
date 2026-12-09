// Read-only demo notebook preview (SPEC-0016 §4.3.2, M1): code cells highlighted in the code font
// with an execution gutter (count, status, run time, collapse caret) and indentation guides,
// markdown through the shared safe renderer, outputs from the text summaries. Output summaries are
// text only (§4.8.1); image/HTML outputs arrive as placeholder lines that the preview renders:
//   [chart: .APP output] caption   → the app's demo output drawn with the pack renderer (lazily)
//   [app: .APP] caption            → a compact app card (title, KPIs, Open .APP)
//   [elapsed: 0.42 s]              → the cell's run time in the gutter
// Clearly a preview — live notebooks arrive with the embedded notebook engine (M3).
import { Button, Chip, type Column, DataTable, Statement, icon } from "../../../ui";
import type { OutputKind, OutputRendererHandle } from "../apps/contracts";
import type { LoadAppServices, RendererLookup } from "../shared/services";
import { arrowInfo, renderOptions } from "../shared/arrow";
import { renderMarkdown } from "../shared/markdown";
import { Disposer, el } from "../shared/dom";
import { subtitleMeta } from "../shared/wire";
import { type DemoOutput, findDemoApp } from "../demo/apps";
import { demoAppRun, resolveDerivedOutputs } from "../demo/projects";
import { DEMO_AS_OF } from "../demo/universe";
import type { NotebookCellView, NotebookSnapshot } from "./extension-contract";
import { fullText } from "../sqq/text";
import { cellTokens, renderLine, toLines } from "./highlight";

// ---- Output summaries ----

export type OutputPart =
  | { readonly kind: "text"; readonly text: string }
  | { readonly kind: "chart"; readonly app: string; readonly output: string; readonly caption: string }
  | { readonly kind: "app"; readonly app: string; readonly caption: string };

const PLACEHOLDER = /^\[(chart|app): \.([A-Z][A-Z0-9]*)(?: ([\w-]+))?\]\s*(.*)$/;
const ELAPSED = /^\[elapsed: ([^\]]{1,16})\]$/;

/** Splits an output summary into text blocks and placeholders; returns the run time line apart. */
export function parseOutputSummary(summary: string): { parts: OutputPart[]; elapsed: string | undefined } {
  const parts: OutputPart[] = [];
  let elapsed: string | undefined;
  let buf: string[] = [];
  const flush = (): void => {
    const text = buf.join("\n").replace(/^\n+|\n+$/g, "");
    if (text !== "") parts.push({ kind: "text", text });
    buf = [];
  };
  for (const line of summary.split("\n")) {
    const e = ELAPSED.exec(line.trim());
    if (e !== null) {
      elapsed = e[1];
      continue;
    }
    const m = PLACEHOLDER.exec(line.trim());
    if (m === null) {
      buf.push(line);
      continue;
    }
    flush();
    const app = m[2] ?? "";
    if (m[1] === "chart") parts.push({ kind: "chart", app, output: m[3] ?? "", caption: m[4] ?? "" });
    else parts.push({ kind: "app", app, caption: m[4] ?? "" });
  }
  flush();
  return { parts, elapsed };
}

const NUM = /^[-+−]?[\d.,]+%?$/;

/**
 * Renders a text output summary. Whitespace-aligned tables (data-frame style) become a kit
 * DataTable so columns line up without a fixed-width face; any other text stays preformatted.
 */
export function outputBlock(text: string, d?: Disposer): HTMLElement {
  const lines = text.split("\n");
  const cells = lines.map((l) => l.trim().split(/\s{2,}/));
  const n = Math.max(...cells.map((c) => c.length));
  const body = cells.filter((c) => c.length === n);
  if (n < 2 || body.length < 2) return el("pre", "sq-code sq-nb__out sq-nb__out--text", text);
  let header: string[] | undefined;
  const rows: string[][] = [];
  const tail: string[] = [];
  cells.forEach((c, i) => {
    if (i === 0 && (c.length === n || c.length === n - 1) && c.some((v) => v !== "" && !NUM.test(v))) header = c.length === n ? c : ["", ...c];
    else if (c.length === n) rows.push(c);
    else if ((lines[i] ?? "").trim() !== "") tail.push((lines[i] ?? "").trim());
  });
  const head = header ?? Array.from({ length: n }, () => "");
  const numeric = head.map((_, ci) => rows.length > 0 && rows.every((r) => NUM.test(r[ci] ?? "")));
  const columns: Column<number>[] = head.map((h, ci) => {
    const w = Math.max(Math.ceil(h.length * 1.2), ...rows.map((r) => (r[ci] ?? "").length));
    return {
      id: `c${ci}`,
      header: h,
      align: numeric[ci] === true ? "right" : "left",
      width: `${Math.min(220, Math.max(28, w * 7 + 14))}px`,
      value: (r: number) => rows[r]?.[ci] ?? "",
    };
  });
  const table = DataTable<number>({ columns, rows: rows.map((_, i) => i), rowKey: (r) => String(r), size: "xs" });
  d?.own(table);
  const box = el("div", "sq-nb__out sq-nb__frame");
  box.append(table.el);
  if (tail.length > 0) box.append(el("div", "sq-nb__outtail", tail.join(" · ")));
  return box;
}

// ---- Demo-rendered outputs (charts, app cards) ----
// Drawn from the sample-app generators at the preview's as_of (the project's), the same runs that
// the `[derived: …]` text outputs are computed from (demo/projects.ts), so text and charts agree.

function renderOutput(find: RendererLookup, frame: HTMLElement, out: DemoOutput, extra: Readonly<Record<string, unknown>> = {}): OutputRendererHandle | undefined {
  const r = find(out.kind as OutputKind);
  if (r === undefined) return undefined;
  const opts = { ...renderOptions(arrowInfo(out.arrow).metadata), ...extra };
  return r.render(frame, out.arrow, opts);
}

const KIND_LABEL: Readonly<Partial<Record<OutputKind, string>>> = { Bar: "bar", Line: "line", TimeSeries: "time series", Radar: "radar", Choropleth: "map", Kpi: "figures", Table: "table" };

// ---- Preview ----

export interface NotebookPreviewOptions {
  /** Draw chart and app placeholders from the demo app generators (demo client only). */
  readonly demo?: boolean;
  /** Opens a function / app code (the app card's "Open .APP"). */
  readonly openCommand?: (code: string) => void;
  /** Loads the renderers (the `apps` chunk); without it chart outputs stay placeholders. */
  readonly loadApps?: LoadAppServices;
  /** Initial as_of of the demo outputs (RFC 3339 UTC; default: the demo as-of). */
  readonly asOf?: string;
}

export interface NotebookPreview {
  readonly el: HTMLElement;
  show(snapshot: NotebookSnapshot, counts: ReadonlyMap<string, number>): void;
  /** Present mode hides code cells (outputs and markdown stay). */
  setPresent(on: boolean): void;
  /**
   * The project's resolved as_of (an RFC 3339 instant): demo outputs re-render at it when it
   * changes, unless `rerender` is false (the caller shows a notebook right after).
   */
  setAsOf(asOf: string, rerender?: boolean): void;
  selection(): readonly string[];
  onSelectionChange(cb: (ids: readonly string[]) => void): void;
  destroy(): void;
}

export function createNotebookPreview(opts: NotebookPreviewOptions = {}): NotebookPreview {
  const d = new Disposer();
  const root = el("div", "sq-nb");
  root.dataset["sqNotebookPreview"] = "";
  root.dataset["asOf"] = opts.asOf ?? DEMO_AS_OF;
  const banner = el("div", "sq-nb__banner");
  const st = d.own(Statement({ lead: "Read-only preview.", rest: "Live notebooks arrive with the embedded notebook engine.", size: "sm" }));
  fullText(st.el);
  const meta = el("span", "sq-nb__meta");
  banner.append(st.el, meta);
  const cellsHost = el("div", "sq-nb__cells");
  cellsHost.setAttribute("role", "list");
  root.append(banner, cellsHost);
  let selected: string[] = [];
  let listener: ((ids: readonly string[]) => void) | undefined;
  const collapsed = new Set<string>();
  let cellD = new Disposer();
  d.add(() => cellD.dispose());
  let asOf = opts.asOf ?? DEMO_AS_OF;
  let shown: { snap: NotebookSnapshot; counts: ReadonlyMap<string, number> } | undefined;
  const demoOutputs = (app: string): readonly DemoOutput[] | undefined => (opts.demo === true && opts.loadApps !== undefined ? demoAppRun(app, asOf) : undefined);

  // Lazy output frames: drawn when scrolled into view. Without an IntersectionObserver (no layout
  // engine, e.g. tests) DOM-only outputs draw right after paint and canvas charts stay deferred.
  const lazy = new Map<Element, () => void>();
  const io =
    typeof IntersectionObserver === "function"
      ? new IntersectionObserver(
          (entries) => {
            for (const e of entries) {
              if (!e.isIntersecting) continue;
              const run = lazy.get(e.target);
              lazy.delete(e.target);
              io?.unobserve(e.target);
              run?.();
            }
          },
          { rootMargin: "200px 0px" },
        )
      : undefined;
  d.add(() => io?.disconnect());
  const whenVisible = (frame: HTMLElement, run: () => void, cd: Disposer, needsLayout = false): void => {
    if (io !== undefined) {
      lazy.set(frame, run);
      io.observe(frame);
      cd.add(() => {
        lazy.delete(frame);
        io.unobserve(frame);
      });
      return;
    }
    if (needsLayout) {
      frame.dataset["deferred"] = "true";
      return;
    }
    const t = setTimeout(run, 0);
    cd.add(() => clearTimeout(t));
  };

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
    const target = ev.target as HTMLElement;
    const fold = target.closest<HTMLElement>("[data-fold]");
    if (fold !== null) {
      const id = fold.dataset["fold"] ?? "";
      if (collapsed.has(id)) collapsed.delete(id);
      else collapsed.add(id);
      paintFold(id);
      return;
    }
    if (target.closest("button, a, .sq-nb__chart, .sq-nb__app") !== null) return;
    const cell = target.closest<HTMLElement>(".sq-nb__cell");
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

  const paintFold = (id: string): void => {
    const cell = [...cellsHost.querySelectorAll<HTMLElement>(".sq-nb__cell")].find((c) => c.dataset["cellId"] === id);
    if (cell === undefined) return;
    const on = collapsed.has(id);
    cell.classList.toggle("is-collapsed", on);
    const caret = cell.querySelector<HTMLElement>(".sq-nb__caret");
    if (caret !== null) {
      caret.replaceChildren(icon(on ? "chevron-right" : "chevron-down", 10));
      caret.setAttribute("aria-expanded", String(!on));
      caret.setAttribute("aria-label", on ? "Expand cell source" : "Collapse cell source");
    }
  };

  // ---- Outputs ----
  const chartFrame = (p: Extract<OutputPart, { kind: "chart" }>, cd: Disposer): HTMLElement => {
    const box = el("figure", "sq-nb__chart");
    box.dataset["sqChart"] = `${p.app}:${p.output}`;
    const head = el("figcaption", "sq-nb__chart-head");
    const frame = el("div", "sq-nb__chart-frame");
    const outs = demoOutputs(p.app);
    const out = outs?.find((o) => o.id === p.output) ?? outs?.find((o) => o.kind !== "Table" && o.kind !== "Text" && o.kind !== "Kpi");
    head.append(
      fullText(el("span", "sq-nb__chart-title", p.caption !== "" ? p.caption : `${p.app} · ${p.output}`)),
      el("span", "sq-nb__chart-src", `.${p.app} · ${out !== undefined ? (KIND_LABEL[out.kind as OutputKind] ?? out.kind) : "chart"}${opts.demo === true ? " · Demo data" : ""}`),
    );
    // The chart's own window and units (the generator's subtitle), so the caption never has to state them.
    const subText = out !== undefined ? subtitleMeta(arrowInfo(out.arrow).metadata) : undefined;
    if (subText !== undefined && subText !== "") head.insertBefore(fullText(el("span", "sq-nb__chart-sub", subText)), head.lastElementChild);
    if (out !== undefined) box.dataset["asOf"] = asOf;
    box.append(head, frame);
    if (out === undefined) {
      frame.append(cd.own(Statement({ lead: "Chart output.", rest: "Rendered outputs arrive with the embedded notebook engine.", size: "sm" })).el);
      frame.classList.add("is-placeholder");
      return box;
    }
    const load = opts.loadApps;
    whenVisible(
      frame,
      () => {
        if (cd.disposed || load === undefined) return;
        const failed = (): void => {
          frame.replaceChildren(el("span", "sq-nb__outtail", "This output could not be drawn."));
        };
        load().then((apps) => {
          if (cd.disposed) return;
          try {
            const h = renderOutput(apps.findRenderer, frame, out);
            if (h !== undefined) cd.add(() => h.dispose());
            box.dataset["rendered"] = "true";
          } catch {
            failed();
          }
        }, failed);
      },
      cd,
      true,
    );
    return box;
  };

  const appCard = (p: Extract<OutputPart, { kind: "app" }>, cd: Disposer): HTMLElement => {
    const card = el("div", "sq-nb__app");
    card.dataset["sqAppCard"] = p.app;
    const def = findDemoApp(p.app);
    const head = el("div", "sq-nb__app-head");
    head.append(cd.own(Chip({ text: `.${p.app}`, kind: "code" })).el);
    const titles = el("div", "sq-nb__app-titles");
    titles.append(el("span", "sq-nb__app-title", def?.spec.title ?? p.app), fullText(el("span", "sq-nb__app-meta", p.caption !== "" ? p.caption : def !== undefined ? `v${def.version} · dot app` : "app")));
    head.append(titles);
    if (opts.openCommand !== undefined) {
      const open = opts.openCommand;
      const b = cd.own(Button({ label: `Open .${p.app}`, icon: "detach", variant: "glass", size: "sm", onClick: () => open(`.${p.app}`) }));
      b.el.dataset["sqAction"] = "open-app";
      head.append(b.el);
    }
    card.append(head);
    const outs = demoOutputs(p.app);
    const kpi = outs?.find((o) => o.kind === "Kpi");
    if (kpi !== undefined) card.dataset["asOf"] = asOf;
    const load = opts.loadApps;
    if (kpi !== undefined) {
      const figs = el("div", "sq-nb__app-kpis");
      card.append(figs);
      whenVisible(
        card,
        () => {
          if (cd.disposed || load === undefined) return;
          load().then(
            (apps) => {
              if (cd.disposed) return;
              try {
                const h = renderOutput(apps.findRenderer, figs, kpi, { size: "h3" });
                if (h !== undefined) cd.add(() => h.dispose());
              } catch {
                figs.remove();
              }
            },
            () => figs.remove(),
          );
        },
        cd,
      );
    }
    const outsLine = def?.spec.outputs.map((o) => o.title ?? o.id).slice(0, 6);
    if (outsLine !== undefined && outsLine.length > 0) card.append(el("div", "sq-nb__app-foot", `Outputs · ${outsLine.join(" · ")}`));
    return card;
  };

  // ---- Cells ----
  const codeCell = (c: NotebookCellView, n: number | undefined, cell: HTMLElement, gutter: HTMLElement, body: HTMLElement, cd: Disposer): void => {
    const text = c.outputSummary !== undefined && c.outputSummary !== "" ? (opts.demo === true ? resolveDerivedOutputs(c.outputSummary, asOf) : c.outputSummary) : undefined;
    const summary = text !== undefined ? parseOutputSummary(text) : undefined;
    const ran = summary !== undefined;
    const caret = el("button", "sq-nb__caret");
    caret.type = "button";
    caret.dataset["fold"] = c.id;
    caret.tabIndex = -1;
    const count = el("span", "sq-nb__count", `[${n === undefined ? " " : String(n)}]`);
    const top = el("div", "sq-nb__gline");
    top.append(caret, count);
    const status = el("div", `sq-nb__gstatus${ran ? " is-ran" : ""}`);
    status.append(el("span", "sq-nb__dot"), el("span", "sq-nb__time", ran ? (summary.elapsed ?? "ran") : "idle"));
    status.title = ran ? `Ran${summary.elapsed !== undefined ? ` in ${summary.elapsed}` : ""} (saved output)` : "Not run in this preview";
    gutter.append(top, status);

    const lines = toLines(cellTokens(c.source));
    while (lines.length > 1 && (lines[lines.length - 1] as readonly unknown[]).length === 0) lines.pop();
    const src = el("div", "sq-code sq-nb__src");
    src.setAttribute("role", "group");
    src.setAttribute("aria-label", `Source of cell ${n ?? ""}`.trim());
    for (const l of lines) {
      const row = el("div", "sq-nb__line");
      renderLine(l, row);
      if (row.childNodes.length === 0) row.append(document.createTextNode(" "));
      src.append(row);
    }
    const fold = el("button", "sq-nb__fold");
    fold.type = "button";
    fold.dataset["fold"] = c.id;
    fold.append(el("span", "sq-nb__fold-dots", "⋯"), el("span", "", `${lines.length} line${lines.length === 1 ? "" : "s"} hidden`));
    body.append(src, fold);
    if (summary !== undefined) {
      const outs = el("div", "sq-nb__outs");
      for (const p of summary.parts) {
        if (p.kind === "text") outs.append(outputBlock(p.text, cd));
        else if (p.kind === "chart") outs.append(chartFrame(p, cd));
        else outs.append(appCard(p, cd));
      }
      if (outs.childElementCount > 0) body.append(outs);
    }
    cell.classList.toggle("is-ran", ran);
  };

  return {
    el: root,
    show(snap, counts) {
      shown = { snap, counts };
      cellD.dispose();
      cellD = new Disposer();
      const cd = cellD;
      cellsHost.replaceChildren();
      selected = selected.filter((id) => snap.cells.some((c) => c.id === id));
      const nCode = snap.cells.filter((c) => c.type === "code").length;
      meta.textContent = `${snap.cells.length} cells · ${nCode} code · rev ${snap.revision.slice(0, 8)}`;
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
        } else if (c.type === "code") {
          codeCell(c, counts.get(c.id), cell, gutter, body, cd);
        } else {
          body.append(el("pre", "sq-code sq-nb__src sq-nb__src--raw", c.source));
        }
        cell.append(gutter, body);
        cellsHost.append(cell);
        if (c.type === "code") paintFold(c.id);
      });
      paintSelection();
    },
    setPresent(on) {
      root.classList.toggle("is-present", on);
    },
    setAsOf(v, rerender = true) {
      if (v === asOf) return;
      asOf = v;
      root.dataset["asOf"] = v;
      // Only the demo outputs depend on it: re-render the shown notebook (selection and folds stay).
      if (rerender && shown !== undefined && opts.demo === true) this.show(shown.snap, shown.counts);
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
