// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { clearLogs, recentLogs } from "../../../telemetry/logger";
import {
  CHART_TOKENS,
  THEME_CHANGE_EVENT,
  THEME_UNAVAILABLE_TEXT,
  fallbackToken,
  readChartFont,
  readChartPalette,
  readCssVar,
  resolveColor,
  toChartColor,
  watchTheme,
} from "../chart/theme";
import type { ChartToken } from "../chart/theme";

const LWC_COLOR = /^#[0-9a-f]{6}$|^rgba\(\d{1,3}, \d{1,3}, \d{1,3}, (0|1|0?\.\d{1,3})\)$/;

// Test-only token values (tests may contain colour literals).
const TOKENS: Record<ChartToken, string> = {
  bg: "#0b0b0c",
  surface: "#111113",
  line: "rgba(255, 255, 255, 0.07)",
  text: "#ededee",
  "text-muted": "rgba(237, 237, 238, 0.55)",
  accent: "#78aaff",
  up: "#4cc38a",
  down: "#e5484d",
  "up-fill": "rgba(76, 195, 138, 0.16)",
  "down-fill": "rgba(229, 72, 77, 0.16)",
  "series-1": "#78aaff",
  "series-2": "#ededee",
  "series-3": "#e3c07b",
  "series-4": "#7fd1b9",
  "series-5": "#e58fa0",
  "series-6": "#b59cff",
  "series-7": "#f0a36b",
  "series-8": "#93a7bb",
};

function root(): HTMLElement {
  return document.documentElement;
}

function setTokens(overrides: Partial<Record<ChartToken, string>> = {}): void {
  for (const t of CHART_TOKENS) root().style.setProperty(`--${t}`, overrides[t] ?? TOKENS[t]);
}

function clearRoot(): void {
  root().removeAttribute("style");
  root().removeAttribute("class");
  root().removeAttribute("data-theme");
}

function warnRecords(): ReturnType<typeof recentLogs> {
  return recentLogs().filter((r) => r.level === "warn" && r.scope === "widgets.core");
}

describe("toChartColor (§4.4.5 vectors)", () => {
  const vectors: ReadonlyArray<readonly [string, string | null]> = [
    [" #78AAFF ", "#78aaff"],
    ["#fff", "#ffffff"],
    ["#78aaff80", "rgba(120, 170, 255, 0.502)"],
    ["rgba(76, 195, 138, 0.16)", "rgba(76, 195, 138, 0.16)"],
    ["rgb(1 2 3 / 50%)", "rgba(1, 2, 3, 0.5)"],
    ["rgb(1, 2, 3)", "rgba(1, 2, 3, 1)"],
    ["color-mix(in srgb, #fff 10%, transparent)", null],
    ["var(--accent)", null],
    ["oklch(70% 0.1 250)", null],
    ["", null],
    ["rgb(300, 0, 0)", null],
  ];
  for (const [input, expected] of vectors) {
    it(`${JSON.stringify(input)} -> ${JSON.stringify(expected)}`, () => {
      expect(toChartColor(input)).toBe(expected);
    });
  }

  it("covers the other table rows (named, transparent, hsl, alpha forms, syntax errors)", () => {
    expect(toChartColor("red")).toBeNull();
    expect(toChartColor("transparent")).toBeNull();
    expect(toChartColor("hsl(10 20% 30%)")).toBeNull();
    expect(toChartColor("   ")).toBeNull();
    expect(toChartColor("#ABC")).toBe("#aabbcc");
    expect(toChartColor("#12345")).toBeNull();
    expect(toChartColor("#ggg")).toBeNull();
    expect(toChartColor("rgba(0, 0, 0, 0)")).toBe("rgba(0, 0, 0, 0)");
    expect(toChartColor("rgba(255 255 255 / 1)")).toBe("rgba(255, 255, 255, 1)");
    expect(toChartColor("rgb(1 2 3 / .25)")).toBe("rgba(1, 2, 3, 0.25)");
    expect(toChartColor("rgba(1, 2, 3, 12.5%)")).toBe("rgba(1, 2, 3, 0.125)");
    expect(toChartColor("rgba(1, 2, 3, 0.12345)")).toBe("rgba(1, 2, 3, 0.123)");
    expect(toChartColor("rgb(1 2 3)")).toBe("rgba(1, 2, 3, 1)");
    expect(toChartColor("rgba(1, 2, 3, 1.5)")).toBeNull();
    expect(toChartColor("rgba(1, 2, 3, 150%)")).toBeNull();
    expect(toChartColor("rgb(1.5, 2, 3)")).toBeNull();
    expect(toChartColor("rgb(10%, 2, 3)")).toBeNull();
    expect(toChartColor("rgb(-1, 2, 3)")).toBeNull();
    expect(toChartColor("rgb(1, 2)")).toBeNull();
    expect(toChartColor("rgb(1 2 3 4)")).toBeNull();
    expect(toChartColor("rgb(1, 2, 3 / 0.5)")).toBeNull();
    expect(toChartColor("rgb(var(--x), 2, 3)")).toBeNull();
    expect(toChartColor("rgb()")).toBeNull();
  });

  it("every non-null output matches the Lightweight Charts colour pattern", () => {
    const inputs = ["#78aaff80", "#000000ff", "#00000000", "rgba(1,2,3,0.0005)", "rgb(4 5 6 / 99.99%)", "#AbCdEf"];
    for (const i of inputs) {
      const out = toChartColor(i);
      expect(out).not.toBeNull();
      expect(out).toMatch(LWC_COLOR);
    }
  });
});

describe("readChartPalette", () => {
  beforeEach(() => {
    clearRoot();
    clearLogs();
  });
  afterEach(() => clearRoot());

  it("reads every §4.4.5 token from the computed style of <html>", () => {
    setTokens();
    const { palette, unavailable } = readChartPalette({ warned: new Set() });
    expect(unavailable).toBe(false);
    expect(Object.keys(palette).sort()).toEqual([...CHART_TOKENS].sort());
    expect(palette.accent).toBe("#78aaff");
    expect(palette["up-fill"]).toBe("rgba(76, 195, 138, 0.16)");
    for (const t of CHART_TOKENS) expect(palette[t]).toMatch(LWC_COLOR);
    expect(warnRecords()).toHaveLength(0);
  });

  it("a color-mix token falls back to its fallback token with exactly one warn per mount", () => {
    setTokens();
    root().style.setProperty("--series-3", "color-mix(in srgb, white 10%, transparent)");
    const warned = new Set<string>();
    const first = readChartPalette({ warned });
    expect(first.palette["series-3"]).toBe(first.palette.accent);
    expect(first.palette["series-3"]).toBe("#78aaff");
    expect(first.unavailable).toBe(false);
    // A repaint of the same mount reads again: still exactly one warn.
    readChartPalette({ warned });
    readChartPalette({ warned });
    const warns = warnRecords();
    expect(warns).toHaveLength(1);
    const w = warns[0];
    expect(w?.fields["cssVar"]).toBe("--series-3");
    expect(w?.fields["fallbackVar"]).toBe("--accent");
    // The raw value is never logged.
    expect(JSON.stringify(w)).not.toContain("color-mix");
    expect(JSON.stringify(w)).not.toContain("white");
  });

  it("uses the §4.4.5 fallback map (*-fill -> line, others -> text)", () => {
    expect(fallbackToken("series-8")).toBe("accent");
    expect(fallbackToken("up-fill")).toBe("line");
    expect(fallbackToken("down-fill")).toBe("line");
    expect(fallbackToken("up")).toBe("text");
    expect(fallbackToken("bg")).toBe("text");
    setTokens({ "down-fill": "var(--nope)", down: "oklch(70% 0.1 250)" });
    const { palette, unavailable } = readChartPalette({ warned: new Set() });
    expect(palette["down-fill"]).toBe("rgba(255, 255, 255, 0.07)");
    expect(palette.down).toBe("#ededee");
    expect(unavailable).toBe(false);
    expect(warnRecords()).toHaveLength(2);
  });

  it("a fallback that is also null leaves the role without colour and flags unavailable", () => {
    setTokens({ accent: "var(--missing)", "series-1": "color-mix(in srgb, red, blue)" });
    const { palette, unavailable } = readChartPalette({ warned: new Set() });
    expect(palette["series-1"]).toBeNull();
    expect(palette.accent).toBe("#ededee");
    expect(unavailable).toBe(true);
    expect(THEME_UNAVAILABLE_TEXT).toBe("Theme colours unavailable");
    const w = warnRecords().find((r) => r.fields["cssVar"] === "--series-1");
    expect(w?.fields["fallbackUsable"]).toBe(false);
  });

  it("--text without a usable value is unavailable (its fallback is itself)", () => {
    setTokens({ text: "transparent" });
    const { palette, unavailable } = readChartPalette({ warned: new Set() });
    expect(palette.text).toBeNull();
    expect(unavailable).toBe(true);
  });

  it("missing tokens are null + unavailable, never a default colour", () => {
    const { palette, unavailable } = readChartPalette({ warned: new Set() });
    for (const t of CHART_TOKENS) expect(palette[t]).toBeNull();
    expect(unavailable).toBe(true);
    expect(warnRecords()).toHaveLength(CHART_TOKENS.length);
  });

  it("resolveColor resolves stored token names and rejects unknown ones", () => {
    setTokens();
    const { palette } = readChartPalette({ warned: new Set() });
    expect(resolveColor(palette, "series-1")).toBe("#78aaff");
    expect(resolveColor(palette, "--up-fill")).toBe("rgba(76, 195, 138, 0.16)");
    expect(resolveColor(palette, "accent")).toBe("#78aaff");
    expect(resolveColor(palette, "series-9")).toBeNull();
    expect(resolveColor(palette, "#78aaff")).toBeNull();
  });

  it("reads font variables unchanged (not colours)", () => {
    root().style.setProperty("--font-ui", '"Inter", system-ui, sans-serif');
    root().style.setProperty("--fs-micro", "10px");
    root().style.setProperty("--fs-ui", "12.5px");
    expect(readCssVar("--font-ui")).toBe('"Inter", system-ui, sans-serif');
    expect(readCssVar("--absent")).toBe("");
    expect(readChartFont()).toEqual({ fontFamily: '"Inter", system-ui, sans-serif', fontSize: 10 });
    expect(readChartFont({ sizeVar: "--fs-ui" }).fontSize).toBe(12.5);
    root().style.setProperty("--fs-micro", "calc(1rem)");
    expect(readChartFont().fontSize).toBeNull();
  });
});

describe("watchTheme", () => {
  let frames: Array<{ id: number; cb: FrameRequestCallback }> = [];
  let nextId = 1;

  function runFrame(): void {
    const batch = frames;
    frames = [];
    for (const f of batch) f.cb(performance.now());
  }
  async function microtasks(): Promise<void> {
    for (let i = 0; i < 3; i += 1) await Promise.resolve();
  }

  beforeEach(() => {
    clearRoot();
    setTokens();
    frames = [];
    nextId = 1;
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback): number => {
      const id = nextId++;
      frames.push({ id, cb });
      return id;
    });
    vi.stubGlobal("cancelAnimationFrame", (id: number): void => {
      frames = frames.filter((f) => f.id !== id);
    });
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    clearRoot();
  });

  it("changing --up and mutating <html> class repaints exactly once within one rAF, with the new colour", async () => {
    const seen: Array<string | null> = [];
    const w = watchTheme(() => seen.push(readChartPalette({ warned: new Set() }).palette.up));
    root().style.setProperty("--up", "#00ff00");
    root().classList.add("theme-light");
    await microtasks();
    expect(seen).toHaveLength(0);
    expect(frames).toHaveLength(1);
    runFrame();
    expect(seen).toEqual(["#00ff00"]);
    runFrame();
    expect(seen).toHaveLength(1);
    w.dispose();
  });

  it("data-theme mutations trigger; other attributes do not", async () => {
    const onRepaint = vi.fn();
    const w = watchTheme(onRepaint);
    root().setAttribute("lang", "en");
    await microtasks();
    runFrame();
    expect(onRepaint).toHaveBeenCalledTimes(0);
    root().setAttribute("data-theme", "light");
    await microtasks();
    runFrame();
    expect(onRepaint).toHaveBeenCalledTimes(1);
    w.dispose();
    root().removeAttribute("lang");
  });

  it("dispatching sentinel:themechange triggers a repaint; bursts coalesce", () => {
    const onRepaint = vi.fn();
    const w = watchTheme(onRepaint);
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    expect(frames).toHaveLength(1);
    runFrame();
    expect(onRepaint).toHaveBeenCalledTimes(1);
    w.dispose();
  });

  it("a hidden chart only marks dirty and repaints once on setVisible(true)", async () => {
    const onRepaint = vi.fn();
    const w = watchTheme(onRepaint);
    w.setVisible(false);
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    root().classList.add("x");
    await microtasks();
    runFrame();
    expect(onRepaint).toHaveBeenCalledTimes(0);
    w.setVisible(true);
    runFrame();
    expect(onRepaint).toHaveBeenCalledTimes(1);
    w.setVisible(false);
    w.setVisible(true);
    runFrame();
    expect(onRepaint).toHaveBeenCalledTimes(1);
    w.dispose();
  });

  it("hiding while a frame is pending defers the repaint to setVisible(true)", () => {
    const onRepaint = vi.fn();
    const w = watchTheme(onRepaint);
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    w.setVisible(false);
    runFrame();
    expect(onRepaint).toHaveBeenCalledTimes(0);
    w.setVisible(true);
    runFrame();
    expect(onRepaint).toHaveBeenCalledTimes(1);
    w.dispose();
  });

  it("the prefers-color-scheme change triggers a repaint when matchMedia exists", () => {
    const listeners = new Set<() => void>();
    const mql = {
      matches: true,
      media: "(prefers-color-scheme: dark)",
      addEventListener: (_t: string, l: () => void) => listeners.add(l),
      removeEventListener: (_t: string, l: () => void) => listeners.delete(l),
    };
    vi.stubGlobal("matchMedia", () => mql);
    const onRepaint = vi.fn();
    const w = watchTheme(onRepaint);
    expect(listeners.size).toBe(1);
    for (const l of listeners) l();
    runFrame();
    expect(onRepaint).toHaveBeenCalledTimes(1);
    w.dispose();
    expect(listeners.size).toBe(0);
  });

  it("works without matchMedia (jsdom guard)", () => {
    vi.stubGlobal("matchMedia", undefined);
    const onRepaint = vi.fn();
    const w = watchTheme(onRepaint);
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    runFrame();
    expect(onRepaint).toHaveBeenCalledTimes(1);
    w.dispose();
  });

  it("zero calls after dispose (pending frame cancelled, listeners removed)", async () => {
    const onRepaint = vi.fn();
    const w = watchTheme(onRepaint);
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    expect(frames).toHaveLength(1);
    w.dispose();
    expect(frames).toHaveLength(0);
    document.dispatchEvent(new Event(THEME_CHANGE_EVENT));
    root().classList.add("after");
    root().style.setProperty("--up", "#123456");
    await microtasks();
    w.setVisible(false);
    w.setVisible(true);
    runFrame();
    expect(frames).toHaveLength(0);
    expect(onRepaint).toHaveBeenCalledTimes(0);
    w.dispose();
  });
});

describe("perf (§5: theme repaint of 12 charts x 200 drawings < 16.67 ms; palette + token resolution share)", () => {
  afterEach(() => clearRoot());

  it("12 palette reads + 2,400 drawing token resolutions stay well inside one frame", { retry: 1 }, () => {
    clearRoot();
    setTokens();
    const names = ["series-1", "series-2", "series-3", "accent", "up", "down", "up-fill", "text"];
    const run = (): number => {
      const t0 = performance.now();
      let hits = 0;
      for (let chart = 0; chart < 12; chart += 1) {
        const { palette } = readChartPalette({ warned: new Set() });
        for (let d = 0; d < 200; d += 1) if (resolveColor(palette, names[d % names.length] ?? "") !== null) hits += 1;
      }
      const dt = performance.now() - t0;
      expect(hits).toBe(2400);
      return dt;
    };
    for (let i = 0; i < 3; i += 1) run();
    const samples: number[] = [];
    for (let i = 0; i < 9; i += 1) samples.push(run());
    samples.sort((a, b) => a - b);
    const median = samples[Math.floor(samples.length / 2)] ?? Number.NaN;
    console.info(`[perf] theme palette+resolve 12x200 median=${median.toFixed(3)} ms samples=${samples.map((s) => s.toFixed(2)).join(",")}`);
    expect(median).toBeLessThan(16.67);
  });
});
