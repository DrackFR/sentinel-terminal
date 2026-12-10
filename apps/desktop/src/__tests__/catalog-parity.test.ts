import { describe, expect, it } from "vitest";
import { ASSET_CLASSES, COMMANDS, DOMAINS, commandsInDomain, resolveCommand } from "../command-bar/catalog";

const rustSources = import.meta.glob<string>("../../../../crates/sentinel-core/src/commands.rs", {
  query: "?raw",
  import: "default",
  eager: true,
});
const rust = Object.values(rustSources)[0] ?? "";

describe("219-command catalog", () => {
  it("has 219 unique canonical codes", () => {
    expect(COMMANDS).toHaveLength(219);
    expect(new Set(COMMANDS.map((c) => c.code)).size).toBe(219);
  });

  it("splits 23/44/34/50/29/20/19 across the 7 domains in canonical order", () => {
    expect(DOMAINS).toHaveLength(7);
    expect(DOMAINS.map((_, i) => commandsInDomain(i).length)).toEqual([23, 44, 34, 50, 29, 20, 19]);
  });

  it("supports the 12 typed asset classes", () => {
    expect([...ASSET_CLASSES]).toEqual(["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "CC", "PERP", "OPT", "PM", "MAC"]);
  });

  it("documents the 13 aliases", () => {
    const aliases = COMMANDS.flatMap((c) => c.aliases);
    expect(aliases.sort()).toEqual(
      ["OWN", "DIV", "GIP5", "MOV", "HMAP", "ECO", "VOMON", "FXIP", "FXG", "CO", "PERP", "CALL", "PRTU"].sort(),
    );
    expect(resolveCommand("own")?.code).toBe("HDS");
    expect(resolveCommand("PRTU")?.code).toBe("PORT");
  });

  it("every command has a title and semantic keywords", () => {
    for (const c of COMMANDS) {
      expect(c.title.length, c.code).toBeGreaterThan(0);
      expect(c.keywords.length, c.code).toBeGreaterThan(0);
    }
  });
});

describe("parity with crates/sentinel-core/src/commands.rs", () => {
  const classSets = new Map<string, string[]>();
  const re = /const (\w+): &\[AssetClass\] = &\[([^\]]*)\];/g;
  for (const m of rust.matchAll(re)) {
    classSets.set(
      m[1] as string,
      [...(m[2] as string).matchAll(/AssetClass::(\w+)/g)].map((x) => (x[1] as string).toUpperCase()),
    );
  }
  classSets.set("NO_CLASSES", []);
  classSets.set("ANY", [...ASSET_CLASSES]);

  const entries = [...rust.matchAll(/entry\("(\w+)", &\[([^\]]*)\], (\w+), CommandScope::(\w+), (\w+)\)/g)];

  it("parsed the Rust source", () => {
    expect(entries).toHaveLength(219);
  });

  it("matches codes, aliases, domains, scopes and asset classes, in order", () => {
    const abbrev = ["CN", "EQ", "CH", "MS", "DX", "NE", "SQ"];
    entries.forEach((m, i) => {
      const ts = COMMANDS[i];
      expect(ts?.code).toBe(m[1]);
      const aliases = [...(m[2] as string).matchAll(/"(\w+)"/g)].map((x) => x[1]);
      expect([...(ts?.aliases ?? [])]).toEqual(aliases);
      expect(abbrev[ts?.domainIndex ?? -1]).toBe(m[3]);
      expect(ts?.scope).toBe((m[4] as string).toLowerCase());
      expect([...(ts?.assetClasses ?? [])].sort(), m[1]).toEqual([...(classSets.get(m[5] as string) ?? ["?"])].sort());
    });
  });
});
