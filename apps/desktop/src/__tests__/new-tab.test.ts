// @vitest-environment jsdom
// SPEC-0020 §4.11 New-tab page: regions in prototype order, market-hours line at the frozen demo
// instant (A1 P-27 sessions), launcher focus, suggested cards, recent screens, pins, snapshot, footer.
import { afterEach, describe, expect, it } from "vitest";
import { COMMANDS, resolveCommand } from "../command-bar/catalog";
import { LATER_SPEC, SUGGESTED_CODES, marketHoursLine, marketStatus } from "../shell/NewTabPage";
import { MAX_PINNED, createMemoryPersistence } from "../shell/persistence";
import { clearLogs, recentLogs } from "../telemetry/logger";
import { type Harness, makeShell } from "./ui-helpers";

const DEMO_INSTANT = Date.parse("2026-12-07T15:45:01Z");

let h: Harness | undefined;
afterEach(() => {
  h?.destroy();
  h = undefined;
  clearLogs();
});

function shell(extra: Parameters<typeof makeShell>[1] = {}): Harness {
  return makeShell("16:9", { wallClock: () => DEMO_INSTANT, ...extra });
}

const nt = (x: Harness): HTMLElement => x.shell.newTabPageElement!;

describe("new-tab page", () => {
  it("renders every region in prototype order on an empty page", () => {
    h = shell();
    expect(h.shell.isNewTabShown).toBe(true);
    const root = nt(h);
    const order = [".nt-app", ".nt-top", ".nt-hero", ".nt-cmd", ".nt-try", ".nt-grid", ".nt-foot"];
    const all = [...root.querySelectorAll<HTMLElement>(order.join(", "))];
    expect(all.map((e) => order.find((s) => e.matches(s)))).toEqual(order);
    const rails = [...root.querySelectorAll(".nt-app .ftab")].map((t) => [t.textContent, t.getAttribute("aria-disabled") === "true"]);
    expect(rails).toEqual([
      ["Start", false],
      ["Functions", false],
      ["Screens", false],
      ["Securities", true],
      ["Research", true],
      ["Help", false],
    ]);
    expect(root.querySelector(".nt-hero")?.textContent).toContain("Every market, one quiet screen.");
    const sections = [...root.querySelectorAll(".nt-grid .nt-sec .eyebrow")].map((e) => e.textContent);
    expect(sections).toEqual(["Suggested functions", "Recent screens", "Pinned securities", "Market snapshot"]);
    expect(root.querySelector(".nt-foot")?.textContent).toMatch(/For you.*HELP.*WS.*KEYS/);
  });

  it("market-hours line and words at the frozen instant", () => {
    expect(marketHoursLine(DEMO_INSTANT)).toBe("Monday, December 7, 2026 · New York 10:45 · São Paulo 12:45 · London 15:45 · Tokyo 00:45");
    expect(marketStatus(DEMO_INSTANT)).toEqual([
      { label: "US equities open", open: true, detail: "· closes in 5h 15m" },
      { label: "B3 open", open: true },
      { label: "Tokyo closed", open: false },
    ]);
    h = shell();
    const status = nt(h).querySelector(".nt-status")?.textContent ?? "";
    expect(status).toContain("US equities open");
    expect(status).toContain("closes in 5h 15m");
    expect(status).toContain("Tokyo closed");
  });

  it("Ctrl+T focuses the launcher", () => {
    h = shell();
    h.open("AAPL DES");
    h.key({ key: "t", ctrlKey: true });
    expect(h.shell.isNewTabShown).toBe(true);
    expect(document.activeElement).toBe(nt(h).querySelector(".nt-cmd__input"));
  });

  it("12 suggested cards in prototype order; absent codes disabled with the tooltip; Browse all n", () => {
    h = shell();
    const cards = [...nt(h).querySelectorAll<HTMLElement>(".fcard")];
    expect(cards.map((c) => c.dataset["code"])).toEqual(["WEI", "G", "N", "PORT", "ECO", "HMAP", "RRG", "CENB", "OVD", "SPLC", "RMS", "MOST"]);
    expect(SUGGESTED_CODES).toHaveLength(12);
    for (const c of cards) {
      const absent = resolveCommand(c.dataset["code"]!) === undefined;
      expect(c.getAttribute("aria-disabled") === "true").toBe(absent);
      expect(c.dataset["tip"]).toBe(absent ? LATER_SPEC : undefined);
    }
    expect(LATER_SPEC).toBe("Arrives with a later Spec");
    expect(nt(h).querySelector(".nt-browse")?.textContent).toBe(`Browse all ${COMMANDS.length}`);
  });

  it("a card opens its function, and the first open switches the page to the canvas", () => {
    h = shell();
    nt(h).querySelector<HTMLElement>('.fcard[data-code="G"]')!.click();
    expect(h.shell.layout.panels.map((p) => p.commandCode)).toEqual(["G"]);
    expect(h.shell.isNewTabShown).toBe(false);
  });

  it("recent screens newest first open into this tab", () => {
    h = shell();
    h.open("AAPL DES");
    h.shell.tabs.saveScreen("Older");
    h.open("MSFT G");
    h.shell.tabs.saveScreen("Newer");
    h.key({ key: "t", ctrlKey: true });
    const rows = [...nt(h).querySelectorAll<HTMLElement>(".nt-recent .rec")];
    expect(rows.map((r) => r.querySelector("b")?.textContent)).toEqual(["Newer", "Older"]);
    expect(rows[1]!.textContent).toContain("1 panel");
    const tabs = h.shell.tabs.tabs.length;
    rows[1]!.click();
    expect(h.shell.tabs.tabs.length).toBe(tabs);
    expect(h.shell.layout.panels.map((p) => p.commandCode)).toEqual(["DES"]);
  });

  it("each recent thumbnail accents the panel that was focused when the screen was saved", () => {
    h = shell();
    h.open("AAPL DES");
    h.open("MSFT G");
    const [first, second] = h.shell.layout.panels.map((p) => p.id);
    h.shell.layout.focus(second!);
    h.shell.tabs.saveScreen("A");
    h.shell.layout.focus(first!);
    h.shell.tabs.saveScreen("B");
    h.key({ key: "t", ctrlKey: true });
    const accent = (name: string): number[] => {
      const row = nt(h!).querySelector<HTMLElement>(`.nt-recent .rec[data-screen="${name}"]`)!;
      return [...row.querySelectorAll(".thumb__r")].flatMap((r, i) => (r.classList.contains("is-on") ? [i] : []));
    };
    expect(accent("A")).toEqual([1]);
    expect(accent("B")).toEqual([0]);
  });

  it("pinned securities persist (max 12) and render as chips outside demo mode; snapshot shows the Statement", () => {
    const store = createMemoryPersistence();
    h = shell({ persistence: store });
    h.shell.tabs.setPinned(Array.from({ length: 15 }, (_, i) => `S${i}`));
    expect(h.shell.tabs.pinned).toHaveLength(MAX_PINNED);
    h.shell.tabs.flush();
    expect(store.load()?.pinned).toHaveLength(MAX_PINNED);
    h.shell.tick?.();
    h.key({ key: "t", ctrlKey: true });
    expect([...nt(h).querySelectorAll(".nt-pins .pin b")].map((b) => b.textContent)).toEqual(Array.from({ length: 12 }, (_, i) => `S${i}`));
    expect(nt(h).textContent).toContain("Appears when the monitors pack is installed.");
  });

  it("demo mode shows the snapshot demo constants with the DemoBadge", () => {
    h = shell({ demo: { screen: "03", frozenWallClockUtc: "2026-12-07T15:45:01Z" } });
    const snap = nt(h);
    expect(snap.querySelector(".nt-stats")?.textContent).toContain("6,912.48");
    expect(snap.querySelector(".ui-demo-badge, .demo-badge, [data-demo]")).not.toBeNull();
  });

  it("recent command lines are persisted (8) and never logged", () => {
    const store = createMemoryPersistence();
    h = shell({ persistence: store });
    clearLogs();
    for (const s of ["AAPL", "MSFT", "NVDA", "AMZN", "GOOGL", "META", "TSLA", "JPM", "PETR4"]) h.open(`${s} DES`);
    h.shell.tabs.flush();
    const recent = store.load()!.recent;
    expect(recent).toHaveLength(8);
    expect(recent[0]).toBe("PETR4 DES");
    expect(JSON.stringify(recentLogs())).not.toMatch(/AAPL|MSFT|PETR4/);
  });
});
