// Help Center → Examples (SPEC-0016 §4.11): catalogue (kit DataTable, Title · Asset Class ·
// Workflow, sortable) with search and asset-class / workflow filter chips; selecting a row fills
// the detail pane (actions, facts, datasets with availability, live thumbnail, safe-markdown
// description). Data: `studio.examples.list/get`, `catalog.datasets`.
import { Button, Chip, DataTable, DemoBadge, KeyValue, Statement, TextInput } from "../../../ui";
import type { Column } from "../../../ui";
import { thumbnailCanvas } from "../featured/thumbnails";
import { Disposer, el, label } from "../shared/dom";
import type { DatasetInfo, ExampleDef } from "../shared/dto";
import type { SquantTabEnv } from "../shared/env";
import { markdownElement } from "../shared/markdown";
import { openAddDialog } from "./add-dialog";
import { type HelpData, datasetState } from "./data";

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
  const filters = el("div", "sq-hx__filters");
  const tableBox = el("div", "sq-hx__table");
  main.append(intro.el, toolbar, filters, tableBox);

  let all: readonly ExampleDef[] = [];
  let catalog: readonly DatasetInfo[] = [];
  let query = "";
  const activeAsset = new Set<string>();
  const activeWorkflow = new Set<string>();
  let selected: string | undefined;
  let pending: string | undefined;
  let token = 0;
  let detailD = new Disposer();

  const search = d.own(
    TextInput({
      value: "",
      placeholder: "Search examples",
      size: "sm",
      label: "Search examples",
      onInput: (v) => {
        query = v;
        refresh();
      },
      onCancel: () => {
        query = "";
        search.update({ value: "" });
        refresh();
      },
    }),
  );
  search.el.classList.add("sq-hx__search");
  toolbar.append(search.el, count);

  const columns: Column<ExampleDef>[] = [
    {
      id: "title",
      header: "Title",
      width: "minmax(0, 2.2fr)",
      value: (r) => r.title,
      render: (r) => {
        const span = el("span", "sq-hx__title-cell");
        span.append(el("span", "sq-hx__title-text", r.title));
        if (r.kind === "tutorial") span.append(el("span", "sq-hx__kind", "Tutorial"));
        return span;
      },
    },
    { id: "asset_class", header: "Asset Class", width: "minmax(0, 1fr)", value: (r) => r.asset_class },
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

  // ---- Filters ----
  const chipRows: ReturnType<typeof Chip>[] = [];
  d.add(() => chipRows.splice(0).forEach((c) => c.destroy()));
  const filterRow = (name: string, values: readonly string[], active: Set<string>, attr: string): HTMLElement => {
    const row = el("div", "sq-hx__filter-row");
    row.append(label(name, "sq-label sq-hx__filter-label"));
    const chips = el("div", "sq-hx__chips");
    for (const v of values) {
      const chip = Chip({
        text: v,
        kind: "tag",
        active: active.has(v),
        onClick: () => {
          if (active.has(v)) active.delete(v);
          else active.add(v);
          chip.update({ active: active.has(v) });
          chip.el.setAttribute("aria-pressed", String(active.has(v)));
          refresh();
        },
      });
      chip.el.dataset[attr] = v;
      chip.el.setAttribute("aria-pressed", "false");
      chipRows.push(chip);
      chips.append(chip.el);
    }
    row.append(chips);
    return row;
  };

  const visible = (): ExampleDef[] =>
    all.filter((ex) => (activeAsset.size === 0 || activeAsset.has(ex.asset_class)) && (activeWorkflow.size === 0 || activeWorkflow.has(ex.workflow)) && matchesQuery(ex, query));

  function refresh(): void {
    const rows = visible();
    table.update({ rows, ...(selected !== undefined ? { selectedKey: selected } : {}) });
    count.textContent = rows.length === all.length ? `${all.length} examples` : `${rows.length} of ${all.length} examples`;
    tableBox.dataset["empty"] = String(rows.length === 0);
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
    const head = el("div", "sq-hx__dhead");
    const title = el("h2", "sq-hx__dtitle", ex.title);
    const actions = el("div", "sq-hx__actions");
    const add = dd.own(Button({ label: "Add to my projects", variant: "accent", size: "md", onClick: () => openAddDialog(add.el, env, data, ex) }));
    add.el.dataset["sqAction"] = "add-to-projects";
    actions.append(add.el);
    if (ex.app !== null) {
      const code = ex.app;
      const open = dd.own(Button({ label: "Open app", variant: "glass", size: "md", onClick: () => env.openCommand(code) }));
      open.el.dataset["sqAction"] = "open-app";
      open.el.title = `Open ${code}`;
      actions.append(open.el);
    }
    if (ex.guide !== "") {
      const article = ex.guide;
      const guide = dd.own(Button({ label: "Guide", variant: "ghost", size: "md", onClick: () => env.openHelp("guide", article) }));
      guide.el.dataset["sqAction"] = "open-guide";
      actions.append(guide.el);
    }
    const demoOnly = ex.datasets.some((x) => !x.available);
    if (env.demo || demoOnly) {
      const badge = dd.own(DemoBadge());
      badge.el.classList.add("sq-hx__demo");
      actions.append(badge.el);
    }
    head.append(title, actions);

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

    const dsBox = el("div", "sq-hx__datasets");
    dsBox.append(label("Datasets"));
    const list = el("ul", "sq-hx__ds-list");
    for (const ds of ex.datasets) {
      const st = datasetState(ds, catalog);
      const li = el("li", "sq-hx__ds");
      li.dataset["dataset"] = ds.id;
      li.dataset["state"] = st.state;
      const name = el("span", "sq-hx__ds-id", ds.id);
      const t = el("span", "sq-hx__ds-title", st.title ?? "");
      const chip = dd.own(Chip({ text: st.state, kind: "status", tone: st.state === "available" ? "neutral" : "warn" }));
      li.append(name, t, chip.el);
      list.append(li);
    }
    dsBox.append(list);

    const parts: HTMLElement[] = [head];
    if (ex.app !== null) {
      const frame = el("div", "sq-hx__thumb");
      frame.append(thumbnailCanvas(ex.app, `${ex.title} preview`));
      parts.push(frame);
    }
    const desc = markdownElement(ex.description, "sq-hx__desc");
    parts.push(facts.el, dsBox, label("About this example"), desc);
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

  const ready = Promise.all([data.examples(), data.datasets()]).then(
    ([list, ds]) => {
      if (d.disposed) return;
      all = list;
      catalog = ds;
      filters.replaceChildren(
        filterRow("Asset class", unique(list.map((e) => e.asset_class)), activeAsset, "assetClass"),
        filterRow("Workflow", unique(list.map((e) => e.workflow)), activeWorkflow, "workflow"),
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
      if (!visible().some((e) => e.id === id)) {
        query = "";
        search.update({ value: "" });
        activeAsset.clear();
        activeWorkflow.clear();
        for (const c of chipRows) {
          c.update({ active: false });
          c.el.setAttribute("aria-pressed", "false");
        }
      }
      selected = id;
      refresh();
      show(id);
    },
    unmount() {
      detailD.dispose();
      d.dispose();
      root.remove();
    },
  };
  return api;
}
