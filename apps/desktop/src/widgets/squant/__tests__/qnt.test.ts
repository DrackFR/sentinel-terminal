// @vitest-environment jsdom
// SPEC-0016 §7 M1 QNT: function tabs studio/help/featured through the Panel Host API, restored from
// initialFunctionTab, switching < 50 ms; the Studio tab renders its toolbar (project selector, SQQ
// Editor, kernel chip "Python 3 (sandboxed) · Idle", env/network badges, as_of selector, Present,
// Publish), the Project Library, demo notebook tabs and the right rail; demo data is flagged.
// §5 budgets (QNT open 150 ms, function-tab switch 50 ms) are asserted as deterministic work bounds
// (SPEC-0016 A1.1 P-6): mounts per action, DOM nodes created, forced layout reads. The timings are
// on-demand proxies in perf/studio.perf.test.ts (SENTINEL_PERF=1).
import { adaptShell } from "../shared/host";
import { afterEach, describe, expect, it } from "vitest";
import { DEMO_PROJECTS } from "../demo/projects";
import { DEMO_AS_OF } from "../demo/universe";
import type { SquantTabEnv } from "../shared/env";
import { mountQnt } from "../studio/qnt";
import { parseOutputSummary } from "../studio/notebook-preview";
import { mountStudio } from "../studio/studio";
import { demoPicked, fakeHost, mountCtx, until, loadAppServices, testShell } from "./helpers";

afterEach(() => document.body.replaceChildren());

// ---- Work-done bounds (P-6) ----
/** DOM elements a switch back to an already mounted function tab may create. */
const MAX_NODES_ON_MOUNTED_SWITCH = 0;
/** Tab bodies a first switch into a not-yet-mounted tab may mount. */
const MOUNTS_PER_FIRST_SWITCH = 1;
/** Tab bodies mounted synchronously when QNT opens (the active tab only). */
const MOUNTS_ON_OPEN = 1;
/** Forced layout reads (`getBoundingClientRect`, `offset*`) during QNT open and first paint. */
const MAX_FORCED_LAYOUT_READS_ON_OPEN = 0;
/** Box-size reads (`client*` / `scroll*`: toolbar fit, console scroll) during QNT open and first paint. */
const MAX_SIZE_READS_ON_OPEN = 8;
/** DOM elements in the panel once the library and the first notebook have painted. */
const MAX_ELEMENTS_AFTER_OPEN = 1000;

/** Counts layout-forcing reads on every element until `restore()`. */
function layoutReads(): { forced(): number; sizes(): number; restore(): void } {
  const n = { forced: 0, sizes: 0 };
  const restores: (() => void)[] = [];
  const gbcr = Element.prototype.getBoundingClientRect;
  Element.prototype.getBoundingClientRect = function (this: Element): DOMRect {
    n.forced += 1;
    return gbcr.call(this);
  };
  restores.push(() => void (Element.prototype.getBoundingClientRect = gbcr));
  const spy = (proto: object, props: readonly string[], key: "forced" | "sizes"): void => {
    for (const prop of props) {
      const desc = Object.getOwnPropertyDescriptor(proto, prop);
      const get = desc?.get;
      if (desc === undefined || get === undefined) continue;
      Object.defineProperty(proto, prop, {
        configurable: true,
        get(this: Element): unknown {
          n[key] += 1;
          return get.call(this);
        },
      });
      restores.push(() => Object.defineProperty(proto, prop, desc));
    }
  };
  spy(HTMLElement.prototype, ["offsetWidth", "offsetHeight", "offsetTop", "offsetLeft"], "forced");
  spy(Element.prototype, ["clientWidth", "clientHeight", "scrollWidth", "scrollHeight"], "sizes");
  return { forced: () => n.forced, sizes: () => n.sizes, restore: () => restores.forEach((r) => r()) };
}

/** Elements added (descendants included) by the mutation records. */
function addedElements(records: readonly MutationRecord[]): number {
  let n = 0;
  for (const r of records) for (const a of r.addedNodes) if (a instanceof Element) n += 1 + a.querySelectorAll("*").length;
  return n;
}

describe("QNT panel", () => {
  it("sets studio/help/featured function tabs through the Panel Host API and flags demo data", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box);
    const ctx = mountCtx("QNT");
    const m = mountQnt(box, adaptShell(box, ctx), { client: demoPicked(), eager: true, loadApps: loadAppServices });
    expect(h.calls.tabs[0]?.tabs.map((t) => t.id)).toEqual(["studio", "help", "featured"]);
    expect(h.calls.tabs[0]?.tabs.map((t) => t.label)).toEqual(["Studio", "Help Center", "Featured"]);
    expect(h.calls.tabs[0]?.active).toBe("studio");
    expect(h.calls.demo).toContain(true);
    expect(ctx.fresh[0]).toMatchObject({ code: "*", sourceProvider: "demo" });
    m.unmount();
    h.unregister();
  });

  it("shows the Demo data badge itself when no panel host renders one", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const m = mountQnt(box, adaptShell(box, mountCtx("QNT")), { client: demoPicked(), eager: true, loadApps: loadAppServices });
    expect(box.querySelector(".ui-demo-badge")?.textContent).toBe("Demo data");
    m.unmount();
  });

  it("restores the active tab from initialFunctionTab; a switch back to a mounted tab mounts nothing and creates no DOM node", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box, "help");
    const m = mountQnt(box, adaptShell(box, mountCtx("QNT")), { client: demoPicked(), eager: true, loadApps: loadAppServices });
    expect(h.calls.tabs[0]?.active).toBe("help");
    expect((box.querySelector('[data-qnt-tab="help"]') as HTMLElement).hidden).toBe(false);
    expect((box.querySelector('[data-qnt-tab="studio"]') as HTMLElement).hidden).toBe(true);
    const bodies = box.querySelectorAll(".sq-qnt__body").length;
    expect(bodies).toBe(3);
    const mo = new MutationObserver(() => undefined);
    mo.observe(box, { childList: true, subtree: true });
    const order = ["studio", "featured", "help"];
    for (let i = 0; i < 60; i += 1) {
      const id = order[i % 3] as string;
      h.select(id);
      expect((box.querySelector(`[data-qnt-tab="${id}"]`) as HTMLElement).hidden).toBe(false);
      // Work done by the switch itself (synchronous): visibility only.
      expect(addedElements(mo.takeRecords()), `switch ${i} to ${id}`).toBeLessThanOrEqual(MAX_NODES_ON_MOUNTED_SWITCH);
      expect(box.querySelectorAll(".sq-qnt__body").length).toBe(bodies);
    }
    mo.disconnect();
    m.unmount();
    h.unregister();
  });

  it("Studio renders toolbar, library, notebook tabs and right rail; toolbar buttons switch tabs", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box);
    const m = mountQnt(box, adaptShell(box, mountCtx("QNT")), { client: demoPicked(), eager: true, loadApps: loadAppServices });
    await until(() => box.querySelector(".sq-lib .ui-tree__item") !== null);
    const studio = box.querySelector('[data-qnt-tab="studio"]') as HTMLElement;
    expect(studio.querySelector(".sq-tb__project")?.textContent).toBe("Equity factor research");
    expect(studio.querySelector('[data-sq-action="open-sqq-builder"]')?.textContent).toContain("SQQ Editor");
    expect(studio.querySelector("[data-sq-kernel]")?.textContent).toBe("Python 3 (sandboxed) · Idle");
    await until(() => /numpy2 · 9f3c2a71 · 4 layers/.test(studio.querySelector('[data-sq-badge="env"]')?.textContent ?? ""));
    expect(studio.querySelector('[data-sq-badge="network"]')?.textContent).toBe("Network: denied");
    expect(studio.querySelector("[data-sq-asof]")?.textContent).toContain("Now");
    expect(studio.querySelector('[data-sq-action="present"]')).not.toBeNull();
    expect(studio.querySelector('[data-sq-action="publish"]')?.textContent).toBe("Publish…");
    await until(() => studio.querySelector("[data-sq-notebook-tab]") !== null);
    expect(studio.querySelector("[data-sq-notebook-tab]")?.textContent).toBe("factor_scoring.ipynb");
    await until(() => studio.querySelectorAll(".sq-nb__cell").length > 3);
    expect(studio.querySelector(".sq-nb__banner")?.textContent).toContain("Live notebooks arrive with the embedded notebook engine.");
    expect([...studio.querySelectorAll("[data-sq-rail-tab]")].map((e) => e.textContent)).toEqual(
      expect.arrayContaining(["Console", "SQQ Builder", "Reference", "Env", "Publish", "Schedules", "Inspector"]),
    );
    (studio.querySelector('[data-sq-action="open-help"]') as HTMLElement).click();
    expect(h.calls.active.at(-1)).toBe("help");
    (box.querySelector('[data-sq-action="open-featured"]') as HTMLElement).click();
    expect(h.calls.active.at(-1)).toBe("featured");
    h.select("studio");
    (box.querySelector('[data-qnt-tab="studio"] [data-sq-action="open-sqq-builder"]') as HTMLElement).click();
    expect((box.querySelector('[data-rail-pane="builder"]') as HTMLElement).hidden).toBe(false);
    m.unmount();
    h.unregister();
  });

  it("I4: inactive tabs are not mounted during open; they mount in idle slots or on first selection", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box);
    const m = mountQnt(box, adaptShell(box, mountCtx("QNT")), { client: demoPicked(), loadApps: loadAppServices });
    // Nothing but Studio right after open (no 60 ms timer mounting everything at once).
    expect(box.querySelector('[data-qnt-tab="featured"]')).toBeNull();
    expect(box.querySelector('[data-qnt-tab="help"]')).toBeNull();
    expect(box.querySelectorAll(".sq-qnt__body").length).toBe(MOUNTS_ON_OPEN);
    h.select("help");
    expect((box.querySelector('[data-qnt-tab="help"]') as HTMLElement).hidden).toBe(false);
    // A first switch mounts exactly the selected tab, nothing else.
    expect(box.querySelectorAll(".sq-qnt__body").length).toBe(MOUNTS_ON_OPEN + MOUNTS_PER_FIRST_SWITCH);
    expect(box.querySelector('[data-qnt-tab="featured"]')).toBeNull();
    // The remaining tab arrives in an idle slot.
    await until(() => box.querySelector('[data-qnt-tab="featured"]') !== null, 3000);
    expect((box.querySelector('[data-qnt-tab="featured"]') as HTMLElement).hidden).toBe(true);
    m.unmount();
    h.unregister();
  });

  it("B1c: opening a project with a fixed as_of_default shows Fixed + that instant in the toolbar and the status line", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const env: SquantTabEnv = { client: demoPicked().client, demo: true, shell: testShell(), loadApps: loadAppServices, panelId: "p1", showTab: () => undefined, openInStudio: () => undefined, openSqqBuilder: () => undefined, openHelp: () => undefined, openCommand: () => undefined };
    const s = mountStudio(box, env);
    await until(() => box.querySelector(".sq-lib .ui-tree__item") !== null);
    const asof = box.querySelector("[data-sq-asof]") as HTMLElement;
    expect(asof.querySelector('.ui-seg__item[aria-checked="true"]')?.textContent).toBe("Now");
    s.openProject("01JF8Z6N4QDEM0PR0JECT00002"); // Macro monitor, as_of_default 2026-12-05T21:00:00Z
    await until(() => box.querySelector(".sq-tb__project")?.textContent === "Macro monitor");
    await until(() => asof.querySelector('.ui-seg__item[aria-checked="true"]')?.textContent === "Fixed");
    const input = asof.querySelector<HTMLInputElement>("input") as HTMLInputElement;
    expect(input.closest("[hidden]")).toBeNull();
    expect(input.value).toBe("2026-12-05T21:00:00Z");
    expect(box.querySelector('.sq-studio__status [data-seg="asof"] .sq-status__value')?.textContent).toBe("2026-12-05T21:00:00Z");
    // Back to a project whose default is "now".
    s.openProject("01JF8Z6N4QDEM0PR0JECT00001");
    await until(() => asof.querySelector('.ui-seg__item[aria-checked="true"]')?.textContent === "Now");
    expect(box.querySelector('.sq-studio__status [data-seg="asof"] .sq-status__value')?.textContent).toBe("now (per run)");
    s.unmount();
  });

  it("notebook preview: placeholder lines become a chart frame and an app card; gutter, guides and token classes", async () => {
    expect(parseOutputSummary("a  b\n1  2\n[chart: .FSCORE dist] Caption\n[elapsed: 0.2 s]")).toEqual({
      parts: [
        { kind: "text", text: "a  b\n1  2" },
        { kind: "chart", app: "FSCORE", output: "dist", caption: "Caption" },
      ],
      elapsed: "0.2 s",
    });
    const opened: string[] = [];
    const box = document.createElement("div");
    document.body.append(box);
    const env: SquantTabEnv = { client: demoPicked().client, demo: true, shell: testShell(), loadApps: loadAppServices, panelId: "p1", showTab: () => undefined, openInStudio: () => undefined, openSqqBuilder: () => undefined, openHelp: () => undefined, openCommand: (c) => void opened.push(c) };
    const s = mountStudio(box, env);
    await until(() => box.querySelector('[data-cell-id="c6-app"]') !== null);
    const chart = box.querySelector('[data-sq-chart="FSCORE:dist"]') as HTMLElement;
    // The caption states no window or count; the generator's subtitle (next to it) does.
    expect(chart.querySelector(".sq-nb__chart-title")?.textContent).toBe("Composite score distribution");
    expect(chart.querySelector(".sq-nb__chart-sub")?.textContent).toMatch(/5-point bins · 50 securities/);
    expect(chart.querySelector(".sq-nb__chart-src")?.textContent).toBe(".FSCORE · bar · Demo data");
    // No layout engine here: the canvas chart stays deferred until it scrolls into view.
    expect((chart.querySelector(".sq-nb__chart-frame") as HTMLElement).dataset["deferred"]).toBe("true");
    const card = box.querySelector('[data-sq-app-card="FSCORE"]') as HTMLElement;
    expect(card.querySelector(".sq-nb__app-title")?.textContent).toBe("Factor Scoring Dashboard");
    (card.querySelector('[data-sq-action="open-app"]') as HTMLElement).click();
    expect(opened).toEqual([".FSCORE"]);
    await until(() => card.querySelector(".sq-nb__app-kpis .ui-stat") !== null);
    // Placeholder lines never show as text.
    expect(box.querySelector(".sq-nb")?.textContent).not.toMatch(/\[(chart|app|elapsed):/);
    // Gutter: count, ran status and run time; collapse caret folds the source.
    const c5 = box.querySelector('[data-cell-id="c5-score"]') as HTMLElement;
    expect(c5.querySelector(".sq-nb__count")?.textContent).toBe("[3]");
    expect(c5.querySelector(".sq-nb__time")?.textContent).toBe("0.06 s");
    (c5.querySelector(".sq-nb__caret") as HTMLElement).click();
    expect(c5.classList.contains("is-collapsed")).toBe(true);
    expect(c5.querySelector(".sq-nb__fold")?.textContent).toBe("⋯9 lines hidden");
    (c5.querySelector(".sq-nb__fold") as HTMLElement).click();
    expect(c5.classList.contains("is-collapsed")).toBe(false);
    // Tokens: calls, definitions, comments, decorators; indentation guides on leading spaces.
    expect([...c5.querySelectorAll(".tok-call")].map((n) => n.textContent)).toEqual(expect.arrayContaining(["sum", "clip", "items", "assign", "composite", "nlargest"]));
    expect(c5.querySelector(".tok-comment")?.textContent).toBe("# Winsorize at ±3 and rescale to 0–100");
    expect(c5.querySelectorAll(".sq-ind").length).toBe(2);
    const c5b = box.querySelector('[data-cell-id="c5b-chart"]') as HTMLElement;
    expect([...c5b.querySelectorAll(".tok-decorator")].map((n) => n.textContent).join("")).toContain("@");
    expect(c5b.querySelector(".sq-nb__src")?.textContent).toBe('@sq.viz.figure(height=220)def distribution(s):    return sq.viz.bar(s, bins=20, title="Composite score distribution") distribution(scores["final"])');
    s.unmount();
  });

  it("B1c audit: no notebook output row or source instant is later than its project's as_of", () => {
    const late: string[] = [];
    for (const p of DEMO_PROJECTS) {
      const cutoff = p.summary.as_of_default === "now" ? DEMO_AS_OF : p.summary.as_of_default;
      for (const nb of p.notebooks)
        for (const c of nb.cells) {
          const text = `${c.source}\n${c.output ?? ""}`;
          for (const m of text.matchAll(/\d{4}-\d{2}-\d{2}(T\d{2}:\d{2}(:\d{2})?Z)?/g)) {
            const v = m[0].length === 10 ? `${m[0]}T00:00:00Z` : m[0];
            if (v > cutoff) late.push(`${p.summary.name} ${nb.path} ${c.id}: ${m[0]} > ${cutoff}`);
          }
        }
    }
    expect(late).toEqual([]);
  });

  it("I6: Ctrl+Shift+E opens the Builder and focus lands inside it once its catalog is ready", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const env: SquantTabEnv = { client: demoPicked().client, demo: true, shell: testShell(), loadApps: loadAppServices, panelId: "p1", showTab: () => undefined, openInStudio: () => undefined, openSqqBuilder: () => undefined, openHelp: () => undefined, openCommand: () => undefined };
    const s = mountStudio(box, env);
    await until(() => box.querySelector(".sq-nb__cell") !== null);
    (box.querySelector(".sq-studio") as HTMLElement).dispatchEvent(new KeyboardEvent("keydown", { key: "E", ctrlKey: true, shiftKey: true, bubbles: true }));
    expect((box.querySelector('[data-rail-pane="builder"]') as HTMLElement).hidden).toBe(false);
    await until(() => box.querySelector(".sqqb")?.contains(document.activeElement) === true);
    s.unmount();
  });

  it("I5: arrow keys move focus across the toolbar controls (roving tabindex)", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const m = mountQnt(box, adaptShell(box, mountCtx("QNT")), { client: demoPicked(), eager: true, loadApps: loadAppServices });
    await until(() => box.querySelector(".sq-lib .ui-tree__item") !== null);
    const tb = box.querySelector(".sq-tb") as HTMLElement;
    const project = tb.querySelector(".sq-tb__project") as HTMLElement;
    project.focus();
    const press = (k: string): void => void (document.activeElement as HTMLElement).dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true }));
    press("ArrowRight");
    expect((document.activeElement as HTMLElement).dataset["sqAction"]).toBe("new-notebook");
    press("ArrowRight");
    expect((document.activeElement as HTMLElement).dataset["sqAction"]).toBe("open-sqq-builder");
    press("End");
    expect((document.activeElement as HTMLElement).dataset["sqAction"]).toBe("open-featured");
    press("ArrowLeft");
    expect((document.activeElement as HTMLElement).dataset["sqAction"]).toBe("open-help");
    press("Home");
    expect(document.activeElement).toBe(project);
    expect([...tb.querySelectorAll<HTMLButtonElement>("button")].filter((b) => b.tabIndex === 0).length).toBe(1);
    m.unmount();
  });

  it("QNT open: one tab mounted, no forced layout read, bounded DOM; Present hides code cells", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const reads = layoutReads();
    let m: ReturnType<typeof mountQnt> | undefined;
    try {
      m = mountQnt(box, adaptShell(box, mountCtx("QNT")), { client: demoPicked(), loadApps: loadAppServices });
      expect(box.querySelectorAll(".sq-qnt__body").length).toBe(MOUNTS_ON_OPEN);
      await until(() => box.querySelector(".sq-lib .ui-tree__item") !== null);
      await until(() => box.querySelectorAll(".sq-nb__cell").length > 3);
      expect(reads.forced()).toBeLessThanOrEqual(MAX_FORCED_LAYOUT_READS_ON_OPEN);
      expect(reads.sizes()).toBeLessThanOrEqual(MAX_SIZE_READS_ON_OPEN);
    } finally {
      reads.restore();
    }
    expect(box.querySelectorAll("*").length).toBeLessThanOrEqual(MAX_ELEMENTS_AFTER_OPEN);
    // Still only the Studio tab: the others wait for an idle slot.
    expect(box.querySelectorAll(".sq-qnt__body").length).toBe(MOUNTS_ON_OPEN);
    (box.querySelector('[data-sq-action="present"]') as HTMLElement).click();
    expect(box.querySelector(".sq-nb")?.classList.contains("is-present")).toBe(true);
    m?.unmount();
    expect(box.childElementCount).toBe(0);
  });
});
