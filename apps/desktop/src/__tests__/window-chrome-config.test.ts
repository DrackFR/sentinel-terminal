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

// §4.2 result while Amendment A4 is PROPOSED: the main CSP plus `font-src 'self'` only. On A4 sign-off,
// §6 turns this into one exact match against the A4 string.
const CSP_SECTION_4_2 =
  "default-src 'self'; script-src 'self'; style-src 'self'; font-src 'self'; img-src 'self' data:; " +
  "connect-src ipc: http://ipc.localhost; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";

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

  it("csp gains only font-src 'self': no 'unsafe-inline', 'unsafe-eval', blob: or remote origin", () => {
    const csp = conf.app.security.csp;
    expect(csp).toBe(CSP_SECTION_4_2);
    expect(csp).not.toMatch(/unsafe-inline|unsafe-eval|blob:|https:/);
  });

  it("security.capabilities is not set, so Tauri auto-discovers capabilities/window-chrome.json", () => {
    expect(conf.app.security).not.toHaveProperty("capabilities");
    expect(Object.keys(conf.app.security)).toEqual(["csp"]);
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
