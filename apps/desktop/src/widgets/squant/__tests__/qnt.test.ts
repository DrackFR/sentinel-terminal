// @vitest-environment jsdom
// SPEC-0016 §7 M1 QNT: function tabs studio/help/featured through the Panel Host API, restored from
// initialFunctionTab, switching < 50 ms; the Studio tab renders its toolbar (project selector, SQQ
// Editor, kernel chip "Python 3 (sandboxed) · Idle", env/network badges, as_of selector, Present,
// Publish), the Project Library, demo notebook tabs and the right rail; demo data is flagged.
// Also the §5 "QNT open < 150 ms" proxy on the demo client.
import { afterEach, describe, expect, it } from "vitest";
import { mountQnt } from "../studio/qnt";
import { demoPicked, fakeHost, mountCtx, until } from "./helpers";

afterEach(() => document.body.replaceChildren());

const p95 = (xs: number[]): number => [...xs].sort((a, b) => a - b)[Math.floor(xs.length * 0.95)] ?? Number.NaN;
const timing: Record<string, number> = {};

describe("QNT panel", () => {
  it("sets studio/help/featured function tabs through the Panel Host API and flags demo data", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box);
    const ctx = mountCtx("QNT");
    const m = mountQnt(box, ctx, { client: demoPicked(), eager: true });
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
    const m = mountQnt(box, mountCtx("QNT"), { client: demoPicked(), eager: true });
    expect(box.querySelector(".ui-demo-badge")?.textContent).toBe("Demo data");
    m.unmount();
  });

  it("restores the active tab from initialFunctionTab and switches tabs in < 50 ms (p95)", () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box, "help");
    const m = mountQnt(box, mountCtx("QNT"), { client: demoPicked(), eager: true });
    expect(h.calls.tabs[0]?.active).toBe("help");
    expect((box.querySelector('[data-qnt-tab="help"]') as HTMLElement).hidden).toBe(false);
    expect((box.querySelector('[data-qnt-tab="studio"]') as HTMLElement).hidden).toBe(true);
    const times: number[] = [];
    const order = ["studio", "featured", "help"];
    for (let i = 0; i < 60; i += 1) {
      const id = order[i % 3] as string;
      const t0 = performance.now();
      h.select(id);
      times.push(performance.now() - t0);
      expect((box.querySelector(`[data-qnt-tab="${id}"]`) as HTMLElement).hidden).toBe(false);
    }
    timing["switch"] = p95(times);
    expect(timing["switch"]).toBeLessThan(50);
    m.unmount();
    h.unregister();
  });

  it("Studio renders toolbar, library, notebook tabs and right rail; toolbar buttons switch tabs", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box);
    const t0 = performance.now();
    const m = mountQnt(box, mountCtx("QNT"), { client: demoPicked(), eager: true });
    await until(() => box.querySelector(".sq-lib .ui-tree__item") !== null);
    timing["open"] = performance.now() - t0;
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

  it(`QNT open (project list rendered) < 150 ms and Present hides code cells`, async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const t0 = performance.now();
    const m = mountQnt(box, mountCtx("QNT"), { client: demoPicked(), eager: true });
    await until(() => box.querySelector(".sq-lib .ui-tree__item") !== null);
    const open = performance.now() - t0;
    // eslint-free stdout of the measured numbers for the handoff.
    process.stdout.write(`QNT open ${open.toFixed(1)} ms; tab switch p95 ${timing["switch"]?.toFixed(3) ?? "n/a"} ms\n`);
    expect(open).toBeLessThan(150);
    await until(() => box.querySelector(".sq-nb__cell") !== null);
    (box.querySelector('[data-sq-action="present"]') as HTMLElement).click();
    expect(box.querySelector(".sq-nb")?.classList.contains("is-present")).toBe(true);
    m.unmount();
    expect(box.childElementCount).toBe(0);
  });
});
