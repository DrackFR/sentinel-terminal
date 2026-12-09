// @vitest-environment jsdom
// SPEC-0016 review round 3, item 11 (Studio / SQQ part): no ellipsis without the full text. Every
// rule in studio.css and sqq.css that sets `text-overflow: ellipsis` is collected from the
// stylesheets themselves, and every element it matches in a mounted Studio (status line, preview
// banner, library, notebook outputs, rail panels, approval cards) and in the SQQ Builder / Reference
// (cards, forms, composer, suggestions, result list, detail) must carry its full text in `title`
// (or a kit tooltip, `data-tip`) on itself or a near ancestor. Right-rail tabs carry their label too.
import { afterEach, describe, expect, it } from "vitest";
import type { SquantTabEnv } from "../shared/env";
import type { SqqEnv } from "../sqq/api";
import { mountSqqBuilder } from "../sqq/builder";
import { mountSqqReference } from "../sqq/reference";
import { mountStudio } from "../studio/studio";
import { demoPicked, loadAppServices, testShell, until } from "./helpers";

afterEach(() => document.body.replaceChildren());

// The stylesheets as written (vitest does not load CSS text through `?raw`).
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as { readFileSync(p: string, enc: string): string };
const here = (import.meta as ImportMeta & { dirname: string }).dirname;
const studioCss = fs.readFileSync(`${here}/../studio/studio.css`, "utf8");
const sqqCss = fs.readFileSync(`${here}/../sqq/sqq.css`, "utf8");

/** Selectors of every rule whose declarations truncate with an ellipsis. */
function ellipsisSelectors(css: string): string[] {
  const out: string[] = [];
  const clean = css.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const m of clean.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (!/text-overflow\s*:\s*ellipsis/.test(m[2] ?? "")) continue;
    for (const sel of (m[1] ?? "").split(",")) {
      const s = sel.replace(/\s+/g, " ").trim();
      if (s !== "") out.push(s);
    }
  }
  return out;
}

const norm = (s: string): string => s.replace(/\s+/g, " ").trim();
/** Ancestors (self included) checked for the full text. */
const MAX_HOPS = 4;

function exposesFullText(e: Element): boolean {
  const text = norm(e.textContent ?? "");
  if (text === "") return true;
  let n: Element | null = e;
  for (let hop = 0; n !== null && hop <= MAX_HOPS; hop += 1, n = n.parentElement) {
    const t = n.getAttribute("title") ?? (n as HTMLElement).dataset?.["tip"];
    if (t !== undefined && t !== null && norm(t).includes(text)) return true;
  }
  return false;
}

function audit(selectors: readonly string[]): { missing: string[]; unmatched: string[] } {
  const missing: string[] = [];
  const unmatched: string[] = [];
  for (const sel of selectors) {
    const nodes = [...document.querySelectorAll(sel)].filter((n) => norm(n.textContent ?? "") !== "");
    if (nodes.length === 0) unmatched.push(sel);
    for (const n of nodes) if (!exposesFullText(n)) missing.push(`${sel} → “${norm(n.textContent ?? "").slice(0, 80)}”`);
  }
  return { missing, unmatched };
}

function studioEnv(): SquantTabEnv {
  return { client: demoPicked().client, demo: true, shell: testShell(), loadApps: loadAppServices, panelId: "p1", showTab: () => undefined, openInStudio: () => undefined, openSqqBuilder: () => undefined, openHelp: () => undefined, openCommand: () => undefined };
}

function type(input: HTMLInputElement, value: string): void {
  input.value = value;
  input.setSelectionRange(value.length, value.length);
  input.dispatchEvent(new Event("input", { bubbles: true }));
}

describe("ellipsis audit (studio.css, sqq.css)", () => {
  it("collects the truncating rules from the stylesheets", () => {
    const studio = ellipsisSelectors(studioCss);
    const sqq = ellipsisSelectors(sqqCss);
    // The audit is only meaningful if it sees the rules (both sheets truncate somewhere).
    expect(studio.length).toBeGreaterThan(0);
    expect(sqq.length).toBeGreaterThan(0);
    expect(studio).toContain(".sq-status__value");
  });

  it("every truncated Studio text carries its full text (status line, banner, library, outputs, rail, approvals)", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const s = mountStudio(box, studioEnv());
    await until(() => box.querySelector('[data-cell-id="c6-app"]') !== null);
    await until(() => box.querySelector(".sq-nb__app-meta") !== null);
    // Visit every rail tab so each panel is mounted.
    const railTabs = [...box.querySelectorAll<HTMLElement>("[data-sq-rail-tab]")];
    expect(railTabs.length).toBeGreaterThanOrEqual(7);
    // Right-rail tabs (scrolling row): each carries its label as a title.
    for (const t of railTabs) expect(t.getAttribute("title") ?? t.dataset["tip"] ?? "", t.textContent ?? "").toContain(norm(t.textContent ?? ""));
    for (const id of ["publish", "environment", "schedules", "ext:inspector"]) {
      (box.querySelector(`[data-sq-rail-tab="${id}"]`) as HTMLElement).click();
    }
    await until(() => box.querySelector(".sq-railpanel__title") !== null);
    // An approval card (Inspector → Read notebook).
    (box.querySelector('[data-sq-action="inspect-read"]') as HTMLElement).click();
    await until(() => box.querySelector(".sq-approval__title") !== null);
    const { missing, unmatched } = audit(ellipsisSelectors(studioCss));
    expect(missing).toEqual([]);
    expect(unmatched).toEqual([]);
    s.unmount();
  });

  it("every truncated SQQ Builder / Reference text carries its full text", async () => {
    const client = demoPicked().client;
    const env: SqqEnv = { client, demo: true, projectId: () => "p1", defaultAsOf: () => "2026-12-07T21:00:00Z", openInBuilder: () => undefined, openReference: () => undefined };
    const bHost = document.createElement("div");
    const rHost = document.createElement("div");
    document.body.append(bHost, rHost);
    const b = mountSqqBuilder(bHost, env);
    await until(() => bHost.querySelector(".sqqb-card") !== null);
    b.load(`universe members("IDX:DEMO50") | select c = px.close, z = xs.zscore(qual.roe, by = ref.sector) | as_of 2026-12-07T21:00:00Z adjust raw`);
    // Composer: pick a function so its signature line and parameter types render.
    const seg = [...bHost.querySelectorAll<HTMLButtonElement>(".ui-seg__item")].find((x) => x.textContent === "Function") as HTMLButtonElement;
    seg.click();
    const picker = bHost.querySelector<HTMLInputElement>('input[data-picker="true"]') as HTMLInputElement;
    type(picker, "ts.avg");
    picker.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await until(() => bHost.querySelector(".sqqb-composer__sig") !== null);
    // Suggestions popover stays open while typing in the picker.
    type(picker, "xs.z");
    await until(() => document.querySelector(".sqq-suggest__label") !== null);
    const r = mountSqqReference(rHost, env);
    await until(() => rHost.querySelector(".sqqr__list .ui-table") !== null);
    r.show("members");
    await until(() => rHost.querySelector(".sqqr__dataset-title") !== null);
    const { missing, unmatched } = audit(ellipsisSelectors(sqqCss));
    expect(missing).toEqual([]);
    expect(unmatched).toEqual([]);
    b.unmount();
    r.unmount();
  });
});
