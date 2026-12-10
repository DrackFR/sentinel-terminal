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

// Files owned by this Spec. src/ipc/** (SPEC-0006) and src/widgets/** (SPEC-0008) may
// legitimately exist later and are policed by their own specs, so they are excluded here.
const foreign = (rel: string): boolean => /^(ipc|widgets)\//.test(rel);
const prod = () => sourceFiles().filter((f) => !f.rel.startsWith("__tests__/") && !foreign(f.rel));

describe("design tokens (UI 2.0, v2 look 2026-12-10)", () => {
  const tokens = fs.readFileSync(new URL("styles/tokens.css", srcDir), "utf-8");

  it.each([
    ["--bg", "#000000"], ["--surface", "#121212"], ["--surface-2", "#1c1c1c"], ["--line", "#262626"],
    ["--text-strong", "#ffffff"], ["--text", "#e8e8e8"], ["--text-muted", "#8f8f8f"], ["--select", "#2f6fe0"],
    ["--up", "#55b98a"], ["--down", "#ee5c63"], ["--warn", "#f2a541"], ["--highlight", "#c4502b"],
    ["--tag-t-bg", "#1d1d1d"], ["--tag-c-bg", "#10281b"], ["--tag-a-bg", "#101e37"], ["--tag-f-bg", "#2e1e07"],
  ])("%s = %s", (name, value) => {
    expect(tokens).toMatch(new RegExp(`${name}:\\s*${value};`, "i"));
  });

  it("defines the typography tokens, the six font roles over the bundled mono stack, and tabular figures", () => {
    for (const name of ["--font-display", "--font-ui", "--font-chip", "--fs-micro", "--fs-label", "--fs-data", "--fs-title", "--row-h"]) {
      expect(tokens).toContain(`${name}:`);
    }
    for (const role of ["body", "head", "num", "cmd", "fixed", "prose"]) {
      expect(tokens).toContain(`--font-${role}: ;`);
      expect(tokens).toContain(`--stack-${role}: var(--font-${role})`);
    }
    expect(tokens).toContain('--stack-base: "JetBrains Mono"');
    expect(tokens).toContain("--numeric: tabular-nums;");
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
    // SPEC-0020 A3.1: only the two same-origin wasm fetches of the shared engine are exempt, as in DOM_HYGIENE_OK.
    const text = (f: { rel: string; text: string }): string =>
      f.rel === "ui/engines/perspective.ts" ? f.text.replace(/\bfetch\((?:VIEWER|SERVER)_WASM_URL\)/g, "") : f.text;
    const bad = prod().filter((f) => /\bfetch\s*\(|\bWebSocket\b|XMLHttpRequest/.test(text(f)));
    expect(bad.map((f) => f.rel)).toEqual([]);
  });

  it("no <table> data grids", () => {
    expect(prod().filter((f) => /<table|createElement\(["']table["']\)/.test(f.text)).map((f) => f.rel)).toEqual([]);
  });

  it("shell, command-bar, registry and main reach ipc/widgets only through bootstrap globs", () => {
    const importsForeign = /(?:from\s+|import\s*\(\s*|import\s+)["'][^"']*\/(?:ipc|widgets)(?:\/[^"']*)?["']/;
    const bad = prod().filter((f) => f.rel !== "registry/bootstrap.ts" && importsForeign.test(f.text));
    expect(bad.map((f) => f.rel)).toEqual([]);
    const bootstrap = prod().find((f) => f.rel === "registry/bootstrap.ts")?.text ?? "";
    expect(bootstrap).toContain("import.meta.glob(\"../ipc/index.ts\", { eager: true })");
    expect(bootstrap).toContain("import.meta.glob(\"../widgets/index.ts\", { eager: true })");
    expect(bootstrap).not.toMatch(/^import .*["']\.\.\/(ipc|widgets)/m);
  });

  it("no external CDN references and no gradients in styles; box-shadow only var(--glow) or none (rules 5, 6, 8)", () => {
    const css = prod().filter((f) => f.rel.endsWith(".css"));
    const shadow = (text: string): boolean =>
      [...stripComments(text).matchAll(/box-shadow\s*:\s*([^;}]+)/g)].some((m) => !/^(var\(--glow\)|none)$/.test((m[1] ?? "").trim()));
    expect(css.filter((f) => shadow(f.text)).map((f) => f.rel)).toEqual([]);
    expect(css.filter((f) => /gradient\(/.test(stripComments(f.text))).map((f) => f.rel)).toEqual([]);
    expect(prod().filter((f) => /https?:\/\//.test(f.text)).map((f) => f.rel)).toEqual([]);
  });
});

// SPEC-0020 §4.1 static style rules (CSS checked with comments stripped; tokens.css exempt from 1-3).
function stripComments(text: string): string {
  return text.replace(/\/\*[\s\S]*?\*\//g, "");
}
function declValues(text: string, prop: string): string[] {
  return [...stripComments(text).matchAll(new RegExp(`(?<![-\\w])${prop}\\s*:\\s*([^;}]+)`, "g"))].map((m) => (m[1] ?? "").trim());
}

describe("UI 2.0 static style rules (SPEC-0020 §4.1)", () => {
  const css = () => prod().filter((f) => f.rel.endsWith(".css") && f.rel !== "styles/tokens.css");

  it("rule 2: every font-family is a font token or a role stack; face names only in tokens.css and the font modules", () => {
    const bad = css().filter((f) =>
      declValues(f.text, "font-family").some((v) => !/^var\(--(font-(display|ui|chip)|stack-(body|head|num|cmd|fixed|prose))\)$/.test(v)),
    );
    expect(bad.map((f) => f.rel)).toEqual([]);
    // SPEC-0020 A6.3: only the exact mapping of the viewer's --psp-interface-monospace--font-family to var(--font-ui)
    // in ui/engines/perspective.{css,ts} is removed before matching, exactly as in NO_MONOSPACE_OK (§6).
    const exempt: Readonly<Record<string, RegExp>> = {
      "ui/engines/perspective.css": /--psp-interface-monospace--font-family:\s*var\(--font-ui\)/g,
      "ui/engines/perspective.ts": /"--psp-interface-monospace--font-family":\s*"var\(--font-ui\)"/g,
    };
    const text = (f: { rel: string; text: string }): string => {
      const body = f.rel === "styles/tokens.css" ? stripComments(f.text) : f.text;
      const ok = exempt[f.rel];
      return ok === undefined ? body : body.replace(ok, "");
    };
    // v2 (2026-12-10): the bundled mono face is the default; it is named only by the tokens, the font registration
    // and the FONTS availability probe (generic families).
    const faceOk = new Set(["styles/tokens.css", "styles/fonts.ts", "appearance/fonts.ts"]);
    expect(prod().filter((f) => !faceOk.has(f.rel) && /monospace|JetBrains|--font-mono/.test(text(f))).map((f) => f.rel)).toEqual([]);
  });

  it("rule 3: every font-size is a var(--fs-*) or inherit", () => {
    const bad = css().filter((f) => declValues(f.text, "font-size").some((v) => !/^(var\(--fs-[a-z0-9-]+\)|inherit)$/.test(v)));
    expect(bad.map((f) => f.rel)).toEqual([]);
  });

  it("rule 4: border-radius is var(--radius), var(--radius-md), 0 or 50%", () => {
    const all = prod().filter((f) => f.rel.endsWith(".css"));
    const bad = all.filter((f) => declValues(f.text, "border-radius").some((v) => !/^(var\(--radius\)|var\(--radius-md\)|0|50%)$/.test(v)));
    expect(bad.map((f) => f.rel)).toEqual([]);
  });

  it("rule 7: no !important", () => {
    const all = prod().filter((f) => f.rel.endsWith(".css"));
    expect(all.filter((f) => /!important/.test(stripComments(f.text))).map((f) => f.rel)).toEqual([]);
  });

  it("rule 9: TS never writes HTML strings or style attributes (CSSOM setProperty only)", () => {
    const ts = prod().filter((f) => f.rel.endsWith(".ts"));
    const bad = ts.filter((f) => /\.innerHTML\s*=|insertAdjacentHTML|outerHTML\s*=|setAttribute\(\s*["']style|\.style\.cssText/.test(f.text));
    expect(bad.map((f) => f.rel)).toEqual([]);
  });
});
