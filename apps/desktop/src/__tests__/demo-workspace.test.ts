// @vitest-environment jsdom
// SPEC-0020 §4.14 demo workspace (`?demo=1`): screens 00-03, overlays, `fn=`, memory persistence
// and the frozen wall clock.
import { afterEach, describe, expect, it, vi } from "vitest";
import { buildRegistry } from "../registry/bootstrap";
import { DEMO_FROZEN_UTC, SCREEN_01, SCREEN_01_WS, SCREEN_02, parseDemoOptions } from "../shell/demo/demo-workspace";
import { Shell } from "../shell/Shell";
import { visibleTooltip } from "../ui/Tooltip";

let shell: Shell | undefined;
let root: HTMLElement | undefined;
afterEach(() => {
  shell?.destroy();
  shell = undefined;
  root?.remove();
  vi.restoreAllMocks();
});

function boot(search: string): Shell {
  document.body.replaceChildren();
  root = document.createElement("div");
  document.body.append(root);
  const demo = parseDemoOptions(search);
  expect(demo).toBeDefined();
  shell = new Shell(root, { registry: buildRegistry({}, {}), demo: demo!, clock: false });
  return shell;
}

const chips = (s: Shell): string[] => s.layout.panels.map((p) => p.displayOverride?.chip ?? p.invokedCode);

describe("demo workspace", () => {
  it("parses the options and the frozen instant", () => {
    expect(parseDemoOptions("?demo=1")).toEqual({ screen: "01", frozenWallClockUtc: "2026-12-07T15:45:01Z" });
    expect(parseDemoOptions("?demo=1&screen=02&overlay=picker")).toEqual({ screen: "02", overlay: "picker", frozenWallClockUtc: DEMO_FROZEN_UTC });
    expect(parseDemoOptions("?demo=1&fn=AAPL%20DES")?.fn).toBe("AAPL DES");
    expect(parseDemoOptions("?demo=0")).toBeUndefined();
    expect(parseDemoOptions("")).toBeUndefined();
  });

  it("?demo=1 builds the 3-tab 01-launchpad page with the encoded rects", () => {
    const s = boot("?demo=1");
    expect(s.tabs.tabs.map((t) => t.title)).toEqual(["Launchpad: Credit PM", "Macro", "Brazil"]);
    expect(s.tabs.activeTab.title).toBe("Launchpad: Credit PM");
    expect(s.tabs.activeTab.pages).toHaveLength(3);
    expect(s.layout.preset.id).toBe("16:9");
    expect(s.layout.snap).toBe(true);
    expect(chips(s)).toEqual([...SCREEN_01.map((p) => p.chip), "WS"]);
    expect(s.layout.panels.map((p) => p.rect)).toEqual([...SCREEN_01.map((p) => p.rect), SCREEN_01_WS]);
    const focused = s.layout.getPanel(s.layout.focusedPanelId!);
    expect(focused?.displayOverride?.chip ?? focused?.invokedCode).toBe("CRYP");
    expect(root!.querySelector(".tb-conn__label")?.textContent).toBe("Demo");
    expect(document.querySelector('.ui-menu__item[data-id="export-csv"]')).not.toBeNull();
  });

  it("screen=00 shows the kit gallery inside the chrome", () => {
    const s = boot("?demo=1&screen=00");
    expect(s.tabs.activeTab.title).toBe("Components");
    expect(root!.querySelector(".gallery")).not.toBeNull();
  });

  it("screen=00: anatomy callouts 1-11 and the prototype legend wording", () => {
    boot("?demo=1&screen=00");
    const g = root!.querySelector<HTMLElement>(".gallery")!;
    const marks = [...g.querySelectorAll(".gallery__callout")].map((c) => c.textContent);
    expect(marks).toEqual(Array.from({ length: 11 }, (_, i) => String(i + 1)));
    const legend = g.querySelector(".gallery__legend")?.textContent ?? "";
    expect(legend).toContain("Code chip");
    expect(legend).toContain("Function title");
  });

  it("screen=00: compact xs table, inputs row, tool rows, tooltips, slider and tree", () => {
    vi.useFakeTimers();
    try {
      boot("?demo=1&screen=00");
      const g = root!.querySelector<HTMLElement>(".gallery")!;
      // 30.v2 compact table
      const xs = g.querySelectorAll<HTMLElement>(".ui-table--xs");
      expect(xs).toHaveLength(1);
      const firstCells = [...xs[0]!.querySelectorAll(".ui-table__row")].map((r) => r.querySelector("[role='cell']")?.textContent);
      expect(firstCells).toEqual(["PETR4", "VALE3", "ITUB4"]);
      // 30.v4 inputs row
      const inputs = g.querySelector<HTMLElement>(".gallery__inputs")!;
      expect(inputs.textContent).toContain("10D");
      expect(inputs.textContent).toContain("Window");
      expect(inputs.textContent).toContain("USD");
      expect(inputs.querySelectorAll(".ui-select--sm")).toHaveLength(1);
      expect(inputs.querySelectorAll(".ui-select--bare")).toHaveLength(1);
      // 30.v5 tool rows built with PanelToolbar
      const toolbars = [...g.querySelectorAll<HTMLElement>("[role=toolbar].ui-toolrow")];
      expect(toolbars.length).toBeGreaterThanOrEqual(2);
      expect(toolbars.some((t) => (t.textContent ?? "").includes("Period") && (t.textContent ?? "").includes("Set"))).toBe(true);
      // 30.v3 static plain-text tooltip samples
      const labels = [...g.querySelectorAll(".gallery__label")].map((l) => l.textContent);
      expect(labels).toContain("Menu · tooltip");
      expect(labels).toContain("Function tab row 22px · tool row 24px");
      expect(g.querySelectorAll(".ui-tooltip.is-static")).toHaveLength(2);
      const cell = g.querySelector<HTMLElement>('.gallery__icon[data-icon="search"]')!;
      cell.dispatchEvent(new Event("mouseenter"));
      vi.advanceTimersByTime(400);
      expect(visibleTooltip()).toBe("search");
      cell.dispatchEvent(new Event("mouseleave"));
      expect(visibleTooltip()).toBeUndefined();
      // 30.v8 slider and tree
      expect(g.querySelector("[role=slider]")).not.toBeNull();
      expect(g.querySelector("[role=tree]")).not.toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("screen=02 holds the ultrawide page, at most 12 panels", () => {
    const s = boot("?demo=1&screen=02");
    expect(s.tabs.activeTab.title).toBe("Launchpad: Cross-asset");
    expect(s.layout.preset.id).toBe("32:9");
    expect(s.layout.panels.length).toBeLessThanOrEqual(12);
    expect(chips(s)).toEqual(SCREEN_02.map((p) => p.chip));
    expect(s.layout.panels.map((p) => p.rect)).toEqual(SCREEN_02.map((p) => p.rect));
  });

  it("screen=02: the G header carries the ALRT bell (P1b) between freshness and Options, its popover open", () => {
    const s = boot("?demo=1&screen=02");
    const g = s.layout.panels.find((p) => p.invokedCode === "G")!;
    const header = root!.querySelector<HTMLElement>(`.panel[data-panel-id="${g.id}"] .panel__header`)!;
    const kids = [...header.children].map((c) => c.className);
    const bellAt = kids.findIndex((c) => c.includes("panel__action"));
    expect(kids[bellAt - 1]).toContain("freshness-badge");
    expect(kids[bellAt + 1]).toContain("panel__opt");
    const bell = header.querySelector<HTMLButtonElement>(".panel__action")!;
    expect(bell.getAttribute("aria-label")).toBe("New alert (ALRT)");
    expect(bell.getAttribute("aria-expanded")).toBe("true");
    expect(bell.classList.contains("is-open")).toBe(true);
    const pop = document.querySelector<HTMLElement>(".ui-popover.action-pop-frame")!;
    expect(pop.querySelector(".panel__chip")?.textContent).toBe("ALRT");
    expect(pop.querySelector(".action-pop__title")?.textContent).toBe("New price alert");
    expect(pop.textContent).toContain("ALRT is not available yet.");
    [...pop.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "Close")!.click();
    expect(document.querySelector(".action-pop-frame")).toBeNull();
    expect(bell.getAttribute("aria-expanded")).toBe("false");
    bell.click();
    expect(document.querySelector(".action-pop-frame")).not.toBeNull();
    bell.click();
    expect(document.querySelector(".action-pop-frame")).toBeNull();
    // Only the G panel has a header action; no other screen opens one.
    expect(root!.querySelectorAll(".panel__action")).toHaveLength(1);
    shell!.destroy();
    shell = undefined;
    boot("?demo=1");
    expect(root!.querySelectorAll(".panel__action")).toHaveLength(0);
  });

  it("screen=03 shows the New-tab page after Credit PM, Macro, Brazil", () => {
    const s = boot("?demo=1&screen=03");
    expect(s.tabs.tabs.map((t) => t.title)).toEqual(["Launchpad: Credit PM", "Macro", "Brazil", "New tab"]);
    expect(s.isNewTabShown).toBe(true);
    // Every recent-screen thumbnail carries exactly one accent cell (the saved focus).
    const recs = [...root!.querySelectorAll(".nt-recent .rec")];
    expect(recs).toHaveLength(5);
    for (const r of recs) expect(r.querySelectorAll(".thumb__r.is-on")).toHaveLength(1);
  });

  it("overlay=palette opens the palette with 'AAPL D'; overlay=picker opens the Add-component picker", () => {
    let s = boot("?demo=1&overlay=palette");
    expect(s.commandBar.isOpen).toBe(true);
    expect(root!.querySelector<HTMLInputElement>(".command-bar__input")?.value).toBe("AAPL D");
    s.destroy();
    shell = undefined;
    s = boot("?demo=1&overlay=picker");
    expect(document.querySelector(".picker")).not.toBeNull();
  });

  it("fn=AAPL%20DES produces one maximized panel", () => {
    const s = boot("?demo=1&fn=AAPL%20DES");
    expect(s.tabs.tabs).toHaveLength(1);
    expect(s.layout.panels.map((p) => [p.symbol, p.commandCode])).toEqual([["AAPL", "DES"]]);
    expect(s.layout.maximizedId).toBe(s.layout.panels[0]!.id);
  });

  it("never touches localStorage and reads the frozen clock", () => {
    const get = vi.spyOn(Storage.prototype, "getItem");
    const set = vi.spyOn(Storage.prototype, "setItem");
    const s = boot("?demo=1");
    s.executeInput("MSFT DES");
    s.tabs.flush();
    s.tick();
    expect(get).not.toHaveBeenCalled();
    expect(set).not.toHaveBeenCalled();
    expect(root!.querySelector(".tb-clock")?.textContent).toContain("10:45:01");
  });
});
