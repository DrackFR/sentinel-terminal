// SPEC-0016 §7 M1: pack hygiene over index.ts, studio, help, featured, sqq, apps, shared and demo
// (tests excluded). `src/widgets/**` is exempt from the global static-invariants test, so this pack
// polices itself with the same rules plus the A1 naming and code-font rules.
import { describe, expect, it } from "vitest";

interface Fs {
  readFileSync(p: URL, enc: string): string;
  readdirSync(p: URL, opts: { recursive: boolean }): string[];
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;
const packDir = new URL("../", import.meta.url);

const SCOPED = /^(index\.ts|(studio|help|featured|sqq|apps|shared|demo)\/)/;
const TEXT_EXT = /\.(ts|css|md|json|sqq)$/;

function packFiles(): { rel: string; text: string }[] {
  return fs
    .readdirSync(packDir, { recursive: true })
    .map((rel) => rel.split("\\").join("/"))
    .filter((rel) => SCOPED.test(rel) && !rel.startsWith("__tests__/") && TEXT_EXT.test(rel))
    .map((rel) => ({ rel, text: fs.readFileSync(new URL(rel, packDir), "utf-8") }));
}

function allPackPaths(): string[] {
  return fs.readdirSync(packDir, { recursive: true }).map((rel) => rel.split("\\").join("/"));
}

const strip = (t: string): string => t.replace(/\/\*[\s\S]*?\*\//g, "");
function decls(text: string, prop: string): string[] {
  return [...strip(text).matchAll(new RegExp(`(?<![-\\w])${prop}\\s*:\\s*([^;}]+)`, "g"))].map((m) => (m[1] ?? "").trim());
}

const files = packFiles();
const code = files.filter((f) => f.rel.endsWith(".ts"));
const css = files.filter((f) => f.rel.endsWith(".css"));
const bad = (pred: (f: { rel: string; text: string }) => boolean, set = files): string[] => set.filter(pred).map((f) => f.rel);

describe("SQuant pack hygiene (SPEC-0016 §7 M1)", () => {
  it("scans the pack directories", () => {
    expect(files.some((f) => f.rel === "index.ts")).toBe(true);
    for (const dir of ["studio/", "apps/", "shared/", "demo/", "sqq/", "help/", "featured/"]) expect(files.some((f) => f.rel.startsWith(dir))).toBe(true);
  });

  it("no #hex / rgb( / hsl( colour literals", () => {
    expect(bad((f) => /#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(/.test(f.text))).toEqual([]);
  });

  it("no console.log / debug / info", () => {
    expect(bad((f) => /\bconsole\.(log|debug|info)\s*\(/.test(f.text), code)).toEqual([]);
  });

  it("no fetch(, WebSocket, XMLHttpRequest", () => {
    expect(bad((f) => /\bfetch\s*\(|\bWebSocket\b|XMLHttpRequest/.test(f.text), code)).toEqual([]);
  });

  it("starts no worker and imports no grid engine (A1-r1: Table is the kit DataTable in M1)", () => {
    expect(bad((f) => /\bnew\s+(Shared)?Worker\s*\(|\bSharedWorker\b/.test(f.text), code)).toEqual([]);
    expect(bad((f) => /["']@perspective-dev\/|["']@finos\/perspective/.test(f.text), code)).toEqual([]);
    expect(allPackPaths().filter((p) => /^apps\/workers(\/|$)/.test(p))).toEqual([]);
  });

  it("no http:// or https:// literals", () => {
    expect(bad((f) => /https?:\/\//.test(f.text))).toEqual([]);
  });

  it("no <table or createElement('table')", () => {
    expect(bad((f) => /<table|createElement\(\s*["']table["']\s*\)|\bel\(\s*["']table["']/.test(f.text), code)).toEqual([]);
  });

  it("no innerHTML =, insertAdjacentHTML, outerHTML =, style attributes or cssText", () => {
    expect(bad((f) => /\.innerHTML\s*=|insertAdjacentHTML|outerHTML\s*=|setAttribute\(\s*["']style["']|\.style\.cssText/.test(f.text), code)).toEqual([]);
  });

  it("no clipboard reads (write-only clipboard from a user gesture)", () => {
    expect(bad((f) => /clipboard\.read|clipboard-read|readText\s*\(/.test(f.text), code)).toEqual([]);
  });

  it("every CSS font-family is a UI 2.0 font token or exactly var(--font-code, var(--font-ui))", () => {
    const ok = /^(var\(--font-(display|ui|chip)\)|var\(--font-code, var\(--font-ui\)\))$/;
    expect(bad((f) => decls(f.text, "font-family").some((v) => !ok.test(v)), css)).toEqual([]);
  });

  it("every CSS font-size is a var(--fs-*) (or inherit)", () => {
    expect(bad((f) => decls(f.text, "font-size").some((v) => !/^(var\(--fs-[a-z0-9-]+\)|inherit)$/.test(v)), css)).toEqual([]);
  });

  it("radii are tokens (var(--radius), var(--radius-md), 0 or 50%)", () => {
    expect(bad((f) => decls(f.text, "border-radius").some((v) => !/^(var\(--radius\)|var\(--radius-md\)|0|50%)$/.test(v)), css)).toEqual([]);
  });

  it("no gradients, no !important, box-shadow only var(--glow) or none", () => {
    expect(bad((f) => /gradient\(/.test(strip(f.text)), css)).toEqual([]);
    expect(bad((f) => /!important/.test(strip(f.text)), css)).toEqual([]);
    expect(bad((f) => decls(f.text, "box-shadow").some((v) => !/^(var\(--glow\)|none)$/.test(v)), css)).toEqual([]);
  });

  it("TS sets font sizes and families only through tokens", () => {
    expect(bad((f) => /setProperty\(\s*["']font-(size|family)["']\s*,\s*["'](?!var\()/.test(f.text), code)).toEqual([]);
    expect(bad((f) => /\.font\s*=\s*`(?![^`]*var\(|[^`]*\$\{)/.test(f.text), code)).toEqual([]);
  });

  it("no monospace, code-font vendor or third-party product names in source text, demo data or file names", () => {
    const names = /monospace|jetbrains|jupyter|voil[aà]|marimo|bloomberg|bquant|\bbql\b|tradingview|finos|plotly|bqplot|ipywidgets|ipydatagrid|refinitiv|factset|natural earth/i;
    expect(bad((f) => names.test(f.text))).toEqual([]);
    expect(allPackPaths().filter((p) => names.test(p))).toEqual([]);
  });
});
