// @vitest-environment jsdom
// v2 look (2026-12-10): colour-coded tag chips for the command line and panel title bars.
import { describe, expect, it } from "vitest";
import { commandTags } from "../command-bar/tags";
import { renderTags, tag, tagStrip } from "../ui/Tag";

describe("commandTags", () => {
  it("classifies a full security line as ticker, country, asset class and function", () => {
    expect(commandTags("nvda us eq des")).toEqual([
      { text: "NVDA", kind: "ticker" },
      { text: "US", kind: "country" },
      { text: "EQ", kind: "asset" },
      { text: "DES", kind: "function" },
    ]);
  });

  it("a lone global code is a function; a lone symbol is a ticker", () => {
    expect(commandTags("SET")).toEqual([{ text: "SET", kind: "function" }]);
    expect(commandTags("aapl")).toEqual([{ text: "AAPL", kind: "ticker" }]);
  });

  it("AI and empty lines have no tags; a dot command is a function", () => {
    expect(commandTags("")).toEqual([]);
    expect(commandTags("? what moved")).toEqual([]);
    expect(commandTags(".mom 20")).toEqual([{ text: ".MOM", kind: "function" }]);
  });
});

describe("Tag", () => {
  it("renders one chip per non-empty part with the kind letter class", () => {
    const strip = tagStrip([
      { text: "PETR4", kind: "ticker" },
      { text: "", kind: "country" },
      { text: "EQ", kind: "asset" },
    ]);
    expect([...strip.children].map((c) => c.className)).toEqual(["ui-tag ui-tag--t", "ui-tag ui-tag--a"]);
    renderTags(strip, []);
    expect(strip.hidden).toBe(true);
    expect(tag("DES", "function", "lg").className).toBe("ui-tag ui-tag--f ui-tag--lg");
  });
});
