// @vitest-environment jsdom
// SPEC-0016 §7 M1 Help Center tests: Examples lists the seven samples plus tutorials with columns
// Title / Asset Class / Workflow, filters and search narrow it, selecting a row fills the detail
// pane, Add to my projects calls `studio.project.create_from_example` with the chosen target and
// opens Studio on the copied notebook; the User Guide renders every bundled article through the
// safe renderer; Reference and Learn render from the fixtures; `open("guide", id)` selects it.
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { demoDatasets, demoExamples, demoSqApi } from "../demo/fixtures";
import { datasetState } from "../help/data";
import { guideArticles } from "../help/guide";
import { type HelpCenterMount, mountHelpCenter } from "../help/help-center";
import type { HelpSection, SquantTabEnv } from "../shared/env";
import { demoPicked, until, loadAppServices, testShell } from "./helpers";

const SAMPLES = [
  "Factor Scoring Dashboard",
  "Oscillator Backtest",
  "Bond Relative Value",
  "Equity Relative Value",
  "Economics Dashboard",
  "Technical Analysis",
  "Earnings Season Factor Monitor",
];
const TUTORIALS = ["First SQQ query", "Point-in-time screens", "Time series & adjustments", "Build a dot-app", "Publish and schedule"];

const origGetContext = HTMLCanvasElement.prototype.getContext;
beforeAll(() => {
  // jsdom has no 2D context: a silent stub so the detail-pane thumbnail paints without noise.
  const noop = (): void => undefined;
  HTMLCanvasElement.prototype.getContext = function getContext() {
    const props: Record<string, unknown> = {};
    return new Proxy(props, {
      get: (_t, k) => (typeof k === "string" && k in props ? props[k] : noop),
      set: (_t, k, v: unknown) => {
        props[String(k)] = v;
        return true;
      },
    });
  } as unknown as typeof HTMLCanvasElement.prototype.getContext;
});
afterAll(() => {
  HTMLCanvasElement.prototype.getContext = origGetContext;
});

afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

interface Recorder {
  studio: [string, string | undefined][];
  command: string[];
  help: [HelpSection, string | undefined][];
  builder: (string | undefined)[];
  ops: { op: string; payload: unknown }[];
}

function setup(): { box: HTMLElement; m: HelpCenterMount; rec: Recorder; env: SquantTabEnv } {
  const picked = demoPicked();
  const rec: Recorder = { studio: [], command: [], help: [], builder: [], ops: [] };
  const orig = picked.client.control.bind(picked.client);
  picked.client.control = (<T>(op: string, payload: unknown): Promise<T> => {
    rec.ops.push({ op, payload });
    return orig<T>(op, payload);
  }) as typeof picked.client.control;
  const env: SquantTabEnv = {
    client: picked.client,
    demo: true,
    shell: testShell(), loadApps: loadAppServices,
    panelId: "p1",
    showTab: () => undefined,
    openInStudio: (id, path) => rec.studio.push([id, path]),
    openSqqBuilder: (init) => rec.builder.push(init?.text),
    openHelp: (s, id) => rec.help.push([s, id]),
    openCommand: (code) => rec.command.push(code),
  };
  const box = document.createElement("div");
  document.body.append(box);
  const m = mountHelpCenter(box, env);
  return { box, m, rec, env };
}

const rows = (box: HTMLElement): HTMLElement[] => [...box.querySelectorAll<HTMLElement>('[data-sq-help-tab="examples"] .ui-table__row')];
const titles = (box: HTMLElement): string[] => rows(box).map((r) => r.querySelector(".sq-hx__title-text")?.textContent ?? "");
const click = (el: Element | null): void => {
  expect(el).not.toBeNull();
  (el as HTMLElement).click();
};

async function ready(box: HTMLElement): Promise<void> {
  await until(() => rows(box).length > 0);
}

describe("Help Center", () => {
  it("mounts the kit function tabs Examples · User Guide · Reference · Learn", async () => {
    const { box, m } = setup();
    const root = box.querySelector('[data-sq-panel="help"]') as HTMLElement;
    expect(root).not.toBeNull();
    const tabs = [...root.querySelectorAll<HTMLElement>(".ui-tabs--function [role=tab]")];
    expect(tabs.map((t) => t.textContent)).toEqual(["Examples", "User Guide", "Reference", "Learn"]);
    expect(tabs[0]?.getAttribute("aria-selected")).toBe("true");
    await ready(box);
    m.unmount();
    expect(box.childElementCount).toBe(0);
  });

  // SPEC-0016 §4.11 (A1.1, P-3) "The catalogue, exactly (19 entries)": the errata table, verbatim.
  it("Examples lists exactly the 19 entries of §4.11: 7 samples, 5 tutorials, 7 example notebooks (ids, titles, asset classes, workflows, datasets, gating)", async () => {
    const SAMPLE_ROWS: readonly [string, string, string][] = [
      ["factor-scoring", "Factor Scoring Dashboard", ".FSCORE"],
      ["oscillator-backtest", "Oscillator Backtest", ".OSCBT"],
      ["bond-relative-value", "Bond Relative Value", ".BONDRV"],
      ["equity-relative-value", "Equity Relative Value", ".EQRV"],
      ["economics-dashboard", "Economics Dashboard", ".ECODASH"],
      ["technical-analysis", "Technical Analysis", ".TECHA"],
      ["earnings-monitor", "Earnings Season Factor Monitor", ".EARNMON"],
    ];
    // id | Title | Asset class · Workflow | Datasets | Gated? (errata table)
    const NOTEBOOKS: readonly [string, string, string, string, readonly string[], boolean][] = [
      ["value-screen-pit", "Value Screen with Point-in-Time Fundamentals", "Equity", "Screening", ["fundamentals_pit", "entity_map", "raw_ohlcv"], true],
      ["sector-momentum-rotation", "Sector Momentum Rotation", "Equity", "Backtesting", ["raw_ohlcv", "corporate_actions", "entity_map"], true],
      ["rolling-beta", "Rolling Beta to a Benchmark", "Equity", "Risk", ["raw_ohlcv", "corporate_actions"], false],
      ["dividends-total-return", "Dividends and Total Return", "Equity", "Corporate actions", ["raw_ohlcv", "corporate_actions"], false],
      ["index-membership-changes", "Index Membership Changes", "Equity", "Universe", ["index_membership_pit"], true],
      ["inflation-vintages", "Inflation Vintage Monitor", "Macro", "Monitoring", ["macro_pit_vintages"], false],
      ["cross-asset-correlation", "Cross-Asset Correlation Matrix", "Multi-asset", "Risk", ["raw_ohlcv"], false],
    ];
    const all = demoExamples();
    expect(all).toHaveLength(19);
    const samples = all.filter((e) => e.kind === "sample" && e.app !== null);
    const tutorials = all.filter((e) => e.kind === "tutorial");
    const notebooks = all.filter((e) => e.kind === "sample" && e.app === null);
    expect(samples.map((e) => [e.id, e.title, e.app])).toEqual(SAMPLE_ROWS);
    expect(tutorials.map((e) => e.title)).toEqual(TUTORIALS);
    for (const t of tutorials) expect(t.app, t.id).toBeNull();
    expect(notebooks.map((e) => [e.id, e.title, e.asset_class, e.workflow, e.datasets.map((d) => d.id), e.datasets.some((d) => !d.available)])).toEqual(NOTEBOOKS);
    // Gating follows the datasets: the ones without a writer on main are exactly the unavailable ones.
    const NO_WRITER = new Set(["fundamentals_pit", "entity_map", "index_membership_pit", "estimates_pit", "holdings_pit", "peers", "portfolios"]);
    for (const e of all) for (const d of e.datasets) expect(d.available, `${e.id}: ${d.id}`).toBe(!NO_WRITER.has(d.id));
    // And the Examples tab lists all nineteen rows.
    const { box, m } = setup();
    await ready(box);
    expect(rows(box)).toHaveLength(19);
    expect(rows(box).map((r) => r.dataset["key"]).sort()).toEqual(all.map((e) => e.id).sort());
    m.unmount();
  });

  it("Examples lists the seven samples plus the tutorials with columns Title / Asset Class / Workflow", async () => {
    const { box, m, rec } = setup();
    await ready(box);
    const headers = [...box.querySelectorAll('[data-sq-help-tab="examples"] [role=columnheader]')].map((h) => h.textContent);
    expect(headers).toEqual(["Title", "Asset Class", "Workflow"]);
    expect(rows(box)).toHaveLength(demoExamples().length);
    for (const t of [...SAMPLES, ...TUTORIALS]) expect(titles(box)).toContain(t);
    const fscore = box.querySelector('.ui-table__row[data-key="factor-scoring"]') as HTMLElement;
    const cells = [...fscore.querySelectorAll<HTMLElement>("[role=cell]")];
    expect(cells[0]?.querySelector(".sq-hx__title-text")?.textContent).toBe("Factor Scoring Dashboard");
    expect(cells[0]?.querySelector(".sq-hx__app")?.textContent).toBe(".FSCORE");
    // Asset class is a code chip per row; workflow is plain text.
    expect(cells[1]?.querySelector(".ui-chip--code")?.textContent).toBe("Equity");
    expect(cells[2]?.textContent).toBe("Scoring");
    expect(box.querySelector('.ui-table__row[data-key="tutorial-first-sqq-query"] .sq-hx__kind')?.textContent).toBe("Tutorial");
    expect(rec.ops.some((o) => o.op === "studio.examples.list")).toBe(true);
    // Sortable: clicking the Title header sorts ascending.
    click(box.querySelector('[data-sq-help-tab="examples"] [data-col="title"]'));
    const sorted = titles(box);
    expect(sorted).toEqual([...sorted].sort((a, b) => a.localeCompare(b)));
    m.unmount();
  });

  it("filter chips (asset class, workflow) and search narrow the catalogue", async () => {
    const { box, m } = setup();
    await ready(box);
    const all = rows(box).length;
    click(box.querySelector('[data-asset-class="Fixed Income"]'));
    expect(titles(box)).toEqual(["Bond Relative Value"]);
    expect(box.querySelector('[data-asset-class="Fixed Income"]')?.classList.contains("is-active")).toBe(true);
    click(box.querySelector('[data-asset-class="Fixed Income"]'));
    expect(rows(box)).toHaveLength(all);
    click(box.querySelector('[data-workflow="Scoring"]'));
    expect(titles(box)).toEqual(["Factor Scoring Dashboard"]);
    click(box.querySelector('[data-workflow="Scoring"]'));
    const input = box.querySelector<HTMLInputElement>(".sq-hx__search input") as HTMLInputElement;
    input.value = "williams";
    input.dispatchEvent(new Event("input"));
    expect(titles(box)).toEqual(["Oscillator Backtest"]);
    input.value = "macro monitoring";
    input.dispatchEvent(new Event("input"));
    expect(titles(box).sort()).toEqual(["Economics Dashboard", "Inflation Vintage Monitor"]);
    expect(box.querySelector(".sq-hx__count")?.textContent).toBe(`2 of ${all} examples`);
    m.unmount();
  });

  it("filter chips carry counts, search has a clear button and an empty result shows a Statement with a reset", async () => {
    const { box, m } = setup();
    await ready(box);
    const all = rows(box).length;
    const equity = box.querySelector<HTMLElement>('[data-asset-class="Equity"]') as HTMLElement;
    const n = demoExamples().filter((e) => e.asset_class === "Equity").length;
    expect(equity.querySelector(".sq-hx__chip-n")?.textContent).toBe(String(n));
    expect(equity.getAttribute("aria-pressed")).toBe("false");
    click(equity);
    expect(equity.getAttribute("aria-pressed")).toBe("true");
    // The count survives the chip's re-render.
    expect(equity.querySelector(".sq-hx__chip-n")?.textContent).toBe(String(n));
    expect(rows(box)).toHaveLength(n);
    const clear = box.querySelector<HTMLButtonElement>(".sq-hx__clear") as HTMLButtonElement;
    expect(clear.hidden).toBe(true);
    const input = box.querySelector<HTMLInputElement>(".sq-hx__search input") as HTMLInputElement;
    input.value = "zzz-nothing";
    input.dispatchEvent(new Event("input"));
    expect(clear.hidden).toBe(false);
    expect(rows(box)).toHaveLength(0);
    const none = box.querySelector<HTMLElement>(".sq-hx__none") as HTMLElement;
    expect(none.hidden).toBe(false);
    expect(none.querySelector(".ui-statement__lead")?.textContent).toBe("No examples match.");
    click(none.querySelector(".ui-empty__actions button"));
    expect(rows(box)).toHaveLength(all);
    expect(input.value).toBe("");
    expect(equity.getAttribute("aria-pressed")).toBe("false");
    expect(none.hidden).toBe(true);
    input.value = "bond";
    input.dispatchEvent(new Event("input"));
    click(clear);
    expect(input.value).toBe("");
    expect(rows(box)).toHaveLength(all);
    m.unmount();
  });

  it("empty selection shows the demo Statement; selecting a row fills the detail pane", async () => {
    const { box, m, rec } = setup();
    await ready(box);
    const detail = box.querySelector("[data-sq-help-detail]") as HTMLElement;
    expect(detail.dataset["state"]).toBe("empty");
    expect(detail.textContent).toContain("Demo data — deterministic sample values, not market data.");
    click(box.querySelector('.ui-table__row[data-key="factor-scoring"]'));
    expect(box.querySelector('.ui-table__row[data-key="factor-scoring"]')?.classList.contains("is-selected")).toBe(true);
    expect(detail.dataset["state"]).toBe("selected");
    expect(detail.querySelector(".sq-hx__dtitle")?.textContent).toBe("Factor Scoring Dashboard");
    expect(detail.querySelector('[data-sq-action="add-to-projects"]')?.textContent).toBe("Add to my projects");
    expect(detail.querySelector('[data-sq-action="add-to-projects"]')?.classList.contains("ui-btn--accent")).toBe(true);
    expect(detail.querySelector('[data-sq-action="open-app"]')?.classList.contains("ui-btn--glass")).toBe(true);
    expect(detail.querySelector(".ui-kv")?.textContent).toContain("Equity");
    expect(detail.querySelector(".ui-kv")?.textContent).toContain("Scoring");
    expect(detail.querySelectorAll(".sq-hx__ds")).toHaveLength(5);
    expect(detail.querySelector(".sq-hx__eyebrow")?.textContent).toBe("Sample app · .FSCORE");
    expect(detail.querySelector("canvas.sq-thumb")).not.toBeNull();
    expect(detail.querySelector(".sq-md")?.textContent).toContain("sector-neutral");
    expect(detail.querySelector(".sq-md pre.sq-code")).not.toBeNull();
    // Datasets show their state with the catalogue title; on the demo client every one is a fixture.
    const fund = detail.querySelector('.sq-hx__ds[data-dataset="fundamentals_pit"]') as HTMLElement;
    expect(fund.dataset["state"]).toBe("demo data only");
    expect(fund.querySelector(".sq-hx__ds-title")?.textContent).toBe("Fundamentals (point-in-time)");
    expect([...detail.querySelectorAll<HTMLElement>(".sq-hx__ds")].every((x) => x.dataset["state"] === "demo data only")).toBe(true);
    expect([...detail.querySelectorAll(".sq-hx__ds .ui-chip")].map((c) => c.textContent)).not.toContain("available");
    // BONDRV's data has no dataset yet: it lists none and says so.
    click(box.querySelector('.ui-table__row[data-key="bond-relative-value"]'));
    expect(detail.querySelectorAll(".sq-hx__ds")).toHaveLength(0);
    expect(detail.querySelector(".sq-hx__ds-none")?.textContent).toContain("demo data only");
    // Open app opens the built-in dot-app.
    click(detail.querySelector('[data-sq-action="open-app"]'));
    expect(rec.command).toEqual([".BONDRV"]);
    await until(() => rec.ops.some((o) => o.op === "studio.examples.get"));
    m.unmount();
  });

  it("B2: dataset ids are canonical and the demo client never reports a dataset as available", async () => {
    const CANONICAL = ["raw_ohlcv", "corporate_actions", "macro_pit_vintages", "extracted_kpis", "fundamentals_pit", "entity_map", "index_membership_pit", "estimates_pit", "holdings_pit", "peers", "portfolios"];
    const catalog = demoDatasets();
    expect(catalog.map((d) => d.id).sort()).toEqual([...CANONICAL].sort());
    for (const d of catalog) expect(d.title.length).toBeGreaterThan(3);
    for (const ex of demoExamples()) for (const ds of ex.datasets) expect(CANONICAL, `${ex.id}: ${ds.id}`).toContain(ds.id);
    // UI rule: demo client -> "demo data only"; real client -> catalogue state; unknown id -> "unknown
    // dataset"; the example's own flag is never consulted.
    const live = [{ id: "raw_ohlcv", title: "Daily prices", available: true, state: "available" as const }];
    expect(datasetState({ id: "raw_ohlcv", available: true }, live, true)).toEqual({ state: "demo data only", title: "Daily prices" });
    expect(datasetState({ id: "raw_ohlcv", available: false }, live, false)).toEqual({ state: "available", title: "Daily prices" });
    expect(datasetState({ id: "bond_spreads", available: true }, live, false)).toEqual({ state: "unknown dataset", title: undefined });
    expect(datasetState({ id: "bond_spreads", available: true }, live, true).state).toBe("unknown dataset");
    // Rendered: every example's datasets on the demo client read "demo data only", with a title.
    const { box, m } = setup();
    await ready(box);
    const detail = box.querySelector("[data-sq-help-detail]") as HTMLElement;
    for (const ex of demoExamples()) {
      click(box.querySelector(`.ui-table__row[data-key="${ex.id}"]`));
      const states = [...detail.querySelectorAll<HTMLElement>(".sq-hx__ds")].map((x) => x.dataset["state"]);
      expect(states, ex.id).toEqual(ex.datasets.map(() => "demo data only"));
      for (const t of detail.querySelectorAll(".sq-hx__ds-title")) expect(t.textContent, ex.id).not.toBe("");
    }
    m.unmount();
  });

  it("Add to my projects → New project calls create_from_example with target 'new' and opens Studio on the copied notebook", async () => {
    const { box, m, rec } = setup();
    await ready(box);
    click(box.querySelector('.ui-table__row[data-key="factor-scoring"]'));
    click(box.querySelector('[data-sq-action="add-to-projects"]'));
    const dlg = document.querySelector<HTMLElement>('.sq-add[data-example-id="factor-scoring"]') as HTMLElement;
    expect(dlg).not.toBeNull();
    expect(dlg.getAttribute("role")).toBe("dialog");
    expect(dlg.querySelector('[role=radio][aria-checked="true"]')?.textContent).toBe("New project");
    click(dlg.querySelector('[data-sq-action="add-confirm"]'));
    await until(() => rec.studio.length > 0);
    const call = rec.ops.find((o) => o.op === "studio.project.create_from_example");
    expect(call?.payload).toEqual({ example_id: "factor-scoring", target: "new" });
    const [projectId, path] = rec.studio[0] ?? [];
    expect(projectId).toMatch(/^01JF8Z6N4QDEM0EXAMP1E/);
    expect(path).toBe("notebooks/factor_scoring.ipynb");
    expect(document.querySelector(".sq-add")).toBeNull();
    m.unmount();
  });

  it("Add to my projects → Existing project uses the selected project as target", async () => {
    const { box, m, rec } = setup();
    await ready(box);
    click(box.querySelector('.ui-table__row[data-key="economics-dashboard"]'));
    click(box.querySelector('[data-sq-action="add-to-projects"]'));
    const dlg = document.querySelector<HTMLElement>(".sq-add") as HTMLElement;
    const existing = (): HTMLElement | null => dlg.querySelector('[role=radio][data-value="existing"]');
    await until(() => existing()?.getAttribute("aria-disabled") === "false");
    click(existing());
    const select = dlg.querySelector<HTMLButtonElement>(".sq-add__select") as HTMLButtonElement;
    expect(select).not.toBeNull();
    expect(dlg.querySelector(".sq-add__field")?.hasAttribute("hidden")).toBe(false);
    click(select);
    const option = document.querySelector<HTMLElement>('.ui-listbox__item[data-value="01JF8Z6N4QDEM0PR0JECT00002"]');
    click(option);
    expect(select.textContent).toBe("Macro monitor");
    click(dlg.querySelector('[data-sq-action="add-confirm"]'));
    await until(() => rec.studio.length > 0);
    const call = rec.ops.find((o) => o.op === "studio.project.create_from_example");
    expect(call?.payload).toEqual({ example_id: "economics-dashboard", target: { project_id: "01JF8Z6N4QDEM0PR0JECT00002" } });
    expect(rec.studio[0]).toEqual(["01JF8Z6N4QDEM0PR0JECT00002", "examples/economics-dashboard/economics_dashboard.ipynb"]);
    m.unmount();
  });

  it("the dialog is keyboard operable and Esc closes it", async () => {
    const { box, m, rec } = setup();
    await ready(box);
    click(box.querySelector('.ui-table__row[data-key="technical-analysis"]'));
    click(box.querySelector('[data-sq-action="add-to-projects"]'));
    const dlg = document.querySelector<HTMLElement>(".sq-add") as HTMLElement;
    expect(dlg.contains(document.activeElement)).toBe(true);
    document.activeElement?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    expect(document.querySelector(".sq-add")).toBeNull();
    expect(rec.ops.some((o) => o.op === "studio.project.create_from_example")).toBe(false);
    m.unmount();
  });

  it("the dialog keeps Tab inside, Enter confirms and the busy state disables the form", async () => {
    const { box, m, rec } = setup();
    await ready(box);
    click(box.querySelector('.ui-table__row[data-key="technical-analysis"]'));
    click(box.querySelector('[data-sq-action="add-to-projects"]'));
    const dlg = document.querySelector<HTMLElement>(".sq-add") as HTMLElement;
    expect(dlg.getAttribute("aria-labelledby")).toBe(dlg.querySelector(".sq-add__title")?.id);
    const confirmBtn = dlg.querySelector<HTMLButtonElement>('[data-sq-action="add-confirm"]') as HTMLButtonElement;
    // Tab from the last control wraps to the first; Shift+Tab from the first wraps to the last.
    confirmBtn.focus();
    confirmBtn.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", bubbles: true, cancelable: true }));
    expect(dlg.contains(document.activeElement)).toBe(true);
    expect(document.activeElement).not.toBe(confirmBtn);
    const first = document.activeElement as HTMLElement;
    first.dispatchEvent(new KeyboardEvent("keydown", { key: "Tab", shiftKey: true, bubbles: true, cancelable: true }));
    expect(document.activeElement).toBe(confirmBtn);
    // Enter on the radio group confirms.
    const radio = dlg.querySelector<HTMLElement>('[role=radio][aria-checked="true"]') as HTMLElement;
    radio.focus();
    radio.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    expect(dlg.dataset["state"]).toBe("busy");
    expect(confirmBtn.textContent).toBe("Adding…");
    expect(confirmBtn.disabled).toBe(true);
    await until(() => rec.studio.length > 0);
    expect(rec.ops.filter((o) => o.op === "studio.project.create_from_example")).toHaveLength(1);
    m.unmount();
  });

  it("User Guide renders every bundled article through the safe renderer, without innerHTML", async () => {
    const setter = vi.spyOn(Element.prototype, "innerHTML", "set");
    const { box, m } = setup();
    m.open("guide");
    const articles = guideArticles();
    expect(articles.length).toBeGreaterThanOrEqual(18);
    const items = [...box.querySelectorAll<HTMLElement>('[data-sq-help-tab="guide"] .ui-tree__item')];
    expect(items.map((i) => i.dataset["id"])).toEqual(articles.map((a) => a.id));
    for (const a of articles) {
      click(box.querySelector(`[data-sq-help-tab="guide"] .ui-tree__item[data-id="${a.id}"]`));
      const art = box.querySelector<HTMLElement>(".sq-hg__article") as HTMLElement;
      expect(art.dataset["article"]).toBe(a.id);
      expect(art.querySelector(".sq-md h1")?.textContent).toBe(a.title);
      expect(art.querySelectorAll(".sq-md p, .sq-md li").length).toBeGreaterThan(2);
      expect(art.querySelectorAll("script, img, iframe, a, table")).toHaveLength(0);
      expect(art.querySelector(".sq-hg__meta-time")?.textContent).toMatch(/^\d+ min read$/);
    }
    expect(articles.map((a) => a.id)).toEqual(expect.arrayContaining(["getting-started", "sqq-basics", "point-in-time", "assistant", ...new Set(demoExamples().map((e) => e.guide))]));
    expect(setter).not.toHaveBeenCalled();
    m.unmount();
  });

  it('open("guide", id) switches the inner tab and selects the article', () => {
    const { box, m } = setup();
    m.open("guide", "scheduling");
    expect(m.section()).toBe("guide");
    expect(box.querySelector('[role=tab][data-id="guide"]')?.getAttribute("aria-selected")).toBe("true");
    expect(box.querySelector('[data-sq-help-tab="guide"]')?.hasAttribute("hidden")).toBe(false);
    expect(box.querySelector('[data-sq-help-tab="examples"]')?.hasAttribute("hidden")).toBe(true);
    expect(box.querySelector(".ui-tree__item.is-active")?.getAttribute("data-id")).toBe("scheduling");
    expect(box.querySelector(".sq-hg__article")?.getAttribute("data-article")).toBe("scheduling");
    expect(box.querySelector(".sq-hg__article h1")?.textContent).toBe("Scheduling");
    m.open("guide", "sample-economics-dashboard");
    expect(box.querySelector(".ui-tree__item.is-active")?.getAttribute("data-id")).toBe("sample-economics-dashboard");
    m.unmount();
  });

  it("the guide shows an 'On this page' outline with the active section and previous / next links", () => {
    const { box, m } = setup();
    m.open("guide", "getting-started");
    const toc = [...box.querySelectorAll<HTMLElement>(".sq-hg__toc-item")];
    expect(toc.length).toBeGreaterThan(1);
    expect(toc[0]?.classList.contains("is-active")).toBe(true);
    expect(box.querySelectorAll(".sq-hg__toc-item.is-active")).toHaveLength(1);
    const pager = box.querySelector(".sq-hg__pager") as HTMLElement;
    expect(pager.querySelector(".sq-hg__pager-link--prev")).toBeNull();
    const next = pager.querySelector<HTMLElement>(".sq-hg__pager-link--next") as HTMLElement;
    const articles = guideArticles();
    expect(next.dataset["article"]).toBe(articles[1]?.id);
    click(next);
    expect(box.querySelector(".sq-hg__article")?.getAttribute("data-article")).toBe(articles[1]?.id);
    expect(box.querySelector(".ui-tree__item.is-active")?.getAttribute("data-id")).toBe(articles[1]?.id);
    click(box.querySelector(".sq-hg__pager-link--prev"));
    expect(box.querySelector(".sq-hg__article")?.getAttribute("data-article")).toBe("getting-started");
    m.unmount();
  });

  it("Reference renders the SQQ Reference and the Python API from the fixture", async () => {
    const { box, m, rec } = setup();
    m.open("reference");
    const ref = box.querySelector('[data-sq-help-tab="reference"]') as HTMLElement;
    expect(ref.querySelector(".ui-seg")).not.toBeNull();
    expect(ref.querySelector(".sq-hr__sqq")?.childElementCount).toBeGreaterThan(0);
    click(ref.querySelector('.ui-seg__item[data-id="python"]'));
    await until(() => ref.querySelectorAll(".sq-api__fn").length > 0);
    const api = demoSqApi();
    expect(ref.querySelectorAll(".sq-api__module")).toHaveLength(api.length);
    expect(ref.querySelectorAll(".sq-api__fn")).toHaveLength(api.reduce((n, mod) => n + mod.functions.length, 0));
    const q = ref.querySelector('.sq-api__fn[data-fn="sq.query"]') as HTMLElement;
    expect(q.querySelector("pre.sq-code")?.textContent).toContain("as_of");
    expect(q.querySelector(".sq-md")?.textContent).toContain("mandatory");
    expect([...ref.querySelectorAll(".sq-api__mname")].map((n) => n.textContent)).toEqual(expect.arrayContaining(["squant", "squant.app", "squant.ui"]));
    expect(ref.querySelector('.sq-api__fn[data-fn="AsOfPicker"]')).not.toBeNull();
    // Filter narrows the corpus.
    const input = ref.querySelector<HTMLInputElement>(".sq-hr__filter input") as HTMLInputElement;
    input.value = "publish";
    input.dispatchEvent(new Event("input"));
    expect([...ref.querySelectorAll<HTMLElement>(".sq-api__fn")].map((f) => f.dataset["fn"])).toContain("sq.app.publish");
    expect(ref.querySelectorAll(".sq-api__fn").length).toBeLessThan(10);
    expect(rec.ops.some((o) => o.op === "studio.docs.sq_api")).toBe(true);
    expect(ref.querySelector(".sq-hr__count")?.textContent).toMatch(/^\d+ of \d+$/);
    expect(q.querySelector(".sq-api__sig-name")?.textContent).toBe("sq.query");
    m.unmount();
  });

  it("Learn lists the five tutorials in order with Add to my projects", async () => {
    const { box, m, rec } = setup();
    m.open("learn");
    await until(() => box.querySelectorAll(".sq-hl__row").length > 0);
    const rowsEl = [...box.querySelectorAll<HTMLElement>(".sq-hl__row")];
    expect(rowsEl.map((r) => r.querySelector(".sq-hl__title")?.textContent)).toEqual(TUTORIALS);
    expect(rowsEl.map((r) => r.querySelector(".sq-hl__num")?.textContent)).toEqual(["01", "02", "03", "04", "05"]);
    expect(rowsEl[0]?.querySelector(".sq-hl__time")?.textContent).toMatch(/min$/);
    expect(rowsEl.map((r) => r.querySelector(".sq-hl__level")?.textContent)).toEqual(["Beginner", "Beginner", "Intermediate", "Intermediate", "Advanced"]);
    expect(box.querySelector(".sq-hl__summary")?.textContent).toContain("5tutorials");
    click(rowsEl[3]?.querySelector('[data-sq-action="add-to-projects"]') ?? null);
    const dlg = document.querySelector<HTMLElement>(".sq-add") as HTMLElement;
    expect(dlg.dataset["exampleId"]).toBe("tutorial-build-dot-app");
    click(dlg.querySelector('[data-sq-action="add-confirm"]'));
    await until(() => rec.studio.length > 0);
    expect(rec.studio[0]?.[1]).toBe("notebooks/04_build_dot_app.ipynb");
    click(rowsEl[0]?.querySelector('[data-sq-action="open-guide"]') ?? null);
    expect(rec.help).toEqual([["guide", "sqq-basics"]]);
    m.unmount();
  });

  it("unmount removes everything, including an open dialog", async () => {
    const { box, m } = setup();
    await ready(box);
    click(box.querySelector('.ui-table__row[data-key="factor-scoring"]'));
    click(box.querySelector('[data-sq-action="add-to-projects"]'));
    expect(document.querySelector(".sq-add")).not.toBeNull();
    m.unmount();
    expect(document.querySelector(".sq-add")).toBeNull();
    expect(box.childElementCount).toBe(0);
  });
});

describe("User Guide: Sandbox limits (SPEC-0016 §4.11 A1-r4, R4-7; A1.1 i5-6-7 item 7, TL-4/i1)", () => {
  // Fixture copy of the four SPEC-0009 §4.8 denial messages (A1.1: the table reads [sandbox]).
  const SPEC_0009_MESSAGES = [
    "process creation is disabled in this SQuant sandbox; a project can allow it in Studio → Project settings ([sandbox] allow_subprocess in squant.toml); app runs, publish dry runs and utility jobs never allow it",
    "use an absolute path: relative and directory-fd paths are refused in the SQuant sandbox",
    "changing the working directory is not supported in the SQuant sandbox; use absolute paths",
    "the Proactor event loop is not available in the SQuant sandbox; asyncio uses the selector event loop",
  ];
  const itemOf = (section: string, n: number): string => {
    const start = section.indexOf(`\n${n}. **`);
    const next = section.indexOf(`\n${n + 1}. **`, start + 1);
    return section.slice(start, next < 0 ? undefined : next);
  };
  it("item (2) names os.open(\"rel\", …) and not mkstemp; items (1) and (4) say %%script magics fail on Windows even with Allow subprocesses", async () => {
    const md = (await import("../help/guide/projects-and-environments.md?raw")).default;
    const section = md.slice(md.indexOf("## Sandbox limits"));
    expect(itemOf(section, 2)).toContain('os.open("rel", ');
    expect(section).not.toMatch(/mkstemp/);
    for (const n of [1, 4]) {
      const item = itemOf(section, n);
      expect(item).toMatch(/%%script/);
      expect(item).toMatch(/Windows/);
      expect(item).toMatch(/even with \*\*Allow subprocesses\*\* on/);
    }
    expect(itemOf(section, 4)).toContain(SPEC_0009_MESSAGES[3] ?? "");
    expect(md).not.toMatch(/\[jupyter\]/);
  });
  it("'Projects & environments' has the Sandbox limits section with five items, the setting and the four messages", async () => {
    const md = (await import("../help/guide/projects-and-environments.md?raw")).default;
    const start = md.indexOf("## Sandbox limits");
    expect(start).toBeGreaterThan(0);
    const section = md.slice(start, md.indexOf("\n## ", start + 5));
    expect(section.match(/^\d\. \*\*/gm)?.length).toBe(5);
    expect(section).toContain("allow_subprocess");
    for (const m of SPEC_0009_MESSAGES) expect(section).toContain(m);
    expect(section).toMatch(/%cd/);
    expect(section).toMatch(/dir_fd/);
    expect(section).toMatch(/process pools/i);
    expect(section).toMatch(/not point-in-time guaranteed/);
    expect(section).toMatch(/PIT-unverified/);
  });
});
