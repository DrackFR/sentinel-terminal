import { describe, expect, it } from "vitest";
import { COMMANDS } from "../command-bar/catalog";
import { analyzeInput, suggest, fuzzyScore } from "../command-bar/search";
import { MOCK_SYMBOLS, MOCK_SYMBOL_COUNT, lookupSymbol, mockFigi } from "../command-bar/symbols";

function codes(input: string, limit = 216): string[] {
  return suggest(input, limit).flatMap((s) => (s.kind === "command" ? [s.command.code] : []));
}

describe("fuzzy ranking", () => {
  it("ranks exact code first, then prefix, then fuzzy", () => {
    expect(codes("des")[0]).toBe("DES");
    expect(codes("hel")[0]).toBe("HELP");
    expect(fuzzyScore("des", "des")).toBeGreaterThan(fuzzyScore("des", "desk"));
    expect(fuzzyScore("des", "desk")).toBeGreaterThan(fuzzyScore("des", "xdesk"));
    expect(fuzzyScore("ds", "des")).toBeGreaterThan(0);
    expect(fuzzyScore("zzz", "des")).toBe(0);
  });

  it("matches aliases", () => {
    // SPEC-0020 A1: a code prefix (OWNN, 898) outranks an exact alias (OWN, 850), as GARCH outranks G.
    expect(codes("own").slice(0, 2)).toEqual(["OWNN", "HDS"]);
    expect(codes("prtu")[0]).toBe("PORT");
    expect(codes("fxg")[0]).toBe("FX");
  });

  it("supports semantic keywords (fomc -> MECO, jupyter -> QNT, vault -> KEYS)", () => {
    expect(codes("fomc")[0]).toBe("MECO");
    expect(codes("jupyter")[0]).toBe("QNT");
    expect(codes("vault")[0]).toBe("KEYS");
  });

  it("matches title words", () => {
    expect(codes("heatmap")).toContain("IMAP");
    expect(codes("earnings")).toContain("ERN");
  });

  it("surfaces mock symbols while typing the first token", () => {
    const s = suggest("aapl");
    expect(s.some((x) => x.kind === "symbol" && x.symbol.symbol === "AAPL")).toBe(true);
  });

  it("returns nothing for copilot / dot prefixes", () => {
    expect(suggest("?hello")).toEqual([]);
    expect(suggest(".vol")).toEqual([]);
  });

  it("has 1,000 mock symbols with canonical FIGI placeholders", () => {
    expect(MOCK_SYMBOLS).toHaveLength(MOCK_SYMBOL_COUNT);
    expect(new Set(MOCK_SYMBOLS.map((s) => s.symbol)).size).toBe(MOCK_SYMBOL_COUNT);
    expect(lookupSymbol("aapl")?.figi).toBe(mockFigi("AAPL"));
    expect(mockFigi("AAPL")).toMatch(/^BBG[0-9A-Z]{9}$/);
  });
});

describe("contextual asset-class discovery", () => {
  it("analyzes `AAPL EQ` as symbol + class with empty command query", () => {
    expect(analyzeInput("AAPL EQ")).toEqual({ symbol: "AAPL", assetClass: "EQ", commandQuery: "", firstToken: false, segment: "command" });
    expect(analyzeInput("AAPL EQ ")).toMatchObject({ assetClass: "EQ", commandQuery: "" });
  });

  it("`AAPL EQ` prioritizes equity widgets and filters FX/macro-only views", () => {
    const list = codes("AAPL EQ");
    expect(list.length).toBeGreaterThan(10);
    for (const code of list) {
      const spec = COMMANDS.find((c) => c.code === code);
      expect(spec?.scope, code).not.toBe("global");
      expect(spec?.assetClasses, code).toContain("EQ");
    }
    for (const excluded of ["FX", "GLCO", "COT", "HYPE", "WEI", "MECO", "GC"]) {
      expect(list, excluded).not.toContain(excluded);
    }
    // EQ-only widgets come before widgets that apply to every class.
    expect(list.indexOf("FA")).toBeLessThan(list.indexOf("G"));
    expect(list.indexOf("DES")).toBeGreaterThan(-1);
  });

  it("`EURUSD CUR` offers FX and drops equity-only widgets", () => {
    const list = codes("EURUSD CUR ");
    expect(list).toContain("FX");
    expect(list).not.toContain("FA");
    expect(list).not.toContain("ERN");
  });

  it("combines class context with a partial command query", () => {
    expect(codes("AAPL EQ de")[0]).toBe("DES");
    // Tech Lead ruling (SPEC-0005 correction round 3): parser precedence wins, so `BTC PERP `
    // is the committed HYPE alias (parser.test.ts), not class PERP awaiting a command.
    expect(codes("BTC PERP ")).toEqual([]);
  });

  it("global-only commands are hidden once a symbol context exists", () => {
    expect(codes("AAPL mo")).not.toContain("MOST");
  });
});

describe("grammar segment tracking (no catalog completion outside the command segment)", () => {
  it("modifier segment yields no suggestions after the command", () => {
    expect(analyzeInput("AAPL EQ G ").segment).toBe("modifier");
    expect(suggest("AAPL EQ G ")).toEqual([]);
    expect(suggest("AAPL EQ G 5")).toEqual([]);
    expect(suggest("AAPL GIP5 ")).toEqual([]);
    expect(suggest("MOST ")).toEqual([]);
    expect(suggest("BTC PERP HYPE ")).toEqual([]);
  });

  it("still completes the command segment, including class context", () => {
    expect(analyzeInput("AAPL EQ ").segment).toBe("command");
    expect(suggest("AAPL EQ ").length).toBeGreaterThan(0);
    // Tech Lead ruling (correction round 3): `BTC PERP ` is the committed HYPE alias -> modifier segment.
    expect(analyzeInput("BTC PERP ").segment).toBe("modifier");
    expect(suggest("AAPL B3 d").length).toBeGreaterThan(0);
  });

  it("copilot and dot-command text is free-form", () => {
    for (const text of ["?why ", "?why did NVDA ", "/summarize ", ".VOLARB ", ".VOLARB PETR4 ", "?fomc", ".des"]) {
      expect(analyzeInput(text).segment, text).toBe("freeform");
      expect(suggest(text), text).toEqual([]);
    }
  });
});
