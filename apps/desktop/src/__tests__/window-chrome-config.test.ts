// SPEC-0020 §4.2 / §7 "Window chrome" (M2): the frameless Tauri window, its CSP and the
// window-chrome capability. fs is loaded dynamically so the project needs no Node type declarations.
import { describe, expect, it } from "vitest";

interface Fs {
  readFileSync(p: URL, enc: string): string;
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

// Amendment A4 (owner approval 2026-12-09): the production CSP is exactly this string. An exact match
// means 'unsafe-eval', blob: or a remote origin cannot slip in.
const CSP_A4 =
  "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; style-src-attr 'unsafe-inline'; " +
  "font-src 'self'; img-src 'self' data:; connect-src 'self' ipc: http://ipc.localhost; worker-src 'self'; " +
  "object-src 'none'; base-uri 'none'; frame-ancestors 'none'";
// Q3 (approved with A4): the dev-only string carries the A4 additions plus style-src 'self' 'unsafe-inline'.
const DEV_CSP_Q3 = CSP_A4.replace("style-src 'self';", "style-src 'self' 'unsafe-inline';");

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

  it("csp is exactly the A4 string: 'unsafe-inline' only in style-src-attr, no 'unsafe-eval', blob: or remote origin", () => {
    const csp = conf.app.security.csp;
    expect(csp).toBe(CSP_A4);
    const d = directives(csp);
    expect(d.get("script-src")).toBe("'self' 'wasm-unsafe-eval'");
    expect(d.get("style-src")).toBe("'self'");
    expect(d.get("style-src-attr")).toBe("'unsafe-inline'");
    expect(d.get("worker-src")).toBe("'self'");
    expect([...d].filter(([, src]) => src.includes("'unsafe-inline'")).map(([name]) => name)).toEqual(["style-src-attr"]);
    expect(csp).not.toMatch(/'unsafe-eval'|blob:|https:|wss?:/);
  });

  it("devCsp (Q3) differs from csp only by style-src 'unsafe-inline', and csp never carries it", () => {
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
