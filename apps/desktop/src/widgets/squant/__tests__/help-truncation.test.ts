// @vitest-environment jsdom
// Review round 3, nit 11 (pack-wide): text that CSS may truncate (`text-overflow: ellipsis` or a
// `line-clamp`) always carries its full text in a tooltip — a `title`, or the UI-kit tooltip
// (`attachTooltip`, `data-tip`). The selectors are read from the Help Center and Featured style
// sheets themselves, so a new truncating rule is covered without editing this test. Every screen
// that shows such an element is mounted: Examples (catalogue + detail pane), Add to my projects,
// User Guide (article outline and pager), Reference, Learn, and the Featured gallery.
import { afterAll, afterEach, beforeAll, describe, expect, it } from "vitest";
import { mountFeatured } from "../featured/featured";
import { mountHelpCenter } from "../help/help-center";
import type { SquantTabEnv } from "../shared/env";
import { demoPicked, loadAppServices, testShell, until } from "./helpers";

/** Selectors of every rule that truncates text (ellipsis or line clamp). */
function truncatingSelectors(css: string): string[] {
  const out: string[] = [];
  const noComments = css.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const m of noComments.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const body = m[2] ?? "";
    if (!/text-overflow\s*:\s*ellipsis|line-clamp\s*:/.test(body)) continue;
    for (const sel of (m[1] ?? "").split(",")) {
      const s = sel.trim();
      if (s !== "" && !s.startsWith("@")) out.push(s);
    }
  }
  return out;
}

// Style sheets read from disk (the test runner stubs CSS modules, `?raw` included).
interface Fs {
  readFileSync(p: string, enc: string): string;
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;
const proc = (globalThis as { process?: { cwd(): string } }).process;
const sheet = (rel: string): string => fs.readFileSync(`${proc?.cwd() ?? "."}/src/widgets/squant/${rel}`, "utf8");
const SELECTORS = [...truncatingSelectors(sheet("help/help.css")), ...truncatingSelectors(sheet("featured/featured.css")), ...truncatingSelectors(sheet("shared/markdown.css"))];

const origGetContext = HTMLCanvasElement.prototype.getContext;
beforeAll(() => {
  const noop = (): void => undefined;
  HTMLCanvasElement.prototype.getContext = function getContext() {
    const props: Record<string, unknown> = {};
    return new Proxy(props, {
      get: (_t, k) => (typeof k === "string" && k in props ? props[k] : k === "measureText" ? (t: string) => ({ width: t.length * 5.6 }) : noop),
      set: (_t, k, v: unknown) => {
        props[String(k)] = v;
        return true;
      },
    });
  } as unknown as typeof HTMLCanvasElement.prototype.getContext;
});
afterAll(() => {
  HTMLCanvasElement.prototype.getContext = origGetContext;
});
afterEach(() => {
  document.body.replaceChildren();
});

function env(): SquantTabEnv {
  return {
    client: demoPicked().client,
    demo: true,
    shell: testShell(),
    loadApps: loadAppServices,
    panelId: "p1",
    showTab: () => undefined,
    openInStudio: () => undefined,
    openSqqBuilder: () => undefined,
    openHelp: () => undefined,
    openCommand: () => undefined,
  };
}

/** Every element of the document matched by a truncating selector, with its tooltip state. */
function audit(): { checked: number; missing: string[] } {
  let checked = 0;
  const missing: string[] = [];
  for (const sel of SELECTORS) {
    for (const e of document.querySelectorAll<HTMLElement>(sel)) {
      const text = (e.textContent ?? "").replace(/\s+/g, " ").trim();
      if (text === "") continue;
      checked += 1;
      const tip = (e.title !== "" ? e.title : (e.dataset["tip"] ?? "")).replace(/\s+/g, " ").trim();
      if (tip !== text) missing.push(`${sel}: "${text.slice(0, 60)}" (tooltip "${tip.slice(0, 60)}")`);
    }
  }
  return { checked, missing };
}

describe("truncated text always has its full text in a tooltip (Help Center, Featured)", () => {
  it("the style sheets have truncating rules to audit", () => {
    expect(SELECTORS.length).toBeGreaterThanOrEqual(8);
  });

  it("Help Center: Examples, the detail pane, Add to my projects, User Guide, Reference and Learn", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const m = mountHelpCenter(box, env());
    await until(() => box.querySelectorAll('[data-sq-help-tab="examples"] .ui-table__row').length > 0);
    let checked = 0;
    const missing: string[] = [];
    const take = (): void => {
      const r = audit();
      checked += r.checked;
      missing.push(...r.missing);
    };
    (box.querySelector('.ui-table__row[data-key="factor-scoring"]') as HTMLElement).click();
    take();
    (box.querySelector('[data-sq-action="add-to-projects"]') as HTMLElement).click();
    take();
    document.querySelector<HTMLElement>(".sq-add")?.remove();
    m.open("guide", "projects-and-environments");
    take();
    m.open("reference");
    await until(() => box.querySelector(".sq-hr__hint") !== null);
    take();
    m.open("learn");
    take();
    expect(checked).toBeGreaterThan(20);
    expect(missing).toEqual([]);
    m.unmount();
  });

  it("Featured: bar text, titles and the clamped descriptions", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const m = mountFeatured(box, env());
    await m.ready;
    const r = audit();
    expect(r.checked).toBeGreaterThanOrEqual(21);
    expect(r.missing).toEqual([]);
    m.unmount();
  });
});
