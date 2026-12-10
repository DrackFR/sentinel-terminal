// SPEC-0020 §4.1: token parity with docs/design/ui-2.0/tokens.css and self-hosted font registration.
import { afterEach, describe, expect, it, vi } from "vitest";
import { FONT_BLOCK_MS, FONT_FACES, FONT_FAMILIES, registerFonts } from "../styles/fonts";
import { clearLogs, recentLogs } from "../telemetry/logger";

interface Fs {
  readFileSync(p: URL, enc: string): string;
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;
const srcDir = new URL("../", import.meta.url);
const repoRoot = new URL("../../../../", import.meta.url);
const read = (u: URL): string => fs.readFileSync(u, "utf-8");

/** `:root {` to EOF, comments stripped, whitespace collapsed. */
function normalized(css: string): string {
  const from = css.indexOf(":root {");
  expect(from).toBeGreaterThanOrEqual(0);
  return css
    .slice(from)
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/\s+/g, " ")
    .trim();
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe("tokens.css parity", () => {
  const app = read(new URL("styles/tokens.css", srcDir));
  const design = read(new URL("docs/design/ui-2.0/tokens.css", repoRoot));

  it("the app copy is byte-identical to docs/design from :root to EOF (comments and whitespace normalized)", () => {
    expect(normalized(app)).toBe(normalized(design));
  });

  it("the app copy drops the @font-face lines and carries the neutral header", () => {
    expect(app.startsWith("/* Sentinel UI 2.0 tokens. Source of truth: docs/design/ui-2.0/tokens.css (parity-tested). */")).toBe(true);
    expect(app.replace(/\/\*[\s\S]*?\*\//g, "")).not.toContain("@font-face");
    expect(design).toContain("@font-face");
  });

  it("index.html loads tokens.css first", () => {
    const html = read(new URL("../index.html", srcDir));
    const links = [...html.matchAll(/<link[^>]+href="([^"]+)"/g)].map((m) => m[1]);
    expect(links[0]).toBe("/src/styles/tokens.css");
  });
});

describe("registerFonts", () => {
  class StubFace {
    static made: StubFace[] = [];
    constructor(
      readonly family: string,
      readonly source: string,
      readonly descriptors: FontFaceDescriptors,
    ) {
      StubFace.made.push(this);
    }
    load(): Promise<this> {
      return Promise.resolve(this);
    }
  }

  function stubDoc(): { doc: Document; added: StubFace[] } {
    const added: StubFace[] = [];
    const doc = { fonts: { add: (f: StubFace) => added.push(f) } } as unknown as Document;
    return { doc, added };
  }

  it("adds exactly 8 faces named JetBrains Mono, Inter, Inter Tight and Unbounded from the eight package files", async () => {
    StubFace.made = [];
    vi.stubGlobal("FontFace", StubFace);
    const { doc, added } = stubDoc();
    await registerFonts(doc);
    expect(added).toHaveLength(8);
    expect(new Set(added.map((f) => f.family))).toEqual(new Set(FONT_FAMILIES));
    expect(added.map((f) => f.family)).toEqual([
      "JetBrains Mono", "JetBrains Mono", "Inter", "Inter", "Inter Tight", "Inter Tight", "Unbounded", "Unbounded",
    ]);
    const files = [
      "jetbrains-mono-latin-wght-normal.woff2",
      "jetbrains-mono-latin-ext-wght-normal.woff2",
      "inter-latin-wght-normal.woff2",
      "inter-latin-ext-wght-normal.woff2",
      "inter-tight-latin-wght-normal.woff2",
      "inter-tight-latin-ext-wght-normal.woff2",
      "unbounded-latin-wght-normal.woff2",
      "unbounded-latin-ext-wght-normal.woff2",
    ];
    added.forEach((f, i) => {
      expect(f.source).toContain(files[i]);
      expect(f.source).toContain('format("woff2")');
      expect(f.descriptors.display).toBe("block");
      expect(f.descriptors.weight).toBe(f.family === "Unbounded" ? "200 900" : f.family === "JetBrains Mono" ? "100 800" : "100 900");
      expect(f.descriptors.unicodeRange).toMatch(/^U\+/);
    });
    for (const face of FONT_FACES) {
      expect(face.url.length).toBeGreaterThan(0);
      expect(face.url).not.toMatch(/^https?:/);
    }
  });

  it("each font package declares the OFL-1.1 license", () => {
    for (const pkg of ["jetbrains-mono", "inter", "inter-tight", "unbounded"]) {
      const json = JSON.parse(read(new URL(`apps/desktop/node_modules/@fontsource-variable/${pkg}/package.json`, repoRoot))) as {
        license: string;
      };
      expect(json.license, pkg).toBe("OFL-1.1");
    }
  });

  it("resolves within FONT_BLOCK_MS when a face never loads, and never rejects", async () => {
    vi.useFakeTimers();
    class SlowFace extends StubFace {
      override load(): Promise<this> {
        return new Promise<this>(() => undefined);
      }
    }
    vi.stubGlobal("FontFace", SlowFace);
    const { doc } = stubDoc();
    let done = false;
    const p = registerFonts(doc).then(() => {
      done = true;
    });
    await vi.advanceTimersByTimeAsync(FONT_BLOCK_MS - 1);
    expect(done).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    await p;
    expect(done).toBe(true);
  });

  it("a failing face is reported with the family only and the promise still resolves", async () => {
    clearLogs();
    class BadFace extends StubFace {
      override load(): Promise<this> {
        return Promise.reject(new Error("decode failed /secret/path"));
      }
    }
    vi.stubGlobal("FontFace", BadFace);
    await expect(registerFonts(stubDoc().doc)).resolves.toBeUndefined();
    const fontLogs = recentLogs().filter((r) => r.scope === "fonts");
    expect(fontLogs.length).toBe(4);
    for (const r of fontLogs) {
      expect(Object.keys(r.fields)).toEqual(["family"]);
    }
    expect(JSON.stringify(fontLogs)).not.toContain("secret");
  });

  it("is a no-op without FontFace (jsdom)", async () => {
    vi.stubGlobal("FontFace", undefined);
    await expect(registerFonts()).resolves.toBeUndefined();
  });
});
