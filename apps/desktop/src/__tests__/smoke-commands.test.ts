// @vitest-environment jsdom
// SPEC-0020 §4.14 layer 1 (Amendment A1, PersonalBB P-29 (semantics)): the jsdom smoke gate opens
// EVERY catalog command through the picker path and the command-line path on a fresh mock shell
// and fails on any error log, mount failure, empty body, missing badge or missing help.
import { afterEach, describe, expect, it } from "vitest";
import { type AssetClass, COMMANDS, type CommandSpec } from "../command-bar/catalog";
import { buildRegistry } from "../registry/bootstrap";
import { panelSpecFromCatalog } from "../shell/AddComponentPicker";
import { createMemoryPersistence } from "../shell/persistence";
import { Shell } from "../shell/Shell";
import { clearLogs, recentLogs } from "../telemetry/logger";

/** Test-local symbol per asset class for the line path. */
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

let shell: Shell | undefined;
afterEach(() => {
  shell?.destroy();
  shell = undefined;
});

function freshShell(): { shell: Shell; root: HTMLElement } {
  document.body.replaceChildren();
  const root = document.createElement("div");
  document.body.append(root);
  shell = new Shell(root, {
    registry: buildRegistry({}, {}),
    persistence: createMemoryPersistence(),
    clock: false,
    autosave: false,
    raf: (cb) => {
      cb(0);
      return 0;
    },
  });
  return { shell, root };
}

/** Returns the problems found on the single open panel. */
function inspect(s: Shell, root: HTMLElement, c: CommandSpec, invoked: string): string[] {
  const problems: string[] = [];
  const panels = s.layout.panels;
  if (panels.length !== 1) problems.push(`${panels.length} panels`);
  const el = root.querySelector<HTMLElement>(".panel");
  if (el === null) return [...problems, "no panel element"];
  const isWs = c.code === "WS";
  const chip = el.querySelector(".panel__chip")?.textContent ?? "";
  if (!isWs && chip !== invoked) problems.push(`chip ${chip}`);
  const body = el.querySelector<HTMLElement>(".panel__body");
  const filled = body !== null && ((body.textContent ?? "").trim() !== "" || body.querySelector("canvas, svg, [role='table']") !== null);
  if (!filled) problems.push("empty body");
  if (el.querySelector(".panel__failed") !== null) problems.push("mount failure");
  if (!isWs && el.querySelector(".freshness-badge") === null) problems.push("no freshness badge");
  if (isWs && el.querySelector(".freshness-badge") !== null) problems.push("WS has a badge");
  s.openHelp();
  const help = root.querySelector(".help-modal")?.textContent ?? "";
  if (!help.includes(c.title)) problems.push("help without the catalog title");
  s.closeHelp();
  const errors = recentLogs().filter((r) => r.level === "error");
  if (errors.length > 0) problems.push(`errors: ${errors.map((r) => r.message).join("; ")}`);
  for (const w of recentLogs().filter((r) => r.level === "warn")) {
    process.stdout.write(`warn ${c.code}: ${w.message}\n`);
  }
  return problems;
}

async function flush(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
}

describe("smoke gate: every catalog command opens (A1, P-29)", () => {
  it("opens every command through the picker path and the line path", async () => {
    const t0 = performance.now();
    const failures: string[] = [];
    const openedPicker = new Set<string>();
    const openedLine = new Set<string>();
    for (const c of COMMANDS) {
      // Picker path: no symbol needed.
      clearLogs();
      let h = freshShell();
      h.shell.layout.openPanel(panelSpecFromCatalog(c));
      await flush();
      let p = inspect(h.shell, h.root, c, c.code);
      if (p.length === 0) openedPicker.add(c.code);
      else failures.push(`picker ${c.code}: ${p.join(", ")}`);
      h.shell.destroy();

      // Line path.
      clearLogs();
      h = freshShell();
      const line = smokeLine(c);
      const err = h.shell.executeInput(line);
      await flush();
      if (err !== undefined) {
        failures.push(`line "${line}": ${err}`);
        continue;
      }
      p = inspect(h.shell, h.root, c, c.code);
      if (p.length === 0) openedLine.add(c.code);
      else failures.push(`line "${line}": ${p.join(", ")}`);
    }
    const ms = performance.now() - t0;
    process.stdout.write(`smoke: ${openedPicker.size}/${COMMANDS.length} commands opened (picker path)\n`);
    process.stdout.write(`smoke: ${openedLine.size}/${COMMANDS.length} commands opened (line path)\n`);
    process.stdout.write(`smoke: ${Math.min(openedPicker.size, openedLine.size)}/${COMMANDS.length} commands opened in ${Math.round(ms)} ms\n`);
    expect(failures).toEqual([]);
    expect(openedPicker.size).toBe(COMMANDS.length);
    expect(openedLine.size).toBe(COMMANDS.length);
    expect(ms).toBeLessThan(20_000);
  }, 60_000);

  it("fails loudly for a command whose classes have no smoke symbol", () => {
    const fake: CommandSpec = { ...COMMANDS[0]!, code: "ZZZ", scope: "security", assetClasses: ["PM"] };
    expect(() => smokeLine(fake)).toThrow("no smoke line for ZZZ");
  });
});
