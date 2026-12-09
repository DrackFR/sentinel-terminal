// SPEC-0016 §4.10: the SQQ syntax mode (SPEC-0015 §4.6.1 lexing rules) — token classes, a lossless
// DOM-free splitter for static previews, and colour parity between the editor style and sqq.css.
import { describe, expect, it } from "vitest";
import { SQQ_TOKEN_STYLE, type SqqTokenType, highlightSqq, tokenizeSqq } from "../sqq/language";

interface Fs {
  readFileSync(p: URL, enc: string): string;
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;

const types = (text: string): [string, SqqTokenType][] => tokenizeSqq(text).map((t) => [t.text, t.type]);

describe("SQQ syntax mode", () => {
  it("classifies stages, keywords, names, fields, functions and accessors", () => {
    expect(types('universe members("IDX:DEMO50") | group by s = ref.sector | select z = xs.zscore(qual.roe, by = ref.sector), k = px.close.known_at')).toEqual([
      ["universe", "stage"],
      ["members", "function"],
      ["(", "punct"],
      ['"IDX:DEMO50"', "string"],
      [")", "punct"],
      ["|", "pipe"],
      ["group", "stage"],
      ["by", "stage"],
      ["s", "def"],
      ["=", "operator"],
      ["ref.sector", "field"],
      ["|", "pipe"],
      ["select", "stage"],
      ["z", "def"],
      ["=", "operator"],
      ["xs.zscore", "function"],
      ["(", "punct"],
      ["qual.roe", "field"],
      [",", "punct"],
      ["by", "param"],
      ["=", "operator"],
      ["ref.sector", "field"],
      [")", "punct"],
      [",", "punct"],
      ["k", "def"],
      ["=", "operator"],
      ["px.close", "field"],
      [".known_at", "meta"],
    ]);
  });

  it("lexes numbers with magnitudes, durations, fiscal literals, dates, timestamps and enums", () => {
    expect(types("1bn 5m 5M 20B 0.05 1e9 2024Q3 FY2024 2024-12-31 2024-12-31T21:00:00Z FQ LTM -1Y..0D")).toEqual([
      ["1bn", "number"],
      ["5m", "number"],
      ["5M", "duration"],
      ["20B", "duration"],
      ["0.05", "number"],
      ["1e9", "number"],
      ["2024Q3", "fiscal"],
      ["FY2024", "fiscal"],
      ["2024-12-31", "date"],
      ["2024-12-31T21:00:00Z", "date"],
      ["FQ", "enum"],
      ["LTM", "enum"],
      ["-", "operator"],
      ["1Y", "duration"],
      ["..", "operator"],
      ["0D", "duration"],
    ]);
  });

  it("flags reserved wall-clock words and bad numeric suffixes", () => {
    expect(types("as_of now")).toEqual([
      ["as_of", "stage"],
      ["now", "invalid"],
    ]);
    expect(types("5x")).toEqual([["5x", "invalid"]]);
    expect(types("fa.eps_diluted(period = FY).vintage_id")).toContainEqual([".vintage_id", "meta"]);
    expect(types("x > 1 and not y in (1, 2) | dates -1M..0D fill prev | as_of 2026-12-07T21:00:00Z pit rolling adjust raw").filter(([, t]) => t === "keyword").map(([w]) => w)).toEqual(["and", "not", "in", "fill", "prev", "pit", "rolling", "adjust"]);
  });

  it("highlightSqq is lossless and DOM-free", () => {
    const q = 'universe screen(members("IDX:DEMO50"), mkt.market_cap > 1bn)\n| select close = px.close(fill = prev),\n         eps = fa.eps_diluted(period = FQ, offset = -8..0)\n| as_of 2026-12-07T21:00:00Z adjust total_return';
    const toks = highlightSqq(q);
    expect(toks.map((t) => t.text).join("")).toBe(q);
    expect(toks.filter((t) => t.cls === "sqq-tok sqq-tok--stage").map((t) => t.text)).toEqual(["universe", "select", "as_of"]);
    expect(toks.every((t) => t.cls === "" || /^sqq-tok sqq-tok--[a-z]+$/.test(t.cls))).toBe(true);
    expect(highlightSqq('"unterminated').map((t) => t.cls)).toEqual(["sqq-tok sqq-tok--string"]);
  });

  it("editor colours and sqq.css token rules come from the same table (CSS variables only)", () => {
    const css = fs.readFileSync(new URL("../sqq/sqq.css", import.meta.url), "utf-8");
    for (const [type, style] of Object.entries(SQQ_TOKEN_STYLE)) {
      expect(style.color).toMatch(/^var\(--[a-z0-9-]+\)$/);
      const rule = new RegExp(`\\.sqq-tok--${type} \\{ color: ${style.color.replace(/[()]/g, "\\$&")};${style.fontWeight !== undefined ? ` font-weight: ${style.fontWeight};` : ""} \\}`);
      expect(css, type).toMatch(rule);
    }
  });
});
