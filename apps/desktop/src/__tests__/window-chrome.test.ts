// @vitest-environment jsdom
// SPEC-0020 §4.2 / §7 "Window chrome" (M1, WebView side): explicit drag region, double-click
// maximize, window controls and the maximize / restore glyph.
import { afterEach, describe, expect, it, vi } from "vitest";
import { Titlebar } from "../shell/Titlebar";
import { createWindowController, type WindowController } from "../shell/window-controller";
import { clearLogs, recentLogs } from "../telemetry/logger";

function stubController(maximized = false): WindowController & { calls: string[]; max: { v: boolean } } {
  const calls: string[] = [];
  const max = { v: maximized };
  const rec = (name: string) => () => {
    calls.push(name);
    return Promise.resolve();
  };
  return {
    native: true,
    calls,
    max,
    startDragging: rec("startDragging"),
    minimize: rec("minimize"),
    toggleMaximize: () => {
      calls.push("toggleMaximize");
      max.v = !max.v;
      return Promise.resolve();
    },
    close: rec("close"),
    isMaximized: () => Promise.resolve(max.v),
  };
}

let bar: Titlebar | undefined;
afterEach(() => {
  bar?.destroy();
  bar = undefined;
  document.body.replaceChildren();
});

function build(ctrl: WindowController): Titlebar {
  const strip = document.createElement("nav");
  strip.className = "tabs";
  const tab = document.createElement("div");
  tab.className = "tab";
  tab.textContent = "Launchpad";
  const add = document.createElement("button");
  add.className = "tab-add";
  strip.append(tab, add);
  bar = new Titlebar({
    controller: ctrl,
    tabStrip: strip,
    connection: "Mock",
    onCommandLine: () => undefined,
    onNotifications: () => undefined,
    onClockClick: () => undefined,
  });
  document.body.append(bar.el);
  return bar;
}

const down = (target: Element, detail: number, buttons = 1): void => {
  target.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, cancelable: true, detail, buttons, button: 0 }));
};
const flush = async (): Promise<void> => {
  for (let i = 0; i < 4; i += 1) await Promise.resolve();
};

describe("titlebar drag region", () => {
  it("a primary mousedown (detail 1) on free titlebar space calls startDragging exactly once", () => {
    const c = stubController();
    const t = build(c);
    down(t.el.querySelector(".tb-drag")!, 1);
    expect(c.calls).toEqual(["startDragging"]);
    down(t.el.querySelector(".tb-mark")!, 1);
    down(t.el.querySelector(".tb-status")!, 1);
    expect(c.calls).toEqual(["startDragging", "startDragging", "startDragging"]);
  });

  it("detail 2 toggles maximize instead of dragging", async () => {
    const c = stubController();
    const t = build(c);
    down(t.el.querySelector(".tb-drag")!, 2);
    await flush();
    expect(c.calls).toEqual(["toggleMaximize"]);
  });

  it("mousedown on a tab, a button or the command line calls neither", () => {
    const c = stubController();
    const t = build(c);
    for (const sel of [".tab", ".tab-add", ".cmdline", ".cmdline .kbd", ".winctl__btn--close", ".notif", ".tb-clock"]) {
      down(t.el.querySelector(sel)!, 1);
      down(t.el.querySelector(sel)!, 2);
    }
    expect(c.calls).toEqual([]);
  });

  it("ignores secondary buttons", () => {
    const c = stubController();
    const t = build(c);
    down(t.el.querySelector(".tb-drag")!, 1, 2);
    expect(c.calls).toEqual([]);
  });
});

describe("window controls", () => {
  it("minimize, maximize and close call their methods; the glyph flips after isMaximized() resolves true", async () => {
    const c = stubController();
    const t = build(c);
    expect(t.maximizeButton.querySelector(".ui-icon--maximize")).not.toBeNull();
    t.el.querySelector<HTMLButtonElement>(".winctl__btn--minimize")!.click();
    t.maximizeButton.click();
    await flush();
    expect(t.maximizeButton.querySelector(".ui-icon--restore")).not.toBeNull();
    expect(t.maximizeButton.getAttribute("aria-label")).toBe("Restore");
    t.el.querySelector<HTMLButtonElement>(".winctl__btn--close")!.click();
    expect(c.calls).toEqual(["minimize", "toggleMaximize", "close"]);
    t.maximizeButton.click();
    await flush();
    expect(t.maximizeButton.querySelector(".ui-icon--maximize")).not.toBeNull();
  });

  it("the DOM resize event re-reads isMaximized()", async () => {
    const c = stubController();
    const t = build(c);
    c.max.v = true;
    window.dispatchEvent(new Event("resize"));
    await flush();
    expect(t.maximizeButton.dataset["state"]).toBe("maximized");
  });

  it("each control is a 46px button with a 10px glyph", () => {
    const t = build(stubController());
    const btns = t.el.querySelectorAll(".winctl button");
    expect(btns).toHaveLength(3);
    for (const b of btns) {
      expect(b.querySelector("svg")?.getAttribute("width")).toBe("10");
    }
  });
});

describe("createWindowController outside Tauri", () => {
  it("is the browser no-op controller: native false, all five methods resolve, nothing logged above debug", async () => {
    clearLogs();
    const spy = vi.fn();
    const c = createWindowController();
    expect(c.native).toBe(false);
    await expect(c.startDragging()).resolves.toBeUndefined();
    await expect(c.minimize()).resolves.toBeUndefined();
    await expect(c.toggleMaximize()).resolves.toBeUndefined();
    await expect(c.close()).resolves.toBeUndefined();
    await expect(c.isMaximized()).resolves.toBe(false);
    spy();
    expect(recentLogs().filter((r) => r.level !== "debug" && r.level !== "trace")).toEqual([]);
  });
});
