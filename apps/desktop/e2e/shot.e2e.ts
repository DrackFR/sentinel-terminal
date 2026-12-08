// Guarded single capture (SPEC-0020 §4.14, PersonalBB P-29 (semantics)): one function through the
// only capture entry point `?demo=1&fn=`. The capture runs only when SENTINEL_SHOT_FN is set; the
// guard self-tests always run.
import * as fs from "node:fs";
import * as path from "node:path";
import { expect, test } from "@playwright/test";
import { REPO_ROOT, assertShotTarget } from "./shot-guard";

const BASE = "http://127.0.0.1:4173";

test.describe("shot guards", () => {
  test("refuses port 1420", () => {
    expect(() => assertShotTarget("http://127.0.0.1:1420", "/?demo=1&fn=AAPL%20DES", "docs/screenshots/x.png")).toThrow(/guard \(a\)/);
  });
  test("refuses a URL without demo=1", () => {
    expect(() => assertShotTarget(BASE, "/?fn=AAPL%20DES", "docs/screenshots/x.png")).toThrow(/guard \(b\)/);
  });
  test("refuses an output under docs/design", () => {
    expect(() => assertShotTarget(BASE, "/?demo=1&fn=AAPL%20DES", "docs/design/ui-2.0/png/04-des.png")).toThrow(/guard \(c\)/);
  });
  test("refuses a non-local host", () => {
    expect(() => assertShotTarget("http://example.org:4173", "/?demo=1", "docs/screenshots/x.png")).toThrow(/guard \(a\)/);
  });
});

test("guarded capture of SENTINEL_SHOT_FN", async ({ browser }) => {
  const fn = process.env["SENTINEL_SHOT_FN"];
  test.skip(fn === undefined || fn === "", "SENTINEL_SHOT_FN is not set");
  const out = process.env["SENTINEL_SHOT_OUT"] ?? "";
  const w = Number(process.env["SENTINEL_SHOT_W"] ?? 1920);
  const h = Number(process.env["SENTINEL_SHOT_H"] ?? 1080);
  const url = `/?demo=1&fn=${encodeURIComponent(fn ?? "")}`;
  assertShotTarget(BASE, url, out); // (a)-(c) before any navigation or write
  // (e) fresh state: a new context per run.
  const ctx = await browser.newContext({ viewport: { width: w, height: h }, deviceScaleFactor: 1 });
  const page = await ctx.newPage();
  const errors = new Set<string>();
  page.on("pageerror", (e) => errors.add(String(e)));
  page.on("console", (m) => {
    if (m.type() === "error") errors.add(m.text());
  });
  await page.goto(BASE + url);
  await page.evaluate(() => document.fonts.ready);
  // (d) demo confirmed.
  await expect(page.locator(".tb-conn__label")).toHaveText("Demo");
  await page.locator(".panel .panel__chip").first().waitFor({ timeout: 10_000 });
  await page.waitForFunction(() => document.querySelector(".panel__body [data-busy]") === null, undefined, { timeout: 10_000 });
  const click = process.env["SENTINEL_SHOT_CLICK"];
  if (click !== undefined && click !== "") await page.click(click);
  if (errors.size > 0) {
    throw new Error(`page errors:\n${[...errors].slice(0, 12).join("\n")}`);
  }
  const abs = path.isAbsolute(out) ? out : path.resolve(REPO_ROOT, out);
  fs.mkdirSync(path.dirname(abs), { recursive: true });
  await page.screenshot({ path: abs });
  console.log(`saved ${abs}`);
  await ctx.close();
});
