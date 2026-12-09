// SPEC-0008 §7 "QM runs Perspective on the shared SPEC-0020 M2 engine (A3.2)": zero `new Worker` in pack
// code, and the SPEC-0020 §4.15 pack rules as amended by A6: never init / init_client / init_server /
// worker() / get_worker_url, never the viewer's agentConfig / agentPrompt, never client.on_error, no
// plugin draw() and no getPlugin (A6.1), no style or listener in the Datagrid shadow root and no
// Perspective custom property in pack CSS (A6.2), no fixed viewer (A6.1), and no viewer load / restore /
// flush / resize in QM at all: the M2.1 engine helper `restorePerspectiveViewer` does that work, reached
// only through qm/engine.ts. fs is loaded dynamically so the project does not need Node type declarations.
import { describe, expect, it } from "vitest";

interface Fs {
  readFileSync(p: URL, enc: string): string;
  readdirSync(p: URL, opts: { recursive: boolean }): string[];
  existsSync(p: URL): boolean;
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;
// Resolved from this file's own URL, never from the process working directory.
const packDir = new URL("../", import.meta.url); // apps/desktop/src/widgets/core/

function packFiles(filter: (rel: string) => boolean): { rel: string; text: string }[] {
  return fs
    .readdirSync(packDir, { recursive: true })
    .map((rel) => rel.split("\\").join("/"))
    .filter((rel) => !rel.startsWith("__tests__/") && filter(rel))
    .map((rel) => ({ rel, text: fs.readFileSync(new URL(rel, packDir), "utf8") }));
}

function packCode(): { rel: string; text: string }[] {
  return packFiles((rel) => /\.tsx?$/.test(rel));
}

/** QM's own source (qm/** without qm/lists/**, which is pure and engine-free) and core.css if it exists. */
function qmSources(): { rel: string; text: string }[] {
  return packFiles((rel) => (rel === "core.css" || (rel.startsWith("qm/") && !rel.startsWith("qm/lists/"))) && /\.(tsx?|css)$/.test(rel));
}

describe("QM engine rules (A3.2, SPEC-0020 §4.15 pack rules)", () => {
  it("pack code has zero `new Worker`, no engine start / worker-URL / agent calls and only type imports of @perspective-dev", () => {
    const files = packCode();
    expect(files.length).toBeGreaterThan(10);
    const bad = files
      .filter(({ text }) => /new\s+Worker\b|\binit_client\s*\(|\binit_server\s*\(|\bget_worker_url\b|\bagentConfig\b|\bagentPrompt\b/.test(text) || /import\s+(?!type\b)[^;]*from\s+[\"']@perspective-dev\//.test(text))
      .map((f) => f.rel);
    expect(bad).toEqual([]);
  });

  it("QM takes the engine only from ui/engines/perspective, lazily through qm/engine.ts, and never loads a table", () => {
    const qm = packCode().filter((f) => f.rel.startsWith("qm/"));
    // No static value import: the pack index is imported eagerly by registry/bootstrap.ts, so a static
    // import would load the engine (and its worker URL) wherever the packs are merely listed.
    const valueImports = qm.filter((f) => /^import\s+(?!type\b)[^;]*from\s+["'][^"']*engines\/perspective["']/m.test(f.text)).map((f) => f.rel);
    expect(valueImports).toEqual([]);
    const dynamic = qm.filter((f) => /\bimport\(\s*["'][^"']*engines\/perspective["']\s*\)/.test(f.text)).map((f) => f.rel);
    expect(dynamic).toEqual(["qm/engine.ts"]);
    const users = qm.filter((f) => f.rel !== "qm/engine.ts" && /\bloadPerspectiveEngine\(\)/.test(f.text)).map((f) => f.rel);
    expect(users.sort()).toEqual(["qm/index.ts"]);
    // The A6.1 helper is named only where the engine module is loaded.
    const helper = qm.filter((f) => /\brestorePerspectiveViewer\b/.test(f.text)).map((f) => f.rel);
    expect(helper).toEqual(["qm/engine.ts"]);
    for (const f of qm) {
      expect(f.text, f.rel).not.toMatch(/\.load\(\s*table\b/);
      for (const m of f.text.matchAll(/(?:from\s+|import\(\s*)["']([^"']*engines[^"']*)["']/g)) expect(m[1], f.rel).toBe("../../../ui/engines/perspective");
    }
  });
});

describe("SPEC-0020 A6 rules over qm/** (without qm/lists/**) and core.css", () => {
  const sources = qmSources();

  it("scans the QM sources (core.css is gone: the engine owns the Perspective theme)", () => {
    expect(sources.map((f) => f.rel)).toEqual(expect.arrayContaining(["qm/index.ts", "qm/grid.ts", "qm/grid-columns.ts", "qm/engine.ts", "qm/qm.css"]));
    expect(fs.existsSync(new URL("core.css", packDir))).toBe(false);
  });

  const BANNED: readonly [string, RegExp][] = [
    ["a plugin draw()", /\.draw\(/],
    ["getPlugin()", /getPlugin\(/],
    ["a regular-table style listener", /addStyleListener/],
    ["shadow-root access", /shadowRoot/],
    ["a fixed position", /position\s*:\s*fixed/],
    ["a Perspective custom property declaration", /--psp[\w-]*\s*:/],
    ["a Perspective custom property write", /setProperty\(\s*["'`]--psp/],
    ["the viewer's agent API", /\bagentConfig\b|\bagentPrompt\b/],
    ["client.on_error", /\bon_error\b/],
    ["a Worker", /new\s+Worker\b/],
    ["adoptedStyleSheets", /adoptedStyleSheets/],
    ["setAutoPause / setAutoSize", /setAutoPause|setAutoSize/],
  ];
  for (const [what, re] of BANNED) {
    it(`no ${what}`, () => {
      expect(sources.filter((f) => re.test(f.text)).map((f) => f.rel)).toEqual([]);
    });
  }

  it("no viewer load / restore / flush / resize / draw, no getPlugin and no #89 shim marker in any QM file (M2.1)", () => {
    // `store.load(name)` is the qm.lists store (qm/lists/doc.ts), not a viewer: it is the one `.load(` allowed.
    const banned: readonly [string, RegExp][] = [
      [".load(", /(?<!\bstore)\.load\(/],
      [".restore(", /\.restore\(/],
      [".flush(", /\.flush\(/],
      [".resize(", /\.resize\(/],
      [".draw(", /\.draw\(/],
      ["getPlugin(", /getPlugin\(/],
      ["the #89 shim marker", /\/\/ #89/],
    ];
    for (const [what, re] of banned) expect(sources.filter((f) => re.test(f.text)).map((f) => f.rel), what).toEqual([]);
    const loads = sources.flatMap((f) => [...f.text.matchAll(/(\w+)\.load\(/g)].map((m) => m[1]));
    expect(new Set(loads)).toEqual(new Set(["store"]));
  });

  it("the pre-M2.1 shim qm/perspective-89.ts is gone", () => {
    expect(fs.existsSync(new URL("qm/perspective-89.ts", packDir))).toBe(false);
  });
});
