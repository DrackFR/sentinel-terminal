// @vitest-environment jsdom
// SPEC-0020 §4.10 / §7: A1 ranking (PersonalBB P-23 (semantics)), "Did you mean" and the
// restyled palette. Vectors use a synthetic fixture; search.test.ts stays the old-contract guard.
import { afterEach, describe, expect, it, vi } from "vitest";
import type { CommandSpec } from "../command-bar/catalog";
import { COMMANDS } from "../command-bar/catalog";
import { didYouMean, fold, oneTypo, rankCommands, subseqScore, suggest } from "../command-bar/search";
import { clearLogs, recentLogs } from "../telemetry/logger";
import { type Harness, makeShell } from "./ui-helpers";

function cmd(code: string, aliases: string[], title: string, keywords: string[] = []): CommandSpec {
  return { code, aliases, domain: "Core", domainIndex: 0, scope: "global", assetClasses: [], title, keywords } as unknown as CommandSpec;
}

const FIXTURE: CommandSpec[] = [
  cmd("CHART", ["GP", "G", "GIP"], "Price chart", ["candles"]),
  cmd("CGRID", [], "Chart grid"),
  cmd("DESC", ["DES"], "Company description"),
  cmd("DIV", [], "Dividends"),
  cmd("DOCS", [], "Filings"),
  cmd("DCF", [], "Discounted cash flow"),
  cmd("FIN", [], "Financial analysis"),
  cmd("GARCH", [], "GARCH volatility"),
  cmd("HELP", [], "Help"),
  cmd("NEWS", [], "News"),
  cmd("W", [], "Monitor"),
  cmd("IPCA", [], "Índice de preços ao consumidor", ["inflação"]),
];

const codes = (q: string, opts: Parameters<typeof rankCommands>[2] = {}): string[] => rankCommands(q, FIXTURE, opts).map((r) => r.command.code);

describe("A1 ranking vectors (synthetic fixture)", () => {
  it("folds accents and case", () => {
    expect(fold("Índice de Preços")).toBe("indice de precos");
  });

  it("tiers: exact then word", () => {
    const r = rankCommands("chart", FIXTURE);
    expect(r.map((x) => [x.command.code, x.tier])).toEqual([
      ["CHART", "exact"],
      ["CGRID", "word"],
    ]);
  });

  it("prefix ties: shorter first, then code order", () => {
    expect(codes("d")).toEqual(["DCF", "DIV", "DESC", "DOCS"]);
  });

  it("recency bonus, clamped to 0..1", () => {
    expect(codes("d", { recency: (c) => (c === "DOCS" ? 1 : 0) })[0]).toBe("DOCS");
    const one = codes("d", { recency: (c) => (c === "DOCS" ? 1 : 0) });
    const clamped = codes("d", { recency: (c) => (c === "DOCS" ? 2 : c === "DIV" ? -5 : 0) });
    expect(clamped).toEqual(one);
  });

  it("aliases, prefixes and words", () => {
    expect(codes("gp")[0]).toBe("CHART");
    expect(codes("g").slice(0, 2)).toEqual(["GARCH", "CHART"]);
    expect(codes("dividends")[0]).toBe("DIV");
  });

  it("one typo and letters", () => {
    expect(codes("cahrt")[0]).toBe("CHART");
    expect(codes("chrt")[0]).toBe("CHART");
    expect(codes("garh")[0]).toBe("GARCH");
  });

  it("folded words and keywords", () => {
    for (const q of ["indice", "ÍNDICE", "precos", "inflacao", "infla"]) expect(codes(q)[0]).toBe("IPCA");
    expect(codes("candles")[0]).toBe("CHART");
  });

  it("no match and limit", () => {
    for (const q of ["xyz", "petr4", "", "  "]) expect(codes(q)).toEqual([]);
    expect(rankCommands("d", FIXTURE, { limit: 2 })).toHaveLength(2);
  });

  it("subseqScore and oneTypo", () => {
    expect(subseqScore("xy", "chart")).toBeNull();
    expect(subseqScore("cha", "chart")!).toBeGreaterThan(subseqScore("crt", "chart")!);
    for (const t of ["cahrt", "chat", "chartt", "chrat", "hcart"]) expect(oneTypo(t, "chart")).toBe(true);
    expect(oneTypo("chart", "chart")).toBe(false);
    expect(oneTypo("ch", "chart")).toBe(false);
  });
});

describe("A1 ranking on the real catalog", () => {
  const real = (q: string, opts: Parameters<typeof rankCommands>[2] = {}): string[] => rankCommands(q, COMMANDS, opts).map((r) => r.command.code);
  it("vectors", () => {
    expect(real("d").slice(0, 3)).toEqual(["DCF", "DEB", "DES"]);
    expect(real("d", { recency: (c) => (c === "DVD" ? 1 : 0) })[0]).toBe("DVD");
    expect(real("hlep")[0]).toBe("HELP");
    expect(real("dess")[0]).toBe("DES");
    expect(real("kalsh")[0]).toBe("KALSHI");
    expect(real("prediction").slice(0, 2)).toEqual(["KALSHI", "POLY"]);
    expect(real("Prédiction").slice(0, 2)).toEqual(["KALSHI", "POLY"]);
  });

  it("symbol order: exact ticker first; a recent line lifts its symbol", () => {
    const s = suggest("aapl").filter((x) => x.kind === "symbol");
    expect(s[0]?.kind === "symbol" && s[0].symbol.symbol).toBe("AAPL");
    const m = suggest("m", 12, { recentLines: ["MSFT DES"] }).filter((x) => x.kind === "symbol");
    expect(m[0]?.kind === "symbol" && m[0].symbol.symbol).toBe("MSFT");
  });
});

describe("didYouMean", () => {
  it.each([
    ["AAPL DESS", "AAPL DES"],
    ["AAPL EQ DESS", "AAPL EQ DES"],
    ["AAPL TAPS 5D", "AAPL TAS 5D"],
    ["EURUSD TAPS", "EURUSD TAS"],
    ["HLEP", "HELP"],
    ["hlep", "HELP"],
    ["KALSI", "KALSHI"],
    ["AAPL GIPP", "AAPL GIP"],
  ])("%s -> %s", (line, fixed) => {
    expect(didYouMean(line)?.line).toBe(fixed);
  });

  it.each(["DESS", "AAPL WEII", "AAPL FAA", "AAPL MOVV", "AAPL DES", "?hlep"])("%s -> undefined", (line) => {
    expect(didYouMean(line)).toBeUndefined();
  });
});

let h: Harness | undefined;
afterEach(() => {
  h?.destroy();
  h = undefined;
  vi.useRealTimers();
});

describe("palette (restyled command bar)", () => {
  it("anchors under the titlebar command line and has no mono class", () => {
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    expect(h.shell.commandBar.isOpen).toBe(true);
    expect(h.root.querySelector(".command-bar")).not.toBeNull();
    expect(document.querySelector(".mono")).toBeNull();
    expect(h.root.querySelector(".cmdline")).not.toBeNull();
  });

  it("Shift+Enter opens the line in a new tab", () => {
    h = makeShell();
    h.open("AAPL G");
    const before = h.shell.tabs.tabs.length;
    h.key({ key: "k", ctrlKey: true });
    h.shell.commandBar.setValue("MSFT DES");
    h.key({ key: "Enter", shiftKey: true });
    expect(h.shell.tabs.tabs.length).toBe(before + 1);
    expect(h.shell.layout.panels.map((p) => p.commandCode)).toEqual(["DES"]);
  });

  it("AAPL DESS shows the error and the offer; Alt+Enter opens DES with one undo entry; telemetry is clean", () => {
    h = makeShell();
    clearLogs();
    h.key({ key: "k", ctrlKey: true });
    h.shell.commandBar.setValue("AAPL DESS");
    h.key({ key: "Enter" });
    expect(h.shell.commandBar.isOpen).toBe(true);
    expect(h.shell.commandBar.offeredLine).toBe("AAPL DES");
    expect(h.root.querySelector(".command-bar__offer")?.textContent).toContain("AAPL DES");
    h.key({ key: "Enter", altKey: true });
    expect(h.shell.layout.panels.map((p) => [p.symbol, p.commandCode])).toEqual([["AAPL", "DES"]]);
    expect(h.shell.layout.undoDepth).toBe(1);
    const dym = recentLogs().filter((r) => r.message === "did you mean");
    expect(dym.map((r) => r.fields)).toEqual([{ kind: "did_you_mean", accepted: true }]);
    expect(JSON.stringify(recentLogs())).not.toMatch(/DESS|AAPL/);
  });

  it("Enter opens the top keyword / title match; fuzzy-tier (typo, letters) top matches wait for the offer", () => {
    const enter = (line: string): { panels: string[]; open: boolean; offer: string | undefined } => {
      h?.destroy();
      h = makeShell();
      h.key({ key: "k", ctrlKey: true });
      h.shell.commandBar.setValue(line);
      h.key({ key: "Enter" });
      return {
        panels: h.shell.layout.panels.map((p) => p.commandCode),
        open: h.shell.commandBar.isOpen,
        offer: h.shell.commandBar.offeredLine,
      };
    };
    expect(enter("fomc")).toEqual({ panels: ["MECO"], open: false, offer: undefined });
    expect(enter("jupyter")).toEqual({ panels: ["QNT"], open: false, offer: undefined });
    expect(enter("vault")).toEqual({ panels: ["KEYS"], open: false, offer: undefined });
    expect(enter("AAPL descr")).toEqual({ panels: ["DES"], open: false, offer: undefined });
    expect(enter("AAPL DE")).toEqual({ panels: ["DES"], open: false, offer: undefined });
    expect(enter("AAPL DESS")).toEqual({ panels: [], open: true, offer: "AAPL DES" });
    // letters tier (subsequence only, not one typo away) waits too.
    expect(enter("FUS")).toMatchObject({ panels: [], open: true });
  });

  it("an arrow-selected fuzzy suggestion applies on Enter; the default top one still waits", () => {
    const run = (line: string, arrows: ("ArrowDown" | "ArrowUp")[]): { panels: string[]; open: boolean } => {
      h?.destroy();
      h = makeShell();
      h.key({ key: "k", ctrlKey: true });
      h.shell.commandBar.setValue(line);
      for (const key of arrows) h.key({ key });
      h.key({ key: "Enter" });
      return { panels: h.shell.layout.panels.map((p) => p.commandCode), open: h.shell.commandBar.isOpen };
    };
    // typo tier: an explicit Down/Up round trip back onto DES is a choice, not a silent guess.
    expect(run("AAPL DESS", [])).toEqual({ panels: [], open: true });
    expect(run("AAPL DESS", ["ArrowDown", "ArrowUp"])).toEqual({ panels: ["DES"], open: false });
    // letters tier: CCT ranks COT (typo) first and CONNECT (letters) second.
    h!.destroy();
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    h.shell.commandBar.setValue("CCT");
    const codes = h.shell.commandBar.currentSuggestions.map((s) => (s.kind === "command" ? s.command.code : ""));
    const at = codes.indexOf("CONNECT");
    expect(at).toBeGreaterThan(0);
    expect(run("CCT", [])).toEqual({ panels: [], open: true });
    expect(run("CCT", Array.from({ length: at }, () => "ArrowDown" as const))).toEqual({ panels: ["CONNECT"], open: false });
    // Typing after an arrow move clears the explicit choice again.
    h!.destroy();
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    h.shell.commandBar.setValue("AAPL DES");
    h.key({ key: "ArrowDown" });
    h.shell.commandBar.setValue("AAPL DESS");
    h.key({ key: "Enter" });
    expect(h.shell.layout.panels).toHaveLength(0);
    expect(h.shell.commandBar.offeredLine).toBe("AAPL DES");
  });

  it("typing, Esc and the 8 s timer clear the offer", () => {
    vi.useFakeTimers();
    h = makeShell();
    const offer = (): void => {
      h!.key({ key: "k", ctrlKey: true });
      h!.shell.commandBar.setValue("AAPL DESS");
      h!.key({ key: "Enter" });
      expect(h!.shell.commandBar.offeredLine).toBe("AAPL DES");
    };
    offer();
    const input = h.root.querySelector<HTMLInputElement>(".command-bar__input")!;
    input.value = "AAPL DESX";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    expect(h.shell.commandBar.offeredLine).toBeUndefined();
    h.key({ key: "Escape" });
    offer();
    h.key({ key: "Escape" });
    expect(h.shell.commandBar.offeredLine).toBeUndefined();
    offer();
    vi.advanceTimersByTime(8_000);
    expect(h.shell.commandBar.offeredLine).toBeUndefined();
  });
});
