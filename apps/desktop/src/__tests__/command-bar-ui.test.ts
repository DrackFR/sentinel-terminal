// @vitest-environment jsdom
import { afterEach, describe, expect, it } from "vitest";
import { clearLogs, recentLogs } from "../telemetry/logger";
import { type Harness, makeShell } from "./ui-helpers";

let h: Harness;
afterEach(() => h.destroy());

describe("command bar shortcuts", () => {
  it.each([
    ["Ctrl+K", { key: "k", ctrlKey: true }],
    ["Cmd+K", { key: "k", metaKey: true }],
    ["backtick", { key: "`", code: "Backquote" }],
    ["section sign", { key: "§", code: "Backquote" }],
  ])("opens on %s", (_name, init) => {
    h = makeShell();
    expect(h.shell.commandBar.isOpen).toBe(false);
    const ev = h.key(init);
    expect(ev.defaultPrevented).toBe(true);
    expect(h.shell.commandBar.isOpen).toBe(true);
    expect(h.root.querySelector<HTMLElement>(".command-bar")?.hidden).toBe(false);
  });

  it("does not open on backtick typed inside another text input", () => {
    h = makeShell();
    const other = document.createElement("input");
    document.body.append(other);
    h.key({ key: "`", code: "Backquote" }, other);
    expect(h.shell.commandBar.isOpen).toBe(false);
    other.remove();
  });

  it("single Esc closes the overlay without closing a panel", () => {
    h = makeShell();
    h.open("MOST");
    h.key({ key: "k", ctrlKey: true });
    h.key({ key: "Escape" });
    expect(h.shell.commandBar.isOpen).toBe(false);
    expect(h.shell.layout.panels).toHaveLength(1);
    // The overlay Esc must not arm the double-Esc timer.
    h.clock.t += 100;
    h.key({ key: "Escape" });
    expect(h.shell.layout.panels).toHaveLength(1);
  });
});

describe("command bar interaction", () => {
  function type(text: string): void {
    h.shell.commandBar.setValue(text);
  }

  it("lists ranked suggestions and highlights a selection with arrows", () => {
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    type("des");
    const items = h.root.querySelectorAll(".command-bar__item");
    expect(items.length).toBeGreaterThan(0);
    expect(items[0]?.getAttribute("data-code")).toBe("DES");
    expect(items[0]?.getAttribute("aria-selected")).toBe("true");
    // SPEC-0020 A1 ranking: "des" now lists DES alone, so the arrows are exercised on "g".
    type("g");
    expect(h.root.querySelectorAll(".command-bar__item").length).toBeGreaterThan(1);
    h.key({ key: "ArrowDown" });
    expect(h.shell.commandBar.selectedIndex).toBe(1);
    h.key({ key: "ArrowUp" });
    expect(h.shell.commandBar.selectedIndex).toBe(0);
  });

  it("Tab autocompletes the command segment", () => {
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    type("fomc");
    h.key({ key: "Tab" });
    expect(h.shell.commandBar.value).toBe("MECO ");
    type("AAPL EQ");
    h.key({ key: "Tab" });
    expect(h.shell.commandBar.value.startsWith("AAPL EQ ")).toBe(true);
  });

  it("Tab never inserts a catalog code as modifier, nor inside copilot / dot text", () => {
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    for (const text of ["AAPL EQ G ", "AAPL EQ G 5", "?why ", ".VOLARB ", "MOST "]) {
      type(text);
      h.key({ key: "Tab" });
      expect(h.shell.commandBar.value, text).toBe(text);
    }
  });

  it("Enter executes a full line, opens a placeholder panel and closes the bar", () => {
    h = makeShell();
    h.key({ key: "`", code: "Backquote" });
    type("AAPL US EQ G 5y");
    h.key({ key: "Enter" });
    expect(h.shell.commandBar.isOpen).toBe(false);
    const p = h.shell.layout.panels[0];
    expect(p).toMatchObject({ commandCode: "G", symbol: "AAPL", exchange: "US", assetClass: "EQ", modifier: "5Y" });
    expect(p?.figi).toMatch(/^BBG/);
    const el = h.root.querySelector(".panel .placeholder");
    expect(el?.textContent).toContain("AAPL");
    expect(el?.textContent).toContain(p?.figi ?? "?");
  });

  it("Enter on a partial entry completes then executes (MOS -> MOST)", () => {
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    type("mos");
    h.key({ key: "Enter" });
    expect(h.shell.layout.panels[0]?.commandCode).toBe("MOST");
  });

  it("invalid input keeps the bar open and shows the error", () => {
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    type("AAPL WEI");
    h.key({ key: "Enter" });
    expect(h.shell.commandBar.isOpen).toBe(true);
    expect(h.root.querySelector(".command-bar__hint")?.getAttribute("data-state")).toBe("error");
    expect(h.shell.layout.panels).toHaveLength(0);
  });

  it("rejected and accepted commands never put raw user text into telemetry", () => {
    clearLogs();
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    type("AAPL sk-live-PROBE0123456789abcdef DES");
    h.key({ key: "Enter" });
    expect(h.root.querySelector(".command-bar__hint")?.textContent).toContain("sk-live-PROBE"); // UI keeps the detail
    h.shell.commandBar.close();
    h.open(".PROBEDOTNAME");
    h.open("?probe-copilot-text");
    const logs = JSON.stringify(recentLogs());
    expect(logs).not.toContain("PROBE0123456789");
    expect(logs).not.toContain("PROBEDOTNAME");
    expect(logs).not.toContain("probe-copilot-text");
  });

  it("dot-commands and ?/ prefixes open panels", () => {
    h = makeShell();
    h.open(".VOLARB PETR4");
    h.open("?why did NVDA gap");
    h.open("/summarize PETR4");
    expect(h.shell.layout.panels.map((p) => p.commandCode)).toEqual([".VOLARB", "NASK", "NASK"]);
    expect(h.shell.layout.panels[1]?.modifier).toBe("why did NVDA gap");
  });

  it("New-tab function cards launch commands and F1 opens contextual HELP", () => {
    h = makeShell();
    // SPEC-0020 §4.11: the pinned pills became the New-tab page's suggested-function cards.
    h.root.querySelector<HTMLButtonElement>('.fcard[data-code="MOST"]')?.click();
    expect(h.shell.layout.panels[0]?.commandCode).toBe("MOST");
    h.key({ key: "F1" });
    expect(h.shell.isHelpOpen).toBe(true);
    expect(h.root.querySelector(".help-modal__title")?.textContent).toBe("HELP MOST");
    h.key({ key: "Escape" });
    expect(h.shell.isHelpOpen).toBe(false);
  });
});
