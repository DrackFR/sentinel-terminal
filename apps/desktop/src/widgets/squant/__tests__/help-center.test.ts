// @vitest-environment jsdom
// SPEC-0016 §7 M1 Help Center tests: Examples lists the seven samples plus tutorials with columns
// Title / Asset Class / Workflow, filters and search narrow it, selecting a row fills the detail
// pane, Add to my projects calls `studio.project.create_from_example` with the chosen target and
// opens Studio on the copied notebook; the User Guide renders every bundled article through the
// safe renderer; Reference and Learn render from the fixtures; `open("guide", id)` selects it.
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import { demoExamples, demoSqApi } from "../demo/fixtures";
import { guideArticles } from "../help/guide";
import { type HelpCenterMount, mountHelpCenter } from "../help/help-center";
import type { HelpSection, SquantTabEnv } from "../shared/env";
import { demoPicked, until } from "./helpers";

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
    host: undefined,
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

  it("Examples lists the seven samples plus the tutorials with columns Title / Asset Class / Workflow", async () => {
    const { box, m, rec } = setup();
    await ready(box);
    const headers = [...box.querySelectorAll('[data-sq-help-tab="examples"] [role=columnheader]')].map((h) => h.textContent);
    expect(headers).toEqual(["Title", "Asset Class", "Workflow"]);
    expect(rows(box)).toHaveLength(demoExamples().length);
    for (const t of [...SAMPLES, ...TUTORIALS]) expect(titles(box)).toContain(t);
    const fscore = box.querySelector('.ui-table__row[data-key="factor-scoring"]') as HTMLElement;
    expect([...fscore.querySelectorAll("[role=cell]")].map((c) => c.textContent)).toEqual(["Factor Scoring Dashboard", "Equity", "Scoring"]);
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
    expect(detail.querySelector("canvas.sq-thumb")).not.toBeNull();
    expect(detail.querySelector(".sq-md")?.textContent).toContain("sector-neutral");
    expect(detail.querySelector(".sq-md pre.sq-code")).not.toBeNull();
    // Datasets show their availability state.
    click(box.querySelector('.ui-table__row[data-key="bond-relative-value"]'));
    const ds = detail.querySelector('.sq-hx__ds[data-dataset="bond_spreads"]') as HTMLElement;
    expect(ds.dataset["state"]).toBe("demo data only");
    expect(ds.textContent).toContain("demo data only");
    // Open app opens the built-in dot-app.
    click(detail.querySelector('[data-sq-action="open-app"]'));
    expect(rec.command).toEqual([".BONDRV"]);
    await until(() => rec.ops.some((o) => o.op === "studio.examples.get"));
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
