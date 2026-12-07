// Static checks mirroring the SPEC-0005 gate (tokens, telemetry, networking, tables).
// fs is loaded dynamically so the project does not need Node type declarations.
import { describe, expect, it } from "vitest";

interface Fs {
  readFileSync(p: URL, enc: string): string;
  readdirSync(p: URL, opts: { recursive: boolean }): string[];
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;
const srcDir = new URL("../", import.meta.url);

function sourceFiles(): { rel: string; text: string }[] {
  return fs
    .readdirSync(srcDir, { recursive: true })
    .map((rel) => rel.split("\\").join("/"))
    .filter((rel) => /\.(ts|tsx|svelte|css)$/.test(rel))
    .map((rel) => ({ rel, text: fs.readFileSync(new URL(rel, srcDir), "utf-8") }));
}

const prod = () => sourceFiles().filter((f) => !f.rel.startsWith("__tests__/"));

describe("design tokens", () => {
  const tokens = fs.readFileSync(new URL("styles/tokens.css", srcDir), "utf-8");

  it.each([
    ["--bg-canvas", "#000000"], ["--bg-panel", "#07080A"], ["--bg-header", "#0E1116"], ["--bg-elevated", "#161B22"],
    ["--border-default", "#1F242D"], ["--border-focus", "#384152"], ["--border-active-indicator", "#C0C8D2"],
    ["--text-primary", "#E6EAF0"], ["--text-secondary", "#9AA4B2"], ["--text-muted", "#5C6675"],
    ["--semantic-up", "#18C97E"], ["--semantic-down", "#F2484B"], ["--semantic-warn", "#F5A524"], ["--semantic-ai", "#4CC9F0"],
  ])("%s = %s", (name, value) => {
    expect(tokens).toMatch(new RegExp(`${name}:\\s*${value};`, "i"));
  });

  it("defines typography tokens and tabular-nums", () => {
    for (const name of ["--font-ui", "--font-mono", "--text-size-ui", "--text-size-data", "--line-height-data"]) {
      expect(tokens).toContain(`${name}:`);
    }
    expect(tokens).toContain("--line-height-data: 1.25");
    expect(tokens).toContain("font-variant-numeric: tabular-nums");
  });
});

describe("hygiene (src/**)", () => {
  it("no hex / rgb / hsl color literals outside tokens.css", () => {
    const bad = prod().filter((f) => f.rel !== "styles/tokens.css" && /#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(/.test(f.text));
    expect(bad.map((f) => f.rel)).toEqual([]);
  });

  it("no console.log / debug / info", () => {
    const bad = prod().filter((f) => /\bconsole\.(log|debug|info)\s*\(/.test(f.text));
    expect(bad.map((f) => f.rel)).toEqual([]);
  });

  it("no direct networking", () => {
    const bad = prod().filter((f) => /\bfetch\s*\(|\bWebSocket\b|XMLHttpRequest/.test(f.text));
    expect(bad.map((f) => f.rel)).toEqual([]);
  });

  it("no <table> data grids and no reserved-path files", () => {
    expect(prod().filter((f) => /<table|createElement\(["']table["']\)/.test(f.text)).map((f) => f.rel)).toEqual([]);
    expect(sourceFiles().filter((f) => /^(ipc|widgets)\//.test(f.rel))).toEqual([]);
  });

  it("no external CDN references and no shadows or gradients in styles", () => {
    const css = prod().filter((f) => f.rel.endsWith(".css"));
    expect(css.filter((f) => /box-shadow|gradient\(/.test(f.text.replace(/\/\*[\s\S]*?\*\//g, ""))).map((f) => f.rel)).toEqual([]);
    expect(prod().filter((f) => /https?:\/\//.test(f.text)).map((f) => f.rel)).toEqual([]);
  });
});
