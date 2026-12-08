// @vitest-environment jsdom
// SPEC-0020 §4.3 workspace tabs: create, close, restore, cycle, rename, reorder, automatic title.
import { afterEach, describe, expect, it } from "vitest";
import { MAX_TABS, MAX_TAB_TITLE } from "../shell/workspace";
import { TAB_LIMIT_MESSAGE } from "../shell/Shell";
import { type Harness, makeShell } from "./ui-helpers";

let h: Harness | undefined;
afterEach(() => {
  h?.destroy();
  h = undefined;
});

const titles = (x: Harness): string[] => x.shell.tabs.tabs.map((t) => t.title);
const active = (x: Harness): string => x.shell.tabs.activeTab.title;

describe("tabs", () => {
  it("Ctrl+T creates and activates New tab and refuses past 16 with a status message", () => {
    h = makeShell();
    const n0 = h.shell.tabs.tabs.length;
    h.key({ key: "t", ctrlKey: true });
    expect(h.shell.tabs.tabs.length).toBe(n0 + 1);
    expect(active(h)).toBe("New tab");
    while (h.shell.tabs.tabs.length < MAX_TABS)
      h.key({ key: "t", ctrlKey: true });
    h.key({ key: "t", ctrlKey: true });
    expect(h.shell.tabs.tabs.length).toBe(MAX_TABS);
    expect(h.root.querySelector(".statusbar")?.textContent).toContain(
      TAB_LIMIT_MESSAGE,
    );
  });

  it("Ctrl+W closes; Ctrl+Shift+T restores pages, rects, groups and symbols with pending badges", () => {
    h = makeShell();
    h.open("AAPL G");
    const p = h.shell.layout.panels[0]!;
    h.shell.layout.setGroup(p.id, "B");
    h.shell.layout.setFreshness(p.id, {
      code: "A",
      sourceProvider: "mock",
      updatedAtUtc: new Date().toISOString(),
    });
    const rect = { ...p.rect };
    h.key({ key: "t", ctrlKey: true });
    h.key({ key: "1", ctrlKey: true });
    const closedTitle = active(h);
    h.key({ key: "w", ctrlKey: true });
    expect(titles(h)).not.toContain(closedTitle);
    h.key({ key: "T", ctrlKey: true, shiftKey: true });
    expect(active(h)).toBe(closedTitle);
    const q = h.shell.layout.panels[0]!;
    expect([q.symbol, q.group, q.rect]).toEqual(["AAPL", "B", rect]);
    expect(["STALE", "*"]).toContain(
      h.root.querySelector<HTMLElement>(".freshness-badge")?.dataset["code"],
    );
  });

  it("closing the last tab leaves exactly one fresh tab", () => {
    h = makeShell();
    h.open("AAPL G");
    while (h.shell.tabs.tabs.length > 1) h.key({ key: "w", ctrlKey: true });
    h.key({ key: "w", ctrlKey: true });
    expect(h.shell.tabs.tabs).toHaveLength(1);
    expect(h.shell.layout.panels).toHaveLength(0);
  });

  it("Ctrl+Tab, Ctrl+Shift+Tab and Ctrl+1..9 cycle and jump", () => {
    h = makeShell();
    h.key({ key: "t", ctrlKey: true });
    h.key({ key: "t", ctrlKey: true });
    const ids = h.shell.tabs.tabs.map((t) => t.id);
    h.key({ key: "1", ctrlKey: true });
    expect(h.shell.tabs.activeTab.id).toBe(ids[0]);
    h.key({ key: "Tab", ctrlKey: true });
    expect(h.shell.tabs.activeTab.id).toBe(ids[1]);
    h.key({ key: "Tab", ctrlKey: true, shiftKey: true });
    h.key({ key: "Tab", ctrlKey: true, shiftKey: true });
    expect(h.shell.tabs.activeTab.id).toBe(ids[2]);
    h.key({ key: "9", ctrlKey: true });
    expect(h.shell.tabs.activeTab.id).toBe(ids[ids.length - 1]);
  });

  it("F2 and double-click rename: trim, 48-character cap, empty reverts to automatic", () => {
    h = makeShell();
    h.open("AAPL G");
    const auto = active(h);
    const rename = (text: string, via: "f2" | "dbl"): void => {
      if (via === "f2") h!.key({ key: "F2" });
      else
        h!.root
          .querySelector(".tab.active")
          ?.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
      const input = h!.root.querySelector<HTMLInputElement>(".tab-rename")!;
      input.value = text;
      input.dispatchEvent(
        new KeyboardEvent("keydown", { key: "Enter", bubbles: true }),
      );
    };
    rename("  Rates desk  ", "f2");
    expect(active(h)).toBe("Rates desk");
    rename("x".repeat(80), "dbl");
    expect(active(h)).toHaveLength(MAX_TAB_TITLE);
    rename("   ", "f2");
    expect(active(h)).toBe(auto);
  });

  it("Ctrl+Shift+PageUp/Down and a pointer drag reorder", () => {
    h = makeShell();
    h.key({ key: "t", ctrlKey: true });
    h.key({ key: "t", ctrlKey: true });
    const [a, b, c] = h.shell.tabs.tabs.map((t) => t.id);
    h.key({ key: "PageUp", ctrlKey: true, shiftKey: true }); // active = c
    expect(h.shell.tabs.tabs.map((t) => t.id)).toEqual([a, c, b]);
    h.key({ key: "PageDown", ctrlKey: true, shiftKey: true });
    expect(h.shell.tabs.tabs.map((t) => t.id)).toEqual([a, b, c]);
    // Pointer drag: tab a dragged past the middle of tab c.
    const els = [...h.root.querySelectorAll<HTMLElement>(".tab")];
    els.forEach((el, i) => {
      el.getBoundingClientRect = () => ({
        left: i * 100,
        right: i * 100 + 100,
        width: 100,
        top: 0,
        bottom: 32,
        height: 32,
        x: i * 100,
        y: 0,
        toJSON: () => ({}),
      });
    });
    els[0]!.dispatchEvent(
      new MouseEvent("mousedown", { bubbles: true, button: 0, clientX: 10 }),
    );
    document.dispatchEvent(
      new MouseEvent("mousemove", { bubbles: true, clientX: 260 }),
    );
    document.dispatchEvent(
      new MouseEvent("mouseup", { bubbles: true, clientX: 260 }),
    );
    expect(h.shell.tabs.tabs.map((t) => t.id)).toEqual([b, c, a]);
  });

  it("the automatic title becomes <CODE> <title> after the first open", () => {
    h = makeShell();
    h.key({ key: "t", ctrlKey: true });
    expect(active(h)).toBe("New tab");
    h.open("AAPL DES");
    expect(active(h)).toBe("DES Security description");
  });
});
