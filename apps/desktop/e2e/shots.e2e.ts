// UI 2.0 captures and chrome comparison (SPEC-0020 §6 `e2e:shots`). For each screen it captures the
// app (`?demo=1&screen=NN`) into docs/screenshots/ui-2.0/spec-0020/, captures the live prototype in
// the same session with identical clips and masked panel bodies, writes the prototype regions as
// the baselines under test-results/ and compares every chrome region with Playwright's comparator
// (maxDiffPixelRatio 0.02). docs/design/** is only read.
import * as fs from "node:fs";
import * as path from "node:path";
import { type Page, expect, test } from "@playwright/test";
import { SHOTS, type ShotSpec } from "./shots.map";

const REPO = path.resolve(process.cwd(), "../..");
const OUT_DIR = path.join(REPO, "docs", "screenshots", "ui-2.0", "spec-0020");
const PROTO_DIR = path.join(REPO, "docs", "design", "ui-2.0", "screens");
const BASELINE_DIR = path.join(process.cwd(), "test-results", "baselines");
const MASK = "#ff00ff";

interface Region {
  readonly name: string;
  readonly clip: { x: number; y: number; width: number; height: number };
}

async function settle(page: Page): Promise<void> {
  await page.evaluate(() => document.fonts.ready);
  await page.waitForTimeout(300);
}

async function headerRegions(page: Page, selector: string): Promise<Region[]> {
  if (selector === "") return [];
  const boxes = await page.locator(selector).evaluateAll((els) =>
    els.map((e) => {
      const r = e.getBoundingClientRect();
      const label = e.querySelector(".panel__chip")?.textContent ?? e.querySelector(".panel__title")?.textContent ?? "panel";
      return { x: Math.round(r.x), y: Math.round(r.y), width: Math.round(r.width), height: Math.round(r.height), label };
    }),
  );
  const hidden = boxes.filter((b) => b.width <= 0 || b.height <= 0);
  if (hidden.length > 0) console.log(`  skipped ${hidden.length} unrendered header(s): ${hidden.map((b) => b.label).join(", ")}`);
  return boxes.filter((b) => b.width > 0 && b.height > 0).map((b, i) => ({
    name: `header-${String(i).padStart(2, "0")}-${b.label.replace(/[^A-Za-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 24)}`,
    clip: { x: b.x, y: b.y, width: b.width, height: b.height },
  }));
}

for (const shot of SHOTS) {
  test(`capture ${shot.id}-${shot.name}`, async ({ browser }) => {
    const ctx = await browser.newContext({ viewport: { width: shot.width, height: shot.height }, deviceScaleFactor: 1 });
    const page = await ctx.newPage();
    const errors: string[] = [];
    page.on("pageerror", (e) => errors.push(String(e)));
    page.on("console", (m) => {
      if (m.type() === "error") errors.push(m.text());
    });
    await page.goto(shot.url);
    await settle(page);
    fs.mkdirSync(OUT_DIR, { recursive: true });
    const file = path.join(OUT_DIR, `${shot.id}-${shot.name}-${shot.width}x${shot.height}.png`);
    await page.screenshot({ path: file });
    console.log(`saved ${path.relative(REPO, file)}`);
    expect(errors).toEqual([]);
    if (shot.prototype === undefined) {
      await ctx.close();
      return;
    }
    await compare(page, shot);
    await ctx.close();
  });
}

async function compare(page: Page, shot: ShotSpec): Promise<void> {
  const W = shot.width;
  const H = shot.height;
  const regions: Region[] = [
    { name: "titlebar", clip: { x: 0, y: 0, width: W, height: 32 } },
    ...(shot.toolbar ? [{ name: "toolbar", clip: { x: 0, y: 32, width: W, height: 28 } }] : []),
    { name: "statusbar", clip: { x: 0, y: H - 20, width: W, height: 20 } },
    ...(await headerRegions(page, shot.appHeaders)),
  ];
  const appMask = shot.appMask === "" ? [] : [page.locator(shot.appMask)];
  const app = new Map<string, Buffer>();
  for (const r of regions) {
    app.set(r.name, await page.screenshot({ clip: r.clip, mask: appMask, maskColor: MASK, animations: "disabled" }));
  }
  // Live prototype in the same session, identical clips.
  await page.goto(`file:///${path.join(PROTO_DIR, shot.prototype ?? "").split(path.sep).join("/")}`);
  await settle(page);
  const protoMask = shot.protoMask === "" ? [] : [page.locator(shot.protoMask)];
  fs.mkdirSync(BASELINE_DIR, { recursive: true });
  const results: string[] = [];
  let failures = 0;
  for (const r of regions) {
    const key = `${shot.id}-${shot.name}-${r.name}.png`;
    const base = await page.screenshot({ clip: r.clip, mask: protoMask, maskColor: MASK, animations: "disabled" });
    fs.writeFileSync(path.join(BASELINE_DIR, key), base);
    // Exact numbers first (a zero-tolerance probe reports the differing pixel count), then the gate.
    let measured = "0 px, ratio 0.0000";
    try {
      expect(app.get(r.name)).toMatchSnapshot(key, { maxDiffPixels: 0 });
    } catch (e) {
      const m = /(\d+) pixels \(ratio ([0-9.]+)/.exec(String(e));
      measured = m !== null ? `${m[1]} px, ratio ${(Number(m[1]) / (r.clip.width * r.clip.height)).toFixed(4)}` : "differs (size)";
    }
    try {
      expect(app.get(r.name)).toMatchSnapshot(key, { maxDiffPixelRatio: 0.02 });
      results.push(`  ok   ${key}  ${measured}`);
    } catch {
      failures += 1;
      results.push(`  DIFF ${key}  ${measured}`);
    }
  }
  console.log(`regions ${shot.id}-${shot.name}: ${regions.length - failures}/${regions.length} within 0.02\n${results.join("\n")}`);
  expect(failures, `${failures} chrome regions differ from the prototype by more than 2%`).toBe(0);
}
