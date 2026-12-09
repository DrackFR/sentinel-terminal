// SPEC-0020 §4.2 / §7 "Window chrome" (M2): the frameless Tauri window, its CSP and the
// window-chrome capability. fs is loaded dynamically so the project needs no Node type declarations.
import { describe, expect, it } from "vitest";

interface Fs {
  readFileSync(p: URL, enc: string): string;
  readFileSync(p: URL): Uint8Array<ArrayBuffer>;
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;
const srcDir = new URL("../", import.meta.url);
const tauriDir = new URL("../src-tauri/", srcDir);
const readJson = (rel: string): Record<string, unknown> =>
  JSON.parse(fs.readFileSync(new URL(rel, tauriDir), "utf-8")) as Record<string, unknown>;

interface TauriConf {
  app: {
    windows: Record<string, unknown>[];
    security: Record<string, unknown> & { csp: string };
  };
}
const conf = readJson("tauri.conf.json") as unknown as TauriConf;
const win = conf.app.windows[0] ?? {};

// The two <style> texts @perspective-dev/viewer 5.12.0 inserts into its shadow root: first an empty
// element, then the hide-until-ready rule (observed at runtime; the rule is also extracted statically below).
const VIEWER_STYLE_TEXTS = ["", ":host{opacity:0!important;}"] as const;
const VIEWER_STYLE_HASHES =
  "'sha256-47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=' 'sha256-rjC4ta+DkxJjU72hK9nIKZxg1UN00ALy4b/FYtZ7KHc='";
// Amendment A4 as revised (owner approval 2026-12-09, A4 revision: style-src hashes): the production CSP is
// exactly this string. An exact match means 'unsafe-eval', blob: or a remote origin cannot slip in.
const CSP_A4 =
  `default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' ${VIEWER_STYLE_HASHES}; ` +
  "style-src-attr 'unsafe-inline'; font-src 'self'; img-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; " +
  "worker-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";
// Q3 (approved with A4): the configured dev-only string is A4 with style-src 'self' 'unsafe-inline' and no hashes
// (under CSP3 a hash in style-src makes 'unsafe-inline' ignored). This test checks the configured text only: Tauri
// does not enforce devCsp on the Windows dev page (A6.5), so a dev run proves nothing about CSP.
const DEV_CSP_Q3 = CSP_A4.replace(`style-src 'self' ${VIEWER_STYLE_HASHES};`, "style-src 'self' 'unsafe-inline';");

const directives = (csp: string): Map<string, string> =>
  new Map(csp.split(";").map((d) => d.trim().split(/\s+/)).map(([name = "", ...src]) => [name, src.join(" ")]));

describe("tauri.conf.json window chrome (SPEC-0020 §4.2, M2)", () => {
  it("the main window is frameless, keeps its OS shadow, is centered and paints black before first paint", () => {
    expect(win).toEqual({
      label: "main",
      title: "Sentinel",
      width: 1600,
      height: 900,
      minWidth: 1024,
      minHeight: 640,
      resizable: true,
      decorations: false,
      shadow: true,
      center: true,
      backgroundColor: "#000000",
    });
    expect(conf.app.windows).toHaveLength(1);
  });

  it("csp is exactly the revised A4 string: 'unsafe-inline' only in style-src-attr, no 'unsafe-eval', blob: or remote origin", () => {
    const csp = conf.app.security.csp;
    expect(csp).toBe(CSP_A4);
    const d = directives(csp);
    expect(d.get("script-src")).toBe("'self' 'wasm-unsafe-eval'");
    expect(d.get("style-src")).toBe(`'self' ${VIEWER_STYLE_HASHES}`);
    expect(d.get("style-src-attr")).toBe("'unsafe-inline'");
    expect(d.get("worker-src")).toBe("'self'");
    expect([...d].filter(([, src]) => src.includes("'unsafe-inline'")).map(([name]) => name)).toEqual(["style-src-attr"]);
    expect(csp).not.toMatch(/'unsafe-eval'|blob:|https:|wss?:/);
  });

  it("devCsp (Q3) differs from csp only in style-src ('unsafe-inline', no hashes), and csp never carries it", () => {
    const dev = conf.app.security["devCsp"];
    expect(dev).toBe(DEV_CSP_Q3);
    const prod = directives(conf.app.security.csp);
    const devD = directives(String(dev));
    expect([...devD.keys()]).toEqual([...prod.keys()]);
    expect([...devD].filter(([name, src]) => prod.get(name) !== src)).toEqual([["style-src", "'self' 'unsafe-inline'"]]);
  });

  it("security.capabilities is not set, so Tauri auto-discovers capabilities/window-chrome.json", () => {
    expect(conf.app.security).not.toHaveProperty("capabilities");
    expect(Object.keys(conf.app.security)).toEqual(["csp", "devCsp"]);
  });
});

describe("capabilities/window-chrome.json (SPEC-0020 §4.2, M2)", () => {
  it("grants exactly the five window permissions of the custom titlebar to the main window", () => {
    expect(readJson("capabilities/window-chrome.json")).toEqual({
      $schema: "../gen/schemas/desktop-schema.json",
      identifier: "window-chrome",
      description: "Custom titlebar: drag region and window controls (SPEC-0020)",
      windows: ["main"],
      permissions: [
        "core:window:allow-start-dragging",
        "core:window:allow-minimize",
        "core:window:allow-toggle-maximize",
        "core:window:allow-close",
        "core:window:allow-is-maximized",
      ],
    });
  });

  it("covers every native window call of window-controller.ts, and nothing else", () => {
    const src = fs.readFileSync(new URL("shell/window-controller.ts", srcDir), "utf-8");
    const calls = [...src.matchAll(/\bcall\("([A-Za-z]+)"/g)].map((m) => m[1] ?? "");
    expect(calls).toHaveLength(5);
    const kebab = (name: string): string => name.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`);
    const perms = (readJson("capabilities/window-chrome.json") as { permissions: string[] }).permissions;
    expect([...perms].sort()).toEqual(calls.map((c) => `core:window:allow-${kebab(c)}`).sort());
  });
});

// Hashes of the viewer's inline <style> texts, recomputed from the pinned package. An upgrade of
// @perspective-dev/viewer fails here, so the CSP hashes are recomputed (runtime capture procedure in PR #73)
// instead of silently breaking the CSP.
describe("csp style-src hashes match @perspective-dev/viewer 5.12.0 (A4 revision)", () => {
  const nodeModules = new URL("../node_modules/", srcDir);
  const sha256 = async (text: string): Promise<string> =>
    `'sha256-${btoa(String.fromCharCode(...new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)))))}'`;

  /** Stage 0 of the 5.12.0 registry: the .wasm is a self-extracting wrapper around the real module. */
  async function innerViewerWasm(): Promise<Uint8Array<ArrayBuffer>> {
    const bytes = fs.readFileSync(new URL("@perspective-dev/viewer/dist/wasm/perspective-viewer.wasm", nodeModules));
    const { instance, module } = await WebAssembly.instantiate(bytes);
    const x = instance.exports as unknown as {
      memory: WebAssembly.Memory;
      resize(n: number): number;
      compile(n: number, len: number): number;
    };
    const [payload] = WebAssembly.Module.customSections(module, "psp-runtime");
    const [lenSection] = WebAssembly.Module.customSections(module, "psp-len");
    if (payload === undefined || lenSection === undefined) throw new Error("not a stage-0 wrapper");
    const len = new DataView(lenSection).getUint32(0, true);
    const at = x.resize(payload.byteLength);
    new Uint8Array(x.memory.buffer).set(new Uint8Array(payload), at);
    const out = x.compile(payload.byteLength, len);
    return new Uint8Array(x.memory.buffer).slice(out, out + len);
  }

  it("the viewer is pinned at exactly 5.12.0", () => {
    const pkg = JSON.parse(fs.readFileSync(new URL("@perspective-dev/viewer/package.json", nodeModules), "utf-8")) as { version: string };
    expect(pkg.version).toBe("5.12.0");
  });

  it("each style-src hash is the SHA-256 of a viewer style text, and the rule text is in the viewer binary exactly once", async () => {
    const inner = await innerViewerWasm();
    expect(WebAssembly.validate(inner)).toBe(true);
    const latin1 = Array.from(inner, (b) => String.fromCharCode(b)).join("");
    const rule = VIEWER_STYLE_TEXTS[1];
    expect(latin1.split(rule)).toHaveLength(2);
    const hashes = await Promise.all(VIEWER_STYLE_TEXTS.map(sha256));
    expect(hashes.join(" ")).toBe(VIEWER_STYLE_HASHES);
    expect(directives(conf.app.security.csp).get("style-src")).toBe(`'self' ${hashes.join(" ")}`);
  });
});
