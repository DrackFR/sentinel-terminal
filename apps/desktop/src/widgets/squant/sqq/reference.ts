// SQQ Reference (SPEC-0016 §4.10): searchable registry and field catalog. Search box (prefix +
// token match over name, namespace and doc on a precomputed index) → result list (namespace chip,
// name, axis, returns) → detail pane (signature, parameters, PIT statement, gated datasets with
// availability, examples with Open in Builder / Copy). Responsive: list and detail side by side
// when wide (Help Center), stacked in the narrow Studio rail.
import { Button, Chip, type Column, DataTable, type DataTableProps, EmptyState, KeyValue, Tabs, TextInput, type UiComponent } from "../../../ui";
import { Disposer, el } from "../shared/dom";
import type { DatasetInfo, FieldEntry, FunctionEntry } from "../shared/dto";
import type { SqqEnv, SqqReferenceMount } from "./api";
import { fieldNamespace, fieldSignature, loadSqqCatalog, type SqqCatalog, signature } from "./catalog";
import { highlightSqq } from "./language";
import { isFullQuery, wrapExpression } from "./model";
import { type SearchDoc, SqqSearchIndex } from "./search";
import { fullText } from "./text";
import { wrapInput } from "./wrap";
import "./sqq.css";

type Section = "functions" | "fields";

/** Browse order of registry namespaces (expression namespaces first, then grammar constructs). */
const NS_BROWSE = ["ts", "xs", "scalar", "string", "date", "lookup", "universe", "stage", "option", "meta"];
const nsOrder = (ns: string): number => {
  const i = NS_BROWSE.indexOf(ns);
  return i < 0 ? NS_BROWSE.length : i;
};

const AXIS_LABEL: Record<string, string> = {
  time: "time",
  cross_section: "cross-section",
  scalar: "scalar",
  lookup: "lookup",
  universe: "universe",
  stage: "stage",
  output_option: "option",
  meta: "metadata",
};
const PIT_LABEL: Record<string, string> = {
  market_event: "Market event",
  bitemporal: "Bitemporal",
  reference: "Reference",
  derived: "Derived",
};

/** Code block with SQQ highlighting (spans only, `textContent`). */
export function sqqCode(text: string, className = "sqq-code"): HTMLElement {
  const pre = el("pre", className);
  for (const t of highlightSqq(text)) {
    if (t.cls === "") pre.append(t.text);
    else pre.append(el("span", t.cls, t.text));
  }
  return pre;
}

/**
 * A signature line with token tints (`textContent` stays the plain signature): the callable name,
 * parameter names, `: type` annotations, defaults, brackets and the `→ returns` tail.
 */
export function signatureCode(sig: string, className = "sqq-code sqqr__sig"): HTMLElement {
  const pre = el("pre", className);
  const arrow = sig.lastIndexOf(" → ");
  const head = arrow >= 0 ? sig.slice(0, arrow) : sig;
  const parts = head.split(/(\s*[()[\],]\s*|\s*:\s*|\s*=\s*|\s+)/).filter((x) => x !== "");
  let prev = "";
  let first = true;
  for (const p of parts) {
    const t = p.trim();
    let cls = "";
    if (t === "") cls = "";
    else if (/^[()[\],]$/.test(t)) cls = "sqq-tok sqq-tok--punct";
    else if (t === ":" || t === "=") cls = "sqq-tok sqq-tok--operator";
    else if (first) {
      cls = "sqq-tok sqq-tok--function";
      first = false;
    } else if (prev === ":") cls = "sqq-tok sqq-tok--atom";
    else if (prev === "=") cls = "sqq-tok sqq-tok--number";
    else cls = "sqq-tok sqq-tok--param";
    if (t !== "") prev = t;
    if (cls === "") pre.append(p);
    else pre.append(el("span", cls, p));
  }
  if (arrow >= 0) pre.append(el("span", "sqq-tok sqq-tok--punct", " → "), el("span", "sqq-tok sqq-tok--atom", sig.slice(arrow + 3)));
  return pre;
}

function copyText(text: string): Promise<void> {
  const clip = (navigator as Navigator & { clipboard?: Clipboard }).clipboard;
  if (clip === undefined || typeof clip.writeText !== "function") return Promise.reject(new Error("Clipboard unavailable"));
  return clip.writeText(text);
}

export function mountSqqReference(container: HTMLElement, env: SqqEnv): SqqReferenceMount {
  const d = new Disposer();
  const root = el("div", "sqqr");
  root.dataset["sqPanel"] = "sqq-reference";
  container.append(root);

  let cat: SqqCatalog | undefined;
  let index: SqqSearchIndex | undefined;
  let section: Section = "functions";
  let query = "";
  let selected: string | undefined;
  let pendingShow: string | undefined;
  let results: SearchDoc[] = [];

  // ---- Chrome ----
  const top = el("div", "sqqr__top");
  const search = wrapInput(
    d.own(
      TextInput({
      value: "",
      size: "md",
      label: "Search the SQQ reference",
      placeholder: "Search functions and fields · name, namespace or words",
        onInput: (v) => runSearch(v),
      }),
    ),
    false,
  );
  search.el.classList.add("sqqr__search");
  const tabs = d.own(
    Tabs({
      items: [
        { id: "functions", label: "Functions" },
        { id: "fields", label: "Fields" },
      ],
      activeId: section,
      size: "function",
      onSelect: (id) => {
        section = id === "fields" ? "fields" : "functions";
        selected = undefined;
        paintList();
        paintDetail();
      },
    }),
  );
  const count = el("span", "sqqr__count");
  const tabRow = el("div", "sqqr__tabs");
  tabRow.append(tabs.el, el("span", "sqqb-spacer"), count);
  top.append(search.el, tabRow);
  const body = el("div", "sqqr__body");
  const listEl = el("div", "sqqr__list");
  const detailEl = el("div", "sqqr__detail");
  detailEl.setAttribute("aria-live", "polite");
  body.append(listEl, detailEl);
  root.append(top, body);

  // Layout: side by side when wide (≥ 720 px), stacked otherwise.
  const ro = typeof ResizeObserver === "function" ? new ResizeObserver(() => root.classList.toggle("is-wide", root.clientWidth >= 720)) : undefined;
  ro?.observe(root);
  d.add(() => ro?.disconnect());

  let listD = new Disposer();
  let detailD = new Disposer();
  d.add(() => listD.dispose());
  d.add(() => detailD.dispose());

  // ---- List ----
  let table: UiComponent<DataTableProps<SearchDoc>> | undefined;
  let tableMode = "";
  const fnColumns = (c: SqqCatalog): Column<SearchDoc>[] => [
    { id: "ns", header: "NS", width: "76px", value: (r) => r.namespace, render: (r) => chip(r.namespace) },
    { id: "name", header: "Name", width: "minmax(96px, 1.4fr)", value: (r) => r.name, render: (r) => fullText(el("span", "sqqr__name", r.name)) },
    { id: "axis", header: "Axis", width: "minmax(56px, 0.8fr)", value: (r) => AXIS_LABEL[c.fnByName.get(r.key)?.axis ?? ""] ?? "" },
    { id: "returns", header: "Returns", width: "minmax(72px, 1fr)", value: (r) => c.fnByName.get(r.key)?.returns ?? "" },
  ];
  const fieldColumns = (c: SqqCatalog): Column<SearchDoc>[] => [
    { id: "ns", header: "NS", width: "76px", value: (r) => r.namespace, render: (r) => chip(r.namespace) },
    { id: "name", header: "Field", width: "minmax(96px, 1.4fr)", value: (r) => r.name, render: (r) => fullText(el("span", "sqqr__name", r.name)) },
    { id: "unit", header: "Unit", width: "minmax(56px, 0.8fr)", value: (r) => c.fieldById.get(r.key)?.unit ?? "" },
    { id: "pit", header: "PIT", width: "minmax(56px, 0.8fr)", value: (r) => PIT_LABEL[c.fieldById.get(r.key)?.pit ?? ""] ?? "" },
  ];
  // Listener-free kit chips: rebuilt with their rows (the table re-renders rows while scrolling).
  const chip = (text: string): HTMLElement => Chip({ text, kind: "code" }).el;

  const paintList = (): void => {
    if (cat === undefined || index === undefined) return;
    const c = cat;
    const browsing = query.trim() === "";
    const inSection = results.filter((r) => r.kind === (section === "functions" ? "function" : "field"));
    // Browsing (no query): grouped by namespace in picker order; searching: best match first.
    const rows = browsing ? [...inSection].sort((a, b) => nsOrder(a.namespace) - nsOrder(b.namespace) || (a.name < b.name ? -1 : 1)) : inSection;
    const nFn = results.filter((r) => r.kind === "function").length;
    const nField = results.length - nFn;
    tabs.update({
      items: [
        { id: "functions", label: `Functions ${nFn}` },
        { id: "fields", label: `Fields ${nField}` },
      ],
      activeId: section,
    });
    count.textContent = query.trim() === "" ? `${c.functions.length} functions · ${c.fields.length} fields` : `${results.length} matches`;
    if (rows.length === 0) {
      listD.dispose();
      listD = new Disposer();
      table = undefined;
      listEl.replaceChildren(listD.own(EmptyState({ lead: "No match.", rest: `Nothing in the ${section} matches “${query.trim()}”.` })).el);
      return;
    }
    // Reuse the table while the section and the browse/search mode are unchanged (one row update per keystroke).
    const mode = `${section}|${browsing}`;
    if (table !== undefined && tableMode === mode) {
      table.update({ rows, ...(selected !== undefined ? { selectedKey: selected } : {}) });
      return;
    }
    listD.dispose();
    listD = new Disposer();
    tableMode = mode;
    table = listD.own(
      DataTable<SearchDoc>({
        columns: section === "functions" ? fnColumns(c) : fieldColumns(c),
        rows,
        rowKey: (r) => r.key,
        size: "xs",
        ...(browsing ? { groupBy: (r: SearchDoc) => r.namespace } : {}),
        ...(selected !== undefined ? { selectedKey: selected } : {}),
        onSelect: (key) => {
          selected = key;
          paintDetail();
        },
        onActivate: (key) => {
          selected = key;
          paintDetail();
          detailEl.querySelector<HTMLElement>("button")?.focus();
        },
      }),
    );
    listEl.replaceChildren(table.el);
  };

  const runSearch = (q: string): void => {
    query = q;
    if (index === undefined) return;
    results = index.query(q);
    // Follow the matches: if the current section is empty but the other is not, switch.
    const inSection = results.some((r) => r.kind === (section === "functions" ? "function" : "field"));
    if (!inSection && results.length > 0) section = section === "functions" ? "fields" : "functions";
    if (selected !== undefined && !results.some((r) => r.key === selected)) selected = undefined;
    paintList();
    if (selected === undefined) paintDetail();
  };

  // ---- Detail ----
  const datasetRows = (ids: readonly string[]): HTMLElement => {
    const box = el("div", "sqqr__datasets");
    for (const id of ids) {
      const info: DatasetInfo | undefined = cat?.datasetById.get(id);
      const state = info?.state ?? "unavailable";
      const badge = el("span", `sq-badge ${state === "available" ? "" : state === "demo data only" ? "sq-badge--warn" : "sq-badge--down"}`);
      badge.append(el("span", `sq-badge__dot ${state === "available" ? "sq-badge__dot--accent" : state === "demo data only" ? "sq-badge__dot--warn" : "sq-badge__dot--down"}`), state);
      const r = el("div", "sqqr__dataset");
      r.dataset["dataset"] = id;
      r.append(el("span", "sqqr__mono", id), fullText(el("span", "sqqr__dataset-title", info?.title ?? "Unknown dataset")), badge);
      box.append(r);
    }
    return box;
  };

  const exampleBlock = (sqq: string, doc: string, i: number): HTMLElement => {
    const box = el("div", "sqqr__example");
    box.dataset["example"] = String(i);
    const open = detailD.own(
      Button({
        label: "Open in Builder",
        icon: "pen",
        variant: "glass",
        size: "sm",
        onClick: () => env.openInBuilder(isFullQuery(sqq) ? sqq : wrapExpression(sqq, env.defaultAsOf(), cat?.sampleUniverse !== "" && cat !== undefined ? cat.sampleUniverse : 'ids("")')),
      }),
    );
    open.el.dataset["act"] = "open-in-builder";
    const status = el("span", "sqqr__copied");
    status.setAttribute("aria-live", "polite");
    const copy = detailD.own(
      Button({
        label: "Copy",
        icon: "doc",
        variant: "ghost",
        size: "sm",
        onClick: () => {
          copyText(sqq).then(
            () => (status.textContent = "Copied"),
            () => (status.textContent = "Clipboard unavailable"),
          );
        },
      }),
    );
    copy.el.dataset["act"] = "copy";
    const acts = el("div", "sqqr__example-acts");
    acts.append(open.el, copy.el, status);
    box.append(sqqCode(sqq), el("div", "sqqr__example-doc", doc), acts);
    return box;
  };

  const section$ = (title: string, ...kids: HTMLElement[]): HTMLElement => {
    const s = el("section", "sqqr__section");
    s.append(el("div", "sq-label", title), ...kids);
    return s;
  };

  const linkChips = (names: readonly string[]): HTMLElement => {
    const box = el("div", "sqqr__chips");
    for (const n of names) {
      const c = detailD.own(Chip({ text: n, kind: "tag", onClick: () => show(n) }));
      box.append(c.el);
    }
    return box;
  };

  const fnDetail = (e: FunctionEntry): HTMLElement[] => {
    const head = el("div", "sqqr__head");
    head.append(detailD.own(Chip({ text: e.namespace, kind: "code" })).el, el("span", "sqqr__title", e.name), el("span", "sqqr__axis", `${AXIS_LABEL[e.axis] ?? e.axis} · ${e.returns}`));
    const out: HTMLElement[] = [head, signatureCode(signature(e)), el("p", "sqqr__doc", e.doc)];
    if (e.alias_of !== null) out.push(section$("Alias of", linkChips([e.alias_of])));
    if (e.params.length > 0) {
      const cols: Column<FunctionEntry["params"][number]>[] = [
        { id: "name", header: "Param", width: "minmax(72px, 0.8fr)", value: (p) => `${p.name}${p.required ? "" : "?"}`, render: (p) => el("span", "sqqr__mono", `${p.name}${p.required ? "" : "?"}`) },
        { id: "type", header: "Type", width: "minmax(64px, 0.8fr)", value: (p) => p.type, render: (p) => el("span", "sqqr__mono sqqr__type", p.type) },
        { id: "default", header: "Default", width: "minmax(56px, 0.6fr)", value: (p) => p.default },
        { id: "doc", header: "Description", width: "minmax(120px, 2fr)", value: (p) => p.doc, render: (p) => el("span", "sqqr__wrap", p.doc) },
      ];
      const t = detailD.own(DataTable({ columns: cols, rows: e.params, rowKey: (p) => p.name, size: "xs" }));
      t.el.classList.add("sqqr__params");
      out.push(section$("Parameters", t.el));
    }
    out.push(section$("Point in time", el("p", "sqqr__pit", e.pit)));
    if (e.datasets.length > 0) out.push(section$("Gated by datasets", datasetRows(e.datasets)));
    if (e.aliases.length > 0) out.push(section$("Aliases", linkChips(e.aliases)));
    if (e.examples.length > 0) out.push(section$("Examples", ...e.examples.map((x, i) => exampleBlock(x.sqq, x.doc, i))));
    return out;
  };

  const fieldDetail = (f: FieldEntry): HTMLElement[] => {
    const head = el("div", "sqqr__head");
    head.append(detailD.own(Chip({ text: fieldNamespace(f.id), kind: "code" })).el, el("span", "sqqr__title", f.id), el("span", "sqqr__axis", `field · ${f.value_type}`));
    const kv = detailD.own(
      KeyValue({
        dense: true,
        groups: [
          {
            rows: [
              { key: "Unit", value: f.unit },
              { key: "PIT semantics", value: PIT_LABEL[f.pit] ?? f.pit },
              { key: "Adjustment", value: f.adjustment_sensitive ? "Sensitive: needs adjust" : "Not sensitive", tone: f.adjustment_sensitive ? "warn" : "neutral" },
              { key: "Period model", value: f.period_model },
              { key: "Dataset", value: f.dataset },
            ],
          },
        ],
      }),
    );
    const out: HTMLElement[] = [head, signatureCode(fieldSignature(f)), el("p", "sqqr__doc", f.doc), kv.el];
    if (f.derivation !== null) out.push(section$("Derivation", sqqCode(f.derivation)));
    if (f.params.length > 0) {
      const cols: Column<FieldEntry["params"][number]>[] = [
        { id: "name", header: "Param", width: "minmax(84px, 0.8fr)", value: (p) => p.name, render: (p) => el("span", "sqqr__mono", p.name) },
        { id: "type", header: "Type", width: "minmax(72px, 1fr)", value: (p) => (p.choices !== undefined ? p.choices.join(" | ") : p.type), render: (p) => el("span", "sqqr__mono sqqr__type sqqr__wrap", p.choices !== undefined ? p.choices.join(" | ") : p.type) },
        { id: "default", header: "Default", width: "minmax(56px, 0.6fr)", value: (p) => p.default },
        { id: "doc", header: "Description", width: "minmax(120px, 2fr)", value: (p) => p.doc, render: (p) => el("span", "sqqr__wrap", p.doc) },
      ];
      const t = detailD.own(DataTable({ columns: cols, rows: f.params, rowKey: (p) => p.name, size: "xs" }));
      t.el.classList.add("sqqr__params");
      out.push(section$("Parameters", t.el));
    }
    if (f.meta.length > 0) out.push(section$("Metadata accessors", linkChips(f.meta.map((m) => `.${m}`))));
    out.push(section$("Dataset", datasetRows([f.dataset])));
    out.push(section$("Try it", exampleBlock(f.params.length > 0 && !f.id.includes(".") ? `${f.id}()` : f.id, "Open the field in a one-item query.", 0)));
    return out;
  };

  const paintDetail = (): void => {
    detailD.dispose();
    detailD = new Disposer();
    if (cat === undefined) return;
    const fn = selected !== undefined && section === "functions" ? cat.fnByName.get(selected) : undefined;
    const fld = selected !== undefined && section === "fields" ? cat.fieldById.get(selected) : undefined;
    if (fn === undefined && fld === undefined) {
      detailEl.replaceChildren(
        detailD.own(
          EmptyState({
            lead: section === "functions" ? "Pick a function." : "Pick a field.",
            rest: section === "functions" ? "Signatures, point-in-time rules, gated datasets and runnable examples appear here." : "Units, point-in-time semantics, adjustment sensitivity and parameters appear here.",
          }),
        ).el,
      );
      return;
    }
    detailEl.replaceChildren(...(fn !== undefined ? fnDetail(fn) : fieldDetail(fld as FieldEntry)));
    detailEl.scrollTop = 0;
  };

  const show = (name: string): void => {
    if (cat === undefined) {
      pendingShow = name;
      return;
    }
    const key = cat.fnByName.has(name) ? name : cat.fieldById.has(name) ? name : cat.fnByName.has(`.${name}`) ? `.${name}` : undefined;
    if (key === undefined) {
      search.update({ value: name });
      runSearch(name);
      return;
    }
    section = cat.fnByName.has(key) ? "functions" : "fields";
    if (!results.some((r) => r.key === key)) {
      query = "";
      search.update({ value: "" });
      results = index?.query("") ?? [];
    }
    selected = key;
    paintList();
    paintDetail();
    revealSelected();
  };

  /** Scrolls the list so the selected row is visible (rows are windowed above 100 lines). */
  const revealSelected = (): void => {
    const body = listEl.querySelector<HTMLElement>(".ui-table__body");
    if (body === null || selected === undefined) return;
    const rendered = listEl.querySelector<HTMLElement>(`.ui-table__row[aria-selected="true"]`);
    if (rendered !== null && typeof rendered.scrollIntoView === "function") {
      rendered.scrollIntoView({ block: "nearest" });
      return;
    }
    const rows = [...listEl.querySelectorAll<HTMLElement>(".ui-table__row, .ui-table__group")];
    if (rows.length === 0) return;
    // Windowed: estimate from the ordered result list (group headers included when browsing).
    const ordered = results.filter((r) => r.kind === (section === "functions" ? "function" : "field"));
    const browsing = query.trim() === "";
    const sorted = browsing ? [...ordered].sort((a, b) => nsOrder(a.namespace) - nsOrder(b.namespace) || (a.name < b.name ? -1 : 1)) : ordered;
    const i = sorted.findIndex((r) => r.key === selected);
    const groups = browsing ? new Set(sorted.slice(0, i + 1).map((r) => r.namespace)).size : 0;
    body.scrollTop = Math.max(0, (i + groups) * 18 - 54);
    body.dispatchEvent(new Event("scroll"));
    listEl.scrollTop = body.scrollTop;
  };

  // ---- Load ----
  const loading = d.own(EmptyState({ lead: "Loading the reference.", rest: "Functions, fields and datasets come from the catalog." }));
  listEl.append(loading.el);
  loadSqqCatalog(env.client).then(
    (c) => {
      if (d.disposed) return;
      cat = c;
      const docs: SearchDoc[] = [
        ...c.functions.map((e) => ({ key: e.name, kind: "function" as const, name: e.name, namespace: e.namespace, doc: e.doc })),
        ...c.fields.map((f) => ({ key: f.id, kind: "field" as const, name: f.id, namespace: fieldNamespace(f.id), doc: f.doc })),
      ];
      index = new SqqSearchIndex(docs);
      loading.destroy();
      runSearch(query);
      if (pendingShow !== undefined) {
        const n = pendingShow;
        pendingShow = undefined;
        show(n);
      }
    },
    (err: unknown) => {
      if (!d.disposed) loading.update({ lead: "The reference is unavailable.", rest: err instanceof Error ? err.message : String(err) });
    },
  );

  return {
    search(q) {
      search.update({ value: q });
      runSearch(q);
    },
    show,
    setVisible(v) {
      root.hidden = !v;
    },
    unmount() {
      d.dispose();
      root.remove();
    },
  };
}
