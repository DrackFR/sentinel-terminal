// SPEC-0008 §7 "Chart core": no module outside chart/core/** and __tests__/** imports core/join
// (the field joins have no v1 consumer, Q8). fs is loaded dynamically so the project does not need
// Node type declarations.
import { describe, expect, it } from "vitest";

interface Fs {
  readFileSync(p: URL, enc: string): string;
  readdirSync(p: URL, opts: { recursive: boolean }): string[];
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;
const packDir = new URL("../", import.meta.url); // apps/desktop/src/widgets/core/

const JOIN = "chart/core/join";
const IMPORT_RE = /(?:\bfrom|\bimport)\s*\(?\s*["']([^"']+)["']/g;

/** Resolves a relative specifier of `fromRel` (pack-relative, posix) to a pack-relative path, or null when it leaves the pack. */
function resolveInPack(fromRel: string, spec: string): string | null {
  if (!spec.startsWith(".")) return null;
  const parts = fromRel.split("/").slice(0, -1);
  for (const seg of spec.split("/")) {
    if (seg === "" || seg === ".") continue;
    if (seg === "..") {
      if (parts.length === 0) return null;
      parts.pop();
    } else parts.push(seg);
  }
  return parts.join("/").replace(/\.(ts|tsx|js|mjs)$/, "").replace(/\/index$/, "");
}

function packTsFiles(): string[] {
  return fs
    .readdirSync(packDir, { recursive: true })
    .map((rel) => rel.split("\\").join("/"))
    .filter((rel) => /\.tsx?$/.test(rel));
}

function importsJoin(rel: string, text: string): boolean {
  for (const m of text.matchAll(IMPORT_RE)) {
    const spec = m[1] ?? "";
    if (resolveInPack(rel, spec) === JOIN) return true;
  }
  return false;
}

describe("core/join has no consumer outside chart/core/** and __tests__/** (§4.4.1, Q8)", () => {
  it("the resolver recognises the import forms it must catch", () => {
    expect(importsJoin("des/x.ts", 'import { joinAsOf } from "../chart/core/join";')).toBe(true);
    expect(importsJoin("chart/widget.ts", "export * from './core/join.ts';")).toBe(true);
    // (specifiers in these literals also resolve inside the pack from __tests__/, for the §6 import-boundary scan)
    expect(importsJoin("qm/b.ts", 'const m = await import("../chart/core/join");')).toBe(true);
    expect(importsJoin("chart/core/x.ts", 'import { joinFlow } from "./join";')).toBe(true);
    expect(importsJoin("des/x.ts", 'import { a } from "../chart/core/joiner";')).toBe(false);
    expect(importsJoin("des/x.ts", 'import type { Bars } from "../chart/core/types";')).toBe(false);
  });

  it("scans every .ts under widgets/core", () => {
    const files = packTsFiles();
    expect(files).toContain(`${JOIN}.ts`);
    const offenders = files
      .filter((rel) => !rel.startsWith("chart/core/") && !rel.startsWith("__tests__/"))
      .filter((rel) => importsJoin(rel, fs.readFileSync(new URL(rel, packDir), "utf-8")));
    expect(offenders).toEqual([]);
  });
});
