// Edge smoke (SPEC-0020 §4.14 layer 2, PersonalBB P-29 (semantics)): every catalog command opens
// through `?demo=1&fn=<line>` in a fresh browser context, with no page error, console error, empty
// body or mount failure. Demo/mock path only; the JSON report goes to the OS temp dir.
import * as fs from "node:fs";
import * as os from "node:os";
import * as path from "node:path";
import { type Browser, test } from "@playwright/test";
import { type AssetClass, COMMANDS, type CommandSpec } from "../src/command-bar/catalog";

const SMOKE_SYMBOL_BY_CLASS: readonly (readonly [AssetClass, string])[] = [
  ["EQ", "AAPL"],
  ["ETF", "SPY"],
  ["IDX", "SPX"],
  ["CUR", "EURUSD"],
  ["CMD", "XAUUSD"],
  ["FUT", "CL1"],
  ["BND", "US10Y"],
  ["CC", "BTC"],
];

function smokeLine(c: CommandSpec): string {
  if (c.scope === "global" || c.scope === "either") return c.code;
  const hit = SMOKE_SYMBOL_BY_CLASS.find(([cls]) => c.assetClasses.includes(cls));
  if (hit === undefined) throw new Error(`no smoke line for ${c.code}`);
  return `${hit[1]} ${c.code}`;
}

interface Result {
  readonly line: string;
  readonly ok: boolean;
  readonly problems: string[];
}

async function openOnce(browser: Browser, line: string): Promise<string[]> {
  const ctx = await browser.newContext();
  const page = await ctx.newPage();
  const problems: string[] = [];
  page.on("pageerror", (e) => problems.push(`pageerror ${String(e)}`));
  page.on("console", (m) => {
    if (m.type() === "error") problems.push(`console ${m.text()}`);
  });
  try {
    await page.goto(`/?demo=1&fn=${encodeURIComponent(line)}`);
    try {
      await page.locator(".panel .panel__chip, .panel--system").first().waitFor({ timeout: 10_000 });
      await page.waitForFunction(() => document.querySelector(".panel__body [data-busy]") === null, undefined, { timeout: 10_000 });
    } catch {
      problems.push("settle timeout or missing panel");
    }
    const state = await page.evaluate(() => {
      const body = document.querySelector<HTMLElement>(".panel .panel__body");
      const filled = body !== null && ((body.textContent ?? "").trim() !== "" || body.querySelector("canvas, svg, [role='table']") !== null);
      return { panels: document.querySelectorAll(".panel").length, filled, failed: document.querySelector(".panel__failed") !== null };
    });
    if (state.panels !== 1) problems.push(`${state.panels} panels`);
    if (!state.filled) problems.push("empty body");
    if (state.failed) problems.push("mount failure");
  } finally {
    await ctx.close();
  }
  return problems;
}

const CONCURRENCY = 4;

test("every catalog command opens in Edge (?demo=1&fn=)", async ({ browser }) => {
  test.setTimeout(600_000);
  const results: Result[] = [];
  const queue = [...COMMANDS];
  // Four lanes, each with a fresh context per command (one summary and one report for the run).
  const lane = async (): Promise<void> => {
    for (let c = queue.shift(); c !== undefined; c = queue.shift()) {
      const line = smokeLine(c);
      let problems: string[];
      try {
        problems = await openOnce(browser, line);
      } catch (e) {
        // A navigation that throws inside the harness (not in the app) is retried once.
        console.log(`harness: ${line}: ${String(e).split("\n")[0]}`);
        problems = await openOnce(browser, line);
      }
      const ok = problems.length === 0;
      console.log(ok ? `ok ${line}` : `FAIL ${line} ${problems.join(" | ")}`);
      results.push({ line, ok, problems });
    }
  };
  await Promise.all(Array.from({ length: CONCURRENCY }, lane));
  const ok = results.filter((r) => r.ok).length;
  console.log(`smoke: ${ok}/${results.length} passed`);
  fs.writeFileSync(path.join(os.tmpdir(), "sentinel-smoke-commands.json"), JSON.stringify(results, null, 2));
  if (ok !== COMMANDS.length) throw new Error(`${COMMANDS.length - ok} commands failed`);
});
