// @vitest-environment jsdom
// Settings > Appearance (v2, 2026-12-10): colour derivation parity with tokens.css, prefs sanitising, and the
// engine applying themes, fonts and options to <html>, saving on the host and following other windows.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  APPEARANCE_KEY,
  APPEARANCE_NS,
  duplicateTheme,
  getAppearance,
  initAppearance,
  LOCAL_KEY,
  parsePrefs,
  resetAllFonts,
  resetAppearanceForTests,
  selectTheme,
  setThemeColor,
  updateAppearance,
  useSystemFont,
  type AppearanceEvent,
  type AppearanceTransport,
} from "../appearance";
import { COLOR_KEYS, deriveTokens, type BaseColors } from "../appearance/derive";
import type { UserStateStore } from "../registry/contracts";

interface Fs {
  readFileSync(p: string, enc: string): string;
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;
// vitest runs from apps/desktop (as the detached-windows guard assumes).
const tokensCss = fs.readFileSync("src/styles/tokens.css", "utf-8");

function block(theme: string): Record<string, string> {
  const start = tokensCss.indexOf(`:root[data-theme="${theme}"] {`);
  expect(start).toBeGreaterThan(0);
  const body = tokensCss.slice(start, tokensCss.indexOf("}", start));
  return Object.fromEntries([...body.matchAll(/--([a-z0-9-]+):\s*([^;]+);/g)].map((m) => [m[1] as string, (m[2] as string).trim()]));
}

describe("deriveTokens matches the generated theme blocks of tokens.css", () => {
  it.each(["classic", "amber", "contrast", "light"])("%s", (theme) => {
    const b = block(theme);
    const base = Object.fromEntries(COLOR_KEYS.map((k) => [k, b[k]])) as BaseColors;
    for (const [k, v] of Object.entries(deriveTokens(base))) expect(b[k], k).toBe(v);
  });
});

/** WCAG relative-luminance contrast of two #rrggbb colours. */
function contrast(a: string, b: string): number {
  const lum = (hex: string): number => {
    const n = parseInt(hex.slice(1), 16);
    const c = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((v) => {
      const s = v / 255;
      return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
    });
    return 0.2126 * (c[0] as number) + 0.7152 * (c[1] as number) + 0.0722 * (c[2] as number);
  };
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p) as [number, number];
  return (x + 0.05) / (y + 0.05);
}

describe("every built-in theme's series palette is visible on its chart background", () => {
  const rootBody = tokensCss.slice(tokensCss.indexOf(":root {"), tokensCss.indexOf("}", tokensCss.indexOf(":root {")));
  const rootVars = Object.fromEntries([...rootBody.matchAll(/--([a-z0-9-]+):\s*([^;]+);/g)].map((m) => [m[1] as string, (m[2] as string).trim()]));
  it.each(["dark", "classic", "amber", "contrast", "light"])("%s", (theme) => {
    const b = theme === "dark" ? rootVars : block(theme);
    for (let i = 1; i <= 8; i++) {
      const c = b[`series-${i}`] as string;
      expect(c, `series-${i}`).toMatch(/^#[0-9a-f]{6}$/);
      expect(contrast(c, b["bg"] as string), `series-${i} on bg`).toBeGreaterThanOrEqual(2.5);
      expect(contrast(c, b["surface"] as string), `series-${i} on surface`).toBeGreaterThanOrEqual(2.5);
    }
  });
});

describe("parsePrefs", () => {
  it("falls back field by field and drops malformed themes and fonts", () => {
    const p = parsePrefs(
      JSON.stringify({
        theme: "user-x",
        widgetStyle: "loud",
        corners: "square",
        userThemes: [{ id: "user-x", name: 'My "t"', base: "amber", colors: { bg: "#000" } }],
        fonts: { head: { source: "system", name: "Consolas" }, nope: { source: "system", name: "A" }, num: { source: "url", name: "x" } },
      }),
    );
    expect(p.theme).toBe("dark"); // the user theme had incomplete colours
    expect(p.userThemes).toEqual([]);
    expect(p.widgetStyle).toBe("standard");
    expect(p.corners).toBe("square");
    expect(p.fonts).toEqual({ head: { source: "system", name: "Consolas" } });
    expect(parsePrefs("not json")).toEqual(parsePrefs(undefined));
  });
});

function memoryStore(): UserStateStore & { map: Map<string, string> } {
  const map = new Map<string, string>();
  return {
    map,
    get: (ns, key) => Promise.resolve(map.get(`${ns}/${key}`)),
    put: (ns, key, json) => {
      map.set(`${ns}/${key}`, json);
      return Promise.resolve();
    },
    delete: (ns, key) => {
      map.delete(`${ns}/${key}`);
      return Promise.resolve();
    },
  };
}

function fakeTransport(windowId: string): AppearanceTransport & { sent: AppearanceEvent[]; emit(e: AppearanceEvent): void } {
  let handler: ((e: AppearanceEvent) => void) | undefined;
  const sent: AppearanceEvent[] = [];
  return {
    windowId,
    sent,
    broadcast: (e) => {
      sent.push(e);
      return Promise.resolve();
    },
    listen: (h) => {
      handler = h;
      return () => (handler = undefined);
    },
    emit: (e) => handler?.(e),
  };
}

describe("appearance engine", () => {
  const html = (): HTMLElement => document.documentElement;
  beforeEach(() => {
    localStorage.clear();
    html().removeAttribute("style");
    for (const a of ["data-theme", "data-widget-style", "data-corners", "data-tab-shape"]) html().removeAttribute(a);
  });
  afterEach(() => resetAppearanceForTests());

  it("applies the local mirror, then the host copy wins", async () => {
    localStorage.setItem(LOCAL_KEY, JSON.stringify({ theme: "amber" }));
    const store = memoryStore();
    store.map.set(`${APPEARANCE_NS}/${APPEARANCE_KEY}`, JSON.stringify({ theme: "contrast", corners: "square" }));
    const p = initAppearance({ store });
    expect(html().dataset["theme"]).toBe("amber");
    await p;
    expect(html().dataset["theme"]).toBe("contrast");
    expect(html().dataset["corners"]).toBe("square");
  });

  it("a user theme sets every token inline on <html>, saves on the host and tells the other windows", async () => {
    const store = memoryStore();
    const t = fakeTransport("main");
    await initAppearance({ store, transport: t });
    const repaint = vi.fn();
    document.addEventListener("sentinel:themechange", repaint);
    const id = await duplicateTheme("dark", "Mine");
    expect(getAppearance().theme).toBe(id);
    await setThemeColor(id, "surface", "#123456");
    expect(html().style.getPropertyValue("--surface")).toBe("#123456");
    expect(html().style.getPropertyValue("--tag-c-bg")).toMatch(/^#[0-9a-f]{6}$/);
    expect(repaint).toHaveBeenCalled();
    const saved = parsePrefs(store.map.get(`${APPEARANCE_NS}/${APPEARANCE_KEY}`));
    expect(saved.userThemes[0]?.colors.surface).toBe("#123456");
    expect(t.sent.at(-1)?.sourceWindow).toBe("main");
    await selectTheme("light");
    expect(html().style.getPropertyValue("--surface")).toBe("");
    expect(html().dataset["theme"]).toBe("light");
    document.removeEventListener("sentinel:themechange", repaint);
  });

  it("font roles compose into --font-<role>; reset removes them", async () => {
    await initAppearance({});
    await useSystemFont("head", 'Cons"olas');
    expect(html().style.getPropertyValue("--font-head").trim()).toBe('"Consolas",');
    expect(html().style.getPropertyValue("--font-body")).toBe("");
    await resetAllFonts();
    expect(html().style.getPropertyValue("--font-head")).toBe("");
  });

  it("follows a change broadcast by another window and ignores its own", async () => {
    const t = fakeTransport("lp-1");
    await initAppearance({ transport: t });
    t.emit({ sourceWindow: "lp-1", prefsJson: JSON.stringify({ widgetStyle: "sheet" }), fontsChanged: false });
    expect(html().dataset["widgetStyle"]).toBeUndefined();
    t.emit({ sourceWindow: "main", prefsJson: JSON.stringify({ widgetStyle: "sheet", tabShape: "boxed" }), fontsChanged: false });
    await Promise.resolve();
    expect(html().dataset["widgetStyle"]).toBe("sheet");
    expect(html().dataset["tabShape"]).toBe("boxed");
    expect(JSON.parse(localStorage.getItem(LOCAL_KEY) ?? "{}")).toMatchObject({ widgetStyle: "sheet" });
    await updateAppearance((p) => void (p.widgetStyle = "standard"));
    expect(html().dataset["widgetStyle"]).toBeUndefined();
  });
});
