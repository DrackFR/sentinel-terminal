// Help Center → Examples (SPEC-0016 §4.11): catalogue (kit DataTable, Title · Asset Class ·
// Workflow, sortable) with search and asset-class / workflow filter chips (with counts); selecting a
// row fills the detail pane (hero with actions, live thumbnail, facts, datasets with their state,
// safe-markdown description). Data: `studio.examples.list/get`, `catalog.datasets`.
import { Button, Chip, DataTable, DemoBadge, EmptyState, KeyValue, Statement, TextInput, attachTooltip } from "../../../ui";
import type { Column, Tone } from "../../../ui";
import { thumbnailCanvas } from "../featured/thumbnails";
import { Disposer, el, label } from "../shared/dom";
import type { DatasetInfo, ExampleDef } from "../shared/dto";
import type { SquantTabEnv } from "../shared/env";
import { markdownElement } from "../shared/markdown";
import { openAddDialog } from "./add-dialog";
import { type DatasetState, type HelpData, datasetState } from "./data";

export interface ExamplesSection {
  readonly el: HTMLElement;
  /** Resolves once the catalogue is listed. */
  readonly ready: Promise<void>;
  select(id: string): void;
  unmount(): void;
}

/** Lower-case search haystack of an example. */
function haystack(ex: ExampleDef): string {
  return [ex.title, ex.asset_class, ex.workflow, ex.id, ex.app ?? "", ex.kind, ex.description].join(" ").toLowerCase();
}

/** True when every whitespace token of `query` occurs in the example's text. */
export function matchesQuery(ex: ExampleDef, query: string): boolean {
  const tokens = query.toLowerCase().split(/\s+/).filter((t) => t !== "");
  if (tokens.length === 0) return true;
  const h = haystack(ex);
  return tokens.every((t) => h.includes(t));
}

const unique = (xs: readonly string[]): string[] => [...new Set(xs)].sort((a, b) => a.localeCompare(b));

export function kindLabel(ex: ExampleDef): string {
  if (ex.kind === "tutorial") return "Tutorial";
  return ex.app !== null ? "Sample app" : "Notebook example";
}

/** Chip tone of a dataset state (status chips; warn marks anything that is not live data). */
export function stateTone(state: DatasetState): Tone {
  return state === "available" ? "neutral" : "warn";
}

/** Section header: 11px uppercase label on a hairline, optional right-hand meta. */
function sectionHead(text: string, meta?: string): HTMLElement {
  const h = el("div", "sq-hx__section");
  h.append(el("span", "sq-hx__section-label", text));
  if (meta !== undefined) h.append(el("span", "sq-hx__section-meta", meta));
  return h;
}

export function mountExamples(env: SquantTabEnv, data: HelpData): ExamplesSection {
  const d = new Disposer();
  const root = el("section", "sq-hx");
  root.dataset["sqHelpTab"] = "examples";
  const main = el("div", "sq-hx__main");
  const detail = el("aside", "sq-hx__detail");
  detail.dataset["sqHelpDetail"] = "";
  detail.setAttribute("aria-live", "polite");
  root.append(main, detail);

  const intro = d.own(Statement({ lead: "See how to research with SQuant through real-world examples,", rest: "then add one to your projects and make it your own.", size: "md" }));
  intro.el.classList.add("sq-hx__intro");
  const toolbar = el("div", "sq-hx__toolbar");
  const count = el("span", "sq-hx__count");
  count.setAttribute("aria-live", "polite");
  const filters = el("div", "sq-hx__filters");
  const tableBox = el("div", "sq-hx__table");
  const emptyBox = el("div", "sq-hx__none");
  emptyBox.hidden = true;
  main.append(intro.el, toolbar, filters, tableBox, emptyBox);

  let all: readonly ExampleDef[] = [];
  let catalog: readonly DatasetInfo[] = [];
  let query = "";
  const activeAsset = new Set<string>();
  const activeWorkflow = new Set<string>();
  let selected: string | undefined;
  let pending: string | undefined;
  let token = 0;
  let detailD = new Disposer();
  d.add(() => detailD.dispose());

  // ---- Search (with clear button) ----
  const searchBox = el("div", "sq-hx__searchbox");
  const search = d.own(
    TextInput({
      value: "",
      placeholder: "Search examples, apps, workflows",
      size: "md",
      label: "Search examples",
      onInput: (v) => {
        query = v;
        refresh();
      },
      onCancel: () => setQuery(""),
    }),
  );
  search.el.classList.add("sq-hx__search");
  const clear = d.own(Button({ icon: "close", iconOnly: true, label: "Clear search", variant: "ghost", size: "sm", onClick: () => setQuery("") }));
  clear.el.classList.add("sq-hx__clear");
  searchBox.append(search.el, clear.el);
  const resetBtn = d.own(Button({ label: "Clear filters", variant: "ghost", size: "sm", onClick: () => resetFilters() }));
  resetBtn.el.classList.add("sq-hx__reset");
  resetBtn.el.dataset["sqAction"] = "clear-filters";
  toolbar.append(searchBox, resetBtn.el, count);

  function setQuery(v: string): void {
    query = v;
    search.update({ value: v });
    refresh();
  }

  const columns: Column<ExampleDef>[] = [
    {
      id: "title",
      header: "Title",
      width: "minmax(0, 2.4fr)",
      value: (r) => r.title,
      render: (r) => {
        const span = el("span", "sq-hx__title-cell");
        const t = el("span", "sq-hx__title-text", r.title);
        attachTooltip(t, r.title);
        span.append(t);
        if (r.kind === "tutorial") span.append(el("span", "sq-hx__kind", "Tutorial"));
        else if (r.app !== null) span.append(el("span", "sq-hx__app", r.app));
        return span;
      },
    },
    {
      id: "asset_class",
      header: "Asset Class",
      width: "minmax(0, 1fr)",
      value: (r) => r.asset_class,
      render: (r) => {
        const chip = Chip({ text: r.asset_class, kind: "code" });
        chip.el.classList.add("sq-hx__ac");
        return chip.el;
      },
    },
    { id: "workflow", header: "Workflow", width: "minmax(0, 1fr)", value: (r) => r.workflow },
  ];
  const table = d.own(
    DataTable<ExampleDef>({
      columns,
      rows: [],
      rowKey: (r) => r.id,
      onSelect: (id) => show(id),
      onActivate: (id) => {
        const ex = all.find((e) => e.id === id);
        if (ex?.app !== null && ex?.app !== undefined) env.openCommand(ex.app);
      },
    }),
  );
  table.el.setAttribute("aria-label", "Examples");
  tableBox.append(table.el);

  const empty = d.own(EmptyState({ lead: "No examples match.", rest: "Try another word, or clear the search and filters.", actions: [{ label: "Clear search and filters", onClick: () => resetFilters() }] }));
  emptyBox.append(empty.el);

  // ---- Filters (chips with counts, multi-select per row) ----
  interface FilterChip {
    readonly chip: ReturnType<typeof Chip>;
    readonly value: string;
    readonly active: Set<string>;
    readonly n: number;
  }
  const chips: FilterChip[] = [];
  d.add(() => chips.splice(0).forEach((c) => c.chip.destroy()));
  const paintChip = (f: FilterChip): void => {
    const on = f.active.has(f.value);
    f.chip.update({ active: on });
    f.chip.el.setAttribute("aria-pressed", String(on));
    f.chip.el.append(el("span", "sq-hx__chip-n", String(f.n)));
  };
  const filterRow = (name: string, values: readonly string[], counts: ReadonlyMap<string, number>, active: Set<string>, attr: string): HTMLElement => {
    const row = el("div", "sq-hx__filter-row");
    row.append(label(name, "sq-label sq-hx__filter-label"));
    const box = el("div", "sq-hx__chips");
    box.setAttribute("role", "group");
    box.setAttribute("aria-label", `Filter by ${name.toLowerCase()}`);
    for (const v of values) {
      const f: FilterChip = {
        value: v,
        active,
        n: counts.get(v) ?? 0,
        chip: Chip({
          text: v,
          kind: "tag",
          onClick: () => {
            if (active.has(v)) active.delete(v);
            else active.add(v);
            paintChip(f);
            refresh();
          },
        }),
      };
      f.chip.el.dataset[attr] = v;
      f.chip.el.classList.add("sq-hx__filter");
      chips.push(f);
      paintChip(f);
      box.append(f.chip.el);
    }
    row.append(box);
    return row;
  };

  function resetFilters(): void {
    query = "";
    search.update({ value: "" });
    activeAsset.clear();
    activeWorkflow.clear();
    for (const f of chips) paintChip(f);
    refresh();
  }

  const visible = (): ExampleDef[] =>
    all.filter((ex) => (activeAsset.size === 0 || activeAsset.has(ex.asset_class)) && (activeWorkflow.size === 0 || activeWorkflow.has(ex.workflow)) && matchesQuery(ex, query));

  function refresh(): void {
    const rows = visible();
    table.update({ rows, ...(selected !== undefined ? { selectedKey: selected } : {}) });
    count.textContent = rows.length === all.length ? `${all.length} examples` : `${rows.length} of ${all.length} examples`;
    const none = rows.length === 0 && all.length > 0;
    tableBox.dataset["empty"] = String(none);
    tableBox.hidden = none;
    emptyBox.hidden = !none;
    clear.el.hidden = query === "";
    resetBtn.el.hidden = activeAsset.size === 0 && activeWorkflow.size === 0 && query === "";
  }

  // ---- Detail pane ----
  const showEmpty = (): void => {
    detailD.dispose();
    detailD = new Disposer();
    const box = el("div", "sq-hx__empty");
    box.append(detailD.own(Statement({ lead: "Select an example.", rest: "Its description, datasets and a live preview appear here.", size: "sm" })).el);
    if (env.demo) box.append(detailD.own(Statement({ lead: "Demo data", rest: "— deterministic sample values, not market data.", size: "sm" })).el);
    detail.replaceChildren(box);
    detail.dataset["state"] = "empty";
  };

  const renderDetail = (ex: ExampleDef): void => {
    detailD.dispose();
    detailD = new Disposer();
    const dd = detailD;

    // Hero: eyebrow, display title, chips, actions.
    const head = el("header", "sq-hx__dhead");
    const eyebrow = el("div", "sq-hx__eyebrow", ex.app !== null ? `${kindLabel(ex)} · ${ex.app}` : kindLabel(ex));
    const title = el("h2", "sq-hx__dtitle", ex.title);
    const chipRow = el("div", "sq-hx__dchips");
    chipRow.append(dd.own(Chip({ text: ex.asset_class, kind: "code" })).el, dd.own(Chip({ text: ex.workflow, kind: "tag" })).el);
    const states = ex.datasets.map((ds) => datasetState(ds, catalog, env.demo).state);
    if (env.demo || ex.datasets.length === 0 || states.some((s) => s !== "available")) {
      const badge = dd.own(DemoBadge());
      badge.el.classList.add("sq-hx__demo");
      chipRow.append(badge.el);
    }
    const actions = el("div", "sq-hx__actions");
    const add = dd.own(Button({ label: "Add to my projects", icon: "plus", variant: "accent", size: "md", onClick: () => openAddDialog(add.el, env, data, ex) }));
    add.el.dataset["sqAction"] = "add-to-projects";
    actions.append(add.el);
    if (ex.app !== null) {
      const code = ex.app;
      const open = dd.own(Button({ label: "Open app", icon: "detach", variant: "glass", size: "md", title: `Open ${code} in a new panel`, onClick: () => env.openCommand(code) }));
      open.el.dataset["sqAction"] = "open-app";
      actions.append(open.el);
    }
    if (ex.guide !== "") {
      const article = ex.guide;
      const guide = dd.own(Button({ label: "Guide", icon: "doc", variant: "ghost", size: "md", onClick: () => env.openHelp("guide", article) }));
      guide.el.dataset["sqAction"] = "open-guide";
      actions.append(guide.el);
    }
    head.append(eyebrow, title, chipRow, actions);

    const parts: HTMLElement[] = [head];
    if (ex.app !== null) {
      const frame = el("figure", "sq-hx__thumb");
      frame.append(thumbnailCanvas(ex.app, `${ex.title} preview`));
      const cap = el("figcaption", "sq-hx__thumb-cap", "Live preview from the demo generator");
      frame.append(cap);
      parts.push(frame);
    }

    const facts = dd.own(
      KeyValue({
        dense: true,
        groups: [
          {
            rows: [
              { key: "Asset class", value: ex.asset_class },
              { key: "Workflow", value: ex.workflow },
              { key: "Kind", value: kindLabel(ex) },
              ...(ex.app !== null ? [{ key: "App", value: ex.app }] : []),
              { key: "Notebook", value: ex.notebook },
            ],
          },
        ],
      }),
    );
    facts.el.classList.add("sq-hx__facts");
    // Values are cut with an ellipsis in a narrow pane: each carries its full text as a tooltip.
    for (const v of facts.el.querySelectorAll<HTMLElement>(".ui-kv__value")) v.title = v.textContent ?? "";

    const dsBox = el("section", "sq-hx__datasets");
    dsBox.append(sectionHead("Datasets", ex.datasets.length === 0 ? "none catalogued" : String(ex.datasets.length)));
    const list = el("ul", "sq-hx__ds-list");
    for (const ds of ex.datasets) {
      const st = datasetState(ds, catalog, env.demo);
      const li = el("li", "sq-hx__ds");
      li.dataset["dataset"] = ds.id;
      li.dataset["state"] = st.state;
      const name = el("span", "sq-hx__ds-id", ds.id);
      const t = el("span", "sq-hx__ds-title", st.title ?? "");
      if (st.title !== undefined) attachTooltip(t, st.title);
      const chip = dd.own(Chip({ text: st.state, kind: "status", tone: stateTone(st.state) }));
      li.append(name, t, chip.el);
      list.append(li);
    }
    if (ex.datasets.length === 0) {
      const li = el("li", "sq-hx__ds-none");
      li.append(dd.own(Statement({ lead: "No catalogued dataset.", rest: "This example's data has no dataset yet, so it runs on demo data only.", size: "sm" })).el);
      list.append(li);
    }
    dsBox.append(list);

    const about = el("section", "sq-hx__about");
    about.append(sectionHead("About this example"), markdownElement(ex.description, "sq-hx__desc"));
    const factsBox = el("section", "sq-hx__factsbox");
    factsBox.append(sectionHead("Details"), facts.el);
    parts.push(factsBox, dsBox, about);
    detail.replaceChildren(...parts);
    detail.dataset["state"] = "selected";
    detail.dataset["exampleId"] = ex.id;
    detail.scrollTop = 0;
  };

  function show(id: string): void {
    const ex = all.find((e) => e.id === id);
    if (ex === undefined) return;
    selected = id;
    renderDetail(ex);
    const mine = (token += 1);
    // The list may carry summaries only (M2): refresh from `studio.examples.get`.
    data.example(id).then(
      (full) => {
        if (mine !== token || d.disposed || selected !== id) return;
        if (full.description !== ex.description || full.datasets.length !== ex.datasets.length) renderDetail(full);
      },
      () => undefined,
    );
  }

  const counted = (xs: readonly string[]): Map<string, number> => {
    const m = new Map<string, number>();
    for (const x of xs) m.set(x, (m.get(x) ?? 0) + 1);
    return m;
  };

  const ready = Promise.all([data.examples(), data.datasets()]).then(
    ([list, ds]) => {
      if (d.disposed) return;
      all = list;
      catalog = ds;
      filters.replaceChildren(
        filterRow("Asset class", unique(list.map((e) => e.asset_class)), counted(list.map((e) => e.asset_class)), activeAsset, "assetClass"),
        filterRow("Workflow", unique(list.map((e) => e.workflow)), counted(list.map((e) => e.workflow)), activeWorkflow, "workflow"),
      );
      refresh();
      const want = pending;
      pending = undefined;
      if (want !== undefined) api.select(want);
    },
    (e: unknown) => {
      if (d.disposed) return;
      detail.replaceChildren(d.own(Statement({ lead: "Examples are unavailable.", rest: e instanceof Error ? e.message : String(e), size: "sm" })).el);
    },
  );

  refresh();
  showEmpty();
  const api: ExamplesSection = {
    el: root,
    ready,
    select(id) {
      if (all.length === 0) {
        pending = id;
        return;
      }
      if (!all.some((e) => e.id === id)) return;
      if (!visible().some((e) => e.id === id)) resetFilters();
      selected = id;
      refresh();
      show(id);
    },
    unmount() {
      d.dispose();
      root.remove();
    },
  };
  return api;
}
