import { describe, expect, it } from "vitest";
import { parseCommandInput, MAX_INPUT_LEN } from "../command-bar/parser";

function ok(input: string) {
  const r = parseCommandInput(input);
  if (!r.ok) {
    throw new Error(`${input} -> ${r.error}`);
  }
  return r.value;
}

describe("grammar: <SYMBOL> [EXCHANGE] [ASSET_CLASS] <COMMAND> [MODIFIER]", () => {
  it("parses symbol + exchange + class + command", () => {
    expect(ok("SMFT3 B3 EQ DES")).toMatchObject({ kind: "security", symbol: "SMFT3", exchange: "B3", assetClass: "EQ", command: { code: "DES" } });
  });

  it("parses symbol + command + modifier", () => {
    const v = ok("NVDA G 5Y");
    expect(v).toMatchObject({ kind: "security", symbol: "NVDA", modifier: "5Y", command: { code: "G" } });
    expect("exchange" in v).toBe(false);
  });

  it("parses class without exchange, and a full line", () => {
    expect(ok("BTC PERP HYPE")).toMatchObject({ assetClass: "PERP", command: { code: "HYPE" } });
    expect(ok("US10Y BND GC")).toMatchObject({ assetClass: "BND", command: { code: "GC" } });
    expect(ok("AAPL US EQ G 5y")).toMatchObject({ exchange: "US", assetClass: "EQ", modifier: "5Y" });
  });

  it("is case and whitespace tolerant; supports dotted symbols", () => {
    expect(ok("  smft3   b3  eq  des  ")).toMatchObject({ symbol: "SMFT3", exchange: "B3", assetClass: "EQ" });
    expect(ok("BRK.B DES")).toMatchObject({ symbol: "BRK.B" });
  });

  it("resolves aliases; PERP alone is the HYPE alias", () => {
    expect(ok("PETR4 B3 OWN")).toMatchObject({ command: { code: "HDS" } });
    expect(ok("BTC PERP")).toMatchObject({ command: { code: "HYPE" } });
  });

  it("parses global commands, aliases and modifiers", () => {
    for (const code of ["MOST", "WEI", "TOP", "MECO", "POLY", "KALSHI", "HELP", "ENT"]) {
      expect(ok(code)).toEqual({ kind: "global", invokedCode: code, command: expect.objectContaining({ code }) });
      expect(ok(code.toLowerCase())).toMatchObject({ kind: "global" });
    }
    expect(ok("ECO")).toMatchObject({ command: { code: "MECO" } });
    expect(ok("MOST us")).toMatchObject({ modifier: "US" });
  });

  it("parses .CMD dot-commands", () => {
    expect(ok(".VOLARB")).toEqual({ kind: "dot", name: "VOLARB", args: [] });
    expect(ok(".smft_kpi PETR4 2024")).toEqual({ kind: "dot", name: "SMFT_KPI", args: ["PETR4", "2024"] });
  });

  it("parses ? and / AI copilot prefixes", () => {
    expect(ok("?why did NVDA gap up")).toEqual({ kind: "copilot", prefix: "?", query: "why did NVDA gap up" });
    expect(ok("/summarize PETR4")).toEqual({ kind: "copilot", prefix: "/", query: "summarize PETR4" });
  });

  it("preserves the typed alias in invokedCode while command stays canonical", () => {
    expect(ok("AAPL GIP5")).toMatchObject({ command: { code: "GIP" }, invokedCode: "GIP5" });
    expect(ok("AAPL GIP")).toMatchObject({ command: { code: "GIP" }, invokedCode: "GIP" });
    expect(ok("AAPL DIV")).toMatchObject({ command: { code: "DVD" }, invokedCode: "DIV" });
    expect(ok("aapl dvd")).toMatchObject({ command: { code: "DVD" }, invokedCode: "DVD" });
    expect(ok("eco")).toMatchObject({ command: { code: "MECO" }, invokedCode: "ECO" });
  });

  it("matches the Rust parser: 512-byte UTF-8 cap, ASCII tokenization, ASCII upper-casing", () => {
    // 200 x 3-byte chars = 600 bytes but only 200 UTF-16 units: the byte cap must apply.
    const r = parseCommandInput(`?${"\u20ac".repeat(200)}`);
    expect(r).toMatchObject({ ok: false, code: "too_long" });
    expect(parseCommandInput(`?${"\u20ac".repeat(100)}`).ok).toBe(true); // 301 bytes
    expect(parseCommandInput(`?${"a".repeat(MAX_INPUT_LEN - 1)}`).ok).toBe(true);
    expect(parseCommandInput(`?${"a".repeat(MAX_INPUT_LEN)}`)).toMatchObject({ ok: false, code: "too_long" });
    // NBSP is not an ASCII separator: one invalid token, not two.
    expect(parseCommandInput("AAPL\u00a0DES")).toMatchObject({ ok: false, code: "invalid_symbol" });
    // Unicode case folding must not turn a long s into S.
    expect(parseCommandInput("AAPL DE\u017f")).toMatchObject({ ok: false });
    // Modifiers are ASCII-upper-cased only (sharp s stays).
    expect(ok("AAPL G stra\u00dfe")).toMatchObject({ modifier: "STRA\u00dfE" });
    expect(ok(".vol \u00e9x")).toMatchObject({ args: ["\u00e9x"] });
  });

  it("returns content-free error codes", () => {
    expect(parseCommandInput("AAPL tok_sk-AAAAAAAAAAAA DES")).toMatchObject({ ok: false, code: "unrecognized_token" });
    expect(parseCommandInput("DES")).toMatchObject({ ok: false, code: "requires_symbol" });
    expect(parseCommandInput("")).toMatchObject({ ok: false, code: "empty" });
  });

  it("rejects malformed input (same cases as the Rust parser)", () => {
    for (const bad of [
      "", "   ", "?", "/", "?   ", ".", ". VOLARB", ".BAD-NAME", "DES", "AAPL", "AAPL FOO!", "AAPL B3 EQ", "AAPL EQ",
      "AAPL DES 1Y 2Y", "AAPL HELP", "$$$ DES", "BTC EQ HYPE", "AAPL WEI", "HELP 1 2", "A".repeat(MAX_INPUT_LEN + 1), "A B C D E F G H I",
    ]) {
      expect(parseCommandInput(bad).ok, JSON.stringify(bad)).toBe(false);
    }
  });
});
