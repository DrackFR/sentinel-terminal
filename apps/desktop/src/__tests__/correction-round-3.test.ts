// @vitest-environment jsdom
// Regression tests for the round-3 reviewer probes: parser-consistent completion (spec 4.2),
// pre-unmount mount invalidation (D5), freshness reset on undo/redo identity changes (D5),
// and verified-only live identity (S4/D2).
import { afterEach, describe, expect, it, vi } from "vitest";
import { COMMANDS, asciiUpper } from "../command-bar/catalog";
import { mockIdentityResolver, planCommand } from "../command-bar/dispatcher";
import { commandPosition, parseCommandInput } from "../command-bar/parser";
import { analyzeInput, suggest } from "../command-bar/search";
import { mockFigi } from "../command-bar/symbols";
import { buildRegistry } from "../registry/bootstrap";
import type { DataHubClient, WidgetMountContext, WidgetRegistration } from "../registry/contracts";
import type { FreshnessMeta } from "../shell/FreshnessBadge";
import { LayoutManager } from "../shell/layout";
import { type Harness, makeShell } from "./ui-helpers";

let h: Harness | undefined;
afterEach(() => {
  h?.destroy();
  h = undefined;
  vi.useRealTimers();
});

const badge = (root: HTMLElement): HTMLElement | null => root.querySelector<HTMLElement>(".panel__header .freshness-badge");
const fresh = (code: FreshnessMeta["code"], sourceProvider = "t", ageMs = 1_000): FreshnessMeta => ({
  code,
  sourceProvider,
  updatedAtUtc: new Date(Date.now() - ageMs).toISOString(),
});
const tick = async (): Promise<void> => {
  await Promise.resolve();
  await Promise.resolve();
};

interface Sub {
  topic: string;
  cb: (b: ArrayBuffer, m: FreshnessMeta) => void;
  unsubscribed: boolean;
}
/** Real-client stub: what `src/ipc/index.ts` exporting `createDataHubClient` would hand the registry. */
function stubClient(): { client: DataHubClient; subs: Sub[] } {
  const subs: Sub[] = [];
  const client: DataHubClient = {
    subscribeTopic(topic, cb) {
      const sub: Sub = { topic, cb, unsubscribed: false };
      subs.push(sub);
      return Promise.resolve(() => {
        sub.unsubscribed = true;
        return Promise.resolve();
      });
    },
    queryArrowBatch: () => Promise.resolve(new ArrayBuffer(0)),
    executeControlCommand: <T>() => Promise.resolve(undefined as T),
  };
  return { client, subs };
}
/** Same module-map shape Vite's eager `import.meta.glob` yields when src/ipc + src/widgets exist. */
const realRegistry = (client: DataHubClient, widgets: WidgetRegistration[] = []) =>
  buildRegistry({ "../ipc/index.ts": { createDataHubClient: () => client } }, { "../widgets/index.ts": { WIDGET_REGISTRATIONS: widgets } });

// Canonical FIGIs as a verified resolver would supply them (deliberately not mockFigi output).
const FIGI_AAPL = "BBG000B9XRY4";
const FIGI_MSFT = "BBG000BPH459";

/** Parse projection that Tab / accept must preserve: canonical command, invokedCode, modifier(s). */
function projection(text: string): unknown {
  const r = parseCommandInput(text);
  if (!r.ok) return { ok: false, code: r.code };
  const v = r.value;
  switch (v.kind) {
    case "security":
      return { kind: v.kind, symbol: v.symbol, exchange: v.exchange, assetClass: v.assetClass, command: v.command.code, invokedCode: v.invokedCode, modifier: v.modifier };
    case "global":
      return { kind: v.kind, command: v.command.code, invokedCode: v.invokedCode, modifier: v.modifier };
    case "dot":
      return { kind: v.kind, name: v.name, args: v.args };
    case "copilot":
      return { kind: v.kind, prefix: v.prefix, query: v.query };
  }
}

describe("item 1: completion segment follows the parser's command position (spec 4.2)", () => {
  it("`BTC PERP ` (committed HYPE alias per the Tech Lead ruling) offers no suggestions", () => {
    expect(analyzeInput("BTC PERP ").segment).toBe("modifier");
    expect(suggest("BTC PERP ")).toEqual([]);
    expect(suggest("BTC PERP ", 216)).toEqual([]);
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    h.shell.commandBar.setValue("BTC PERP ");
    expect(h.root.querySelectorAll(".command-bar__item")).toHaveLength(0);
    // The explicit class form still parses and is equally committed.
    expect(parseCommandInput("BTC PERP HYPE")).toMatchObject({ ok: true, value: { assetClass: "PERP", command: { code: "HYPE" }, invokedCode: "HYPE" } });
    expect(suggest("BTC PERP HYPE ")).toEqual([]);
  });

  it("`BTC PERP hyp` + Tab is a no-op; Enter executes HYPE with invokedCode PERP and modifier HYP (per the parser)", () => {
    expect(parseCommandInput("BTC PERP hyp")).toMatchObject({ ok: true, value: { command: { code: "HYPE" }, invokedCode: "PERP", modifier: "HYP" } });
    expect(analyzeInput("BTC PERP hyp").segment).toBe("modifier");
    expect(suggest("BTC PERP hyp")).toEqual([]);
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    h.shell.commandBar.setValue("BTC PERP hyp");
    h.key({ key: "Tab" });
    expect(h.shell.commandBar.value).toBe("BTC PERP hyp");
    h.key({ key: "ArrowDown" });
    h.key({ key: "Tab" });
    expect(h.shell.commandBar.value).toBe("BTC PERP hyp");
    h.key({ key: "Enter" });
    expect(h.shell.layout.panels).toHaveLength(1);
    expect(h.shell.layout.panels[0]).toMatchObject({ commandCode: "HYPE", invokedCode: "PERP", modifier: "HYP", symbol: "BTC" });
  });

  it("kept behaviour: `AAPL EQ ` completes the command with class context; committed / free-form lines stay put", () => {
    expect(analyzeInput("AAPL EQ ")).toMatchObject({ segment: "command", assetClass: "EQ", commandQuery: "" });
    expect(analyzeInput("AAPL EQ de")).toMatchObject({ segment: "command", assetClass: "EQ", commandQuery: "de" });
    expect(analyzeInput("BTC PERP g")).toMatchObject({ segment: "command", assetClass: "PERP", commandQuery: "g" });
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    h.shell.commandBar.setValue("AAPL EQ ");
    h.key({ key: "Tab" });
    expect(h.shell.commandBar.value).toMatch(/^AAPL EQ \S+$/);
    for (const text of ["AAPL EQ G ", "?x ", ".VOL ", "MOST "]) {
      h.shell.commandBar.setValue(text);
      expect(h.shell.commandBar.currentSuggestions, text).toHaveLength(0);
      h.key({ key: "Tab" });
      expect(h.shell.commandBar.value, text).toBe(text);
    }
  });

  it("property: on committed inputs Tab / accept never changes the parse (command, invokedCode, modifier)", () => {
    const committed = new Set<string>([
      "BTC PERP ", "BTC PERP hyp", "btc perp hyp", "BTC PERP x1", "BTC PERP HYPE ", "BTC PERP HYPE 1d", "AAPL EQ G ", "AAPL EQ G 5",
      "AAPL GIP5 ", "AAPL GIP5 1y", "AAPL DIV ", "AAPL DIV q", "SMFT3 B3 EQ DES ", "PETR4 B3 OWN 2024", "EURUSD CUR FX ", "US10Y BND GC 10y",
      "AAPL US EQ G 5y", "NVDA G 5Y", "MOST ", "MOST us", "ECO ", "eco cpi", "GIP5 ", "AAPL HELP ", "AAPL G 1 2", "?x ", ".VOL ",
    ]);
    for (const cmd of COMMANDS) {
      for (const tok of [cmd.code, ...cmd.aliases]) {
        if (cmd.scope !== "security") {
          committed.add(`${tok} `).add(`${tok.toLowerCase()} m1`);
        }
        if (cmd.scope !== "global") {
          committed.add(`AAPL ${tok} `).add(`aapl ${tok.toLowerCase()} 5y`);
          for (const ac of cmd.assetClasses.slice(0, 3)) committed.add(`SYM ${ac} ${tok} `).add(`SYM ${ac} ${tok} m2`);
        }
        committed.add(`BTC PERP ${tok} z`);
      }
    }
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    let checked = 0;
    for (const text of committed) {
      const before = projection(text);
      // Programmatic accept of every offered suggestion (there must be none) ...
      for (const s of suggest(text, 216)) {
        expect(projection(h.shell.commandBar.completionFor(s)), `${text} accept ${JSON.stringify(s)}`).toEqual(before);
      }
      // ... and the keyboard paths.
      h.shell.commandBar.setValue(text);
      expect(h.shell.commandBar.currentSuggestions, text).toHaveLength(0);
      h.key({ key: "Tab" });
      h.key({ key: "ArrowDown" });
      h.key({ key: "Tab" });
      expect(h.shell.commandBar.value, text).toBe(text);
      expect(projection(h.shell.commandBar.value), text).toEqual(before);
      checked += 1;
    }
    expect(checked).toBeGreaterThan(300);
  });

  it("invariant: commandPosition is the parser's own command token (the one reported as invokedCode)", () => {
    let n = 0;
    for (const cmd of COMMANDS) {
      for (const tok of [cmd.code, ...cmd.aliases]) {
        for (const text of [`${tok} x`, `AAPL ${tok} 5y`, `BTC PERP ${tok}`, `BTC PERP ${tok} z`, `SMFT3 B3 ${cmd.assetClasses[0] ?? "EQ"} ${tok}`]) {
          const r = parseCommandInput(text);
          if (!r.ok || (r.value.kind !== "security" && r.value.kind !== "global")) continue;
          const tokens = text.split(" ");
          expect(asciiUpper(tokens[commandPosition(tokens).index] ?? ""), text).toBe(r.value.invokedCode);
          n += 1;
        }
      }
    }
    expect(n).toBeGreaterThan(150);
  });

  it("property: `BTC PERP <prefix>` for every command / alias prefix: Tab never changes a successful parse", () => {
    h = makeShell();
    h.key({ key: "k", ctrlKey: true });
    let ok = 0;
    for (const cmd of COMMANDS) {
      for (const tok of [cmd.code, ...cmd.aliases]) {
        for (let i = 1; i <= tok.length; i += 1) {
          const text = `BTC PERP ${tok.slice(0, i).toLowerCase()}`;
          const before = parseCommandInput(text);
          if (!before.ok) continue;
          ok += 1;
          h.shell.commandBar.setValue(text);
          h.key({ key: "Tab" });
          expect(projection(h.shell.commandBar.value), text).toEqual(projection(text));
        }
      }
    }
    expect(ok).toBeGreaterThan(100);
  });
});

describe("item 2: the outgoing mount is invalidated before unmount() (D5 provenance)", () => {
  function noisyWidget(log: string[]): WidgetRegistration {
    return {
      codes: ["DES"],
      title: "noisy",
      supportedAssetClasses: [],
      mount(_c, ctx) {
        log.push(`mount ${ctx.symbolDisplay ?? "-"}`);
        return {
          unmount() {
            log.push(`unmount ${ctx.symbolDisplay ?? "-"}`);
            // Reports its last (old identity) freshness synchronously while unmounting.
            ctx.onFreshnessChange(fresh("A", `old-${ctx.symbolDisplay ?? "-"}`));
            ctx.onNavigateSymbol(FIGI_AAPL, "AAPL");
          },
          setVisible() {},
        };
      },
    };
  }

  it("a widget reporting A from inside unmount() never badges the new identity (remount on identity change)", () => {
    const log: string[] = [];
    h = makeShell("32:9", { registry: realRegistry(stubClient().client, [noisyWidget(log)]) });
    h.open("AAPL DES");
    const id = h.shell.layout.panels[0]!.id;
    h.shell.layout.setSymbol(id, FIGI_AAPL, "AAPL");
    h.shell.layout.setFreshness(id, fresh("A", "aapl-batch"));
    expect(badge(h.root)?.dataset["code"]).toBe("A");
    const spy = vi.spyOn(h.shell.layout, "setFreshness");
    const nav = vi.spyOn(h.shell.layout, "setSymbol");
    h.shell.layout.setSymbol(id, FIGI_MSFT, "MSFT");
    expect(log.slice(-2)).toEqual(["unmount AAPL", "mount MSFT"]);
    expect(spy).not.toHaveBeenCalled();
    expect(nav).toHaveBeenCalledTimes(1); // only the test's own call
    expect(h.shell.layout.panels[0]).toMatchObject({ symbol: "MSFT", figi: FIGI_MSFT });
    expect(h.shell.layout.panels[0]!.freshness).toMatchObject({ code: "STALE", sourceProvider: "pending" });
    expect(badge(h.root)?.dataset["code"]).toBe("STALE");
    expect(badge(h.root)?.title).not.toContain("old-AAPL");
  });

  it("callbacks fired while unmounting for a non-identity remount (group change) are ignored too", () => {
    const log: string[] = [];
    h = makeShell("32:9", { registry: realRegistry(stubClient().client, [noisyWidget(log)]) });
    h.open("AAPL DES");
    const id = h.shell.layout.panels[0]!.id;
    const spy = vi.spyOn(h.shell.layout, "setFreshness");
    h.shell.layout.setGroup(id, "B");
    expect(log).toEqual(["mount AAPL", "unmount AAPL", "mount AAPL"]);
    expect(spy).not.toHaveBeenCalled();
    expect(h.shell.layout.panels[0]!.freshness.code).toBe("STALE");
  });

  it("the same during dispose: close and shell teardown ignore unmount-time callbacks", () => {
    const log: string[] = [];
    h = makeShell("32:9", { registry: realRegistry(stubClient().client, [noisyWidget(log)]) });
    h.open("AAPL DES");
    h.open("MSFT DES");
    const [a, b] = h.shell.layout.panels;
    const spy = vi.spyOn(h.shell.layout, "setFreshness");
    const nav = vi.spyOn(h.shell.layout, "setSymbol");
    h.shell.layout.closePanel(b!.id); // dispose -> unmount fires A + navigate
    expect(log).toContain("unmount MSFT");
    expect(spy).not.toHaveBeenCalled();
    expect(nav).not.toHaveBeenCalled();
    h.shell.destroy(); // disposes the remaining view while its panel is still in the layout
    expect(log).toContain("unmount AAPL");
    expect(spy).not.toHaveBeenCalled();
    expect(nav).not.toHaveBeenCalled();
    expect(h.shell.layout.getPanel(a!.id)).toMatchObject({ symbol: "AAPL", freshness: { code: "STALE", sourceProvider: "pending" } });
  });
});

describe("item 3: undo / redo reset freshness when the data identity changes (D5)", () => {
  it("LayoutManager: undo across an identity change is pending; same identity keeps the current badge; redo is symmetric", () => {
    const m = new LayoutManager({ preset: "32:9" });
    const p = m.openPanel({ commandCode: "DES", title: "AAPL DES", symbol: "AAPL", figi: FIGI_AAPL, freshness: fresh("A", "aapl") })!;
    m.setFreshness(p.id, fresh("A", "aapl"));
    m.setSymbol(p.id, FIGI_MSFT, "MSFT");
    expect(m.getPanel(p.id)?.freshness.code).toBe("STALE");
    m.setFreshness(p.id, fresh("A", "msft"));
    expect(m.undo()).toBe(true); // back to AAPL: the snapshot's AAPL `A` must not come back
    expect(m.getPanel(p.id)).toMatchObject({ symbol: "AAPL", figi: FIGI_AAPL, freshness: { code: "STALE", sourceProvider: "pending" } });
    m.setFreshness(p.id, fresh("A", "aapl-2"));
    expect(m.redo()).toBe(true); // forward to MSFT: the snapshot's MSFT `A` must not come back
    expect(m.getPanel(p.id)).toMatchObject({ symbol: "MSFT", figi: FIGI_MSFT, freshness: { code: "STALE", sourceProvider: "pending" } });
    // Identity-preserving undo/redo keeps the CURRENT badge (not the snapshot's).
    m.setFreshness(p.id, fresh("A", "msft-old"));
    m.resizePanel(p.id, "left");
    m.setFreshness(p.id, fresh("L", "msft-new", 5 * 60_000));
    m.undo();
    expect(m.getPanel(p.id)?.freshness).toMatchObject({ code: "L", sourceProvider: "msft-new" });
    m.redo();
    expect(m.getPanel(p.id)?.freshness).toMatchObject({ code: "L", sourceProvider: "msft-new" });
    expect(m.redo()).toBe(false);
  });

  it("UI: Ctrl+Z across AAPL -> MSFT shows pending until the new AAPL subscription delivers; Ctrl+Shift+Z mirrors it", async () => {
    const { client, subs } = stubClient();
    h = makeShell("32:9", { registry: realRegistry(client) });
    h.open("AAPL DES");
    const id = h.shell.layout.panels[0]!.id;
    h.shell.layout.setSymbol(id, FIGI_AAPL, "AAPL");
    await tick();
    subs[0]!.cb(new ArrayBuffer(0), fresh("A", "aapl"));
    expect(badge(h.root)?.dataset["code"]).toBe("A");
    h.shell.layout.setSymbol(id, FIGI_MSFT, "MSFT");
    await tick();
    subs[1]!.cb(new ArrayBuffer(0), fresh("A", "msft"));
    expect(badge(h.root)?.dataset["code"]).toBe("A");

    const undo = h.key({ key: "z", ctrlKey: true });
    expect(undo.defaultPrevented).toBe(true);
    expect(h.shell.layout.panels[0]).toMatchObject({ symbol: "AAPL", figi: FIGI_AAPL });
    expect(badge(h.root)?.dataset["code"]).toBe("STALE");
    await tick();
    subs[1]!.cb(new ArrayBuffer(0), fresh("A", "msft-late")); // late MSFT batch: ignored
    expect(badge(h.root)?.dataset["code"]).toBe("STALE");
    expect(subs[2]!.topic).toBe(`market:quote:${FIGI_AAPL}`);
    subs[2]!.cb(new ArrayBuffer(0), fresh("A", "aapl-new"));
    expect(badge(h.root)?.dataset["code"]).toBe("A");

    const redo = h.key({ key: "Z", ctrlKey: true, shiftKey: true });
    expect(redo.defaultPrevented).toBe(true);
    expect(h.shell.layout.panels[0]).toMatchObject({ symbol: "MSFT", figi: FIGI_MSFT });
    expect(badge(h.root)?.dataset["code"]).toBe("STALE");
    await tick();
    subs[2]!.cb(new ArrayBuffer(0), fresh("A", "aapl-late"));
    expect(badge(h.root)?.dataset["code"]).toBe("STALE");
    expect(subs[3]!.topic).toBe(`market:quote:${FIGI_MSFT}`);
    subs[3]!.cb(new ArrayBuffer(0), fresh("A", "msft-new"));
    expect(badge(h.root)?.dataset["code"]).toBe("A");
  });

  it("UI: undo / redo of a layout-only change keeps the identity and the badge", async () => {
    const { client, subs } = stubClient();
    h = makeShell("32:9", { registry: realRegistry(client) });
    h.open("AAPL DES");
    h.open("MOST");
    const id = h.shell.layout.panels[0]!.id;
    h.shell.layout.setSymbol(id, FIGI_AAPL, "AAPL");
    await tick();
    subs[0]!.cb(new ArrayBuffer(0), fresh("A", "aapl"));
    h.shell.layout.focus(id);
    h.key({ key: "ArrowLeft", altKey: true }); // resize: layout-only change
    h.key({ key: "z", ctrlKey: true });
    expect(badge(h.root)?.dataset["code"]).toBe("A");
    expect(h.shell.layout.getPanel(id)?.freshness.sourceProvider).toBe("aapl");
    h.key({ key: "Z", ctrlKey: true, shiftKey: true });
    expect(badge(h.root)?.dataset["code"]).toBe("A");
    expect(subs).toHaveLength(1); // no remount, no resubscribe
    expect(subs[0]!.unsubscribed).toBe(false);
  });

  it("a new change clears the redo history; undo of a close re-creates the panel as pending", () => {
    const m = new LayoutManager({ preset: "32:9" });
    const p = m.openPanel({ commandCode: "DES", title: "AAPL DES", symbol: "AAPL", figi: FIGI_AAPL, freshness: fresh("A") })!;
    m.closePanel(p.id);
    expect(m.undo()).toBe(true);
    expect(m.getPanel(p.id)?.freshness).toMatchObject({ code: "STALE", sourceProvider: "pending" });
    expect(m.redoDepth).toBe(1);
    expect(m.resizePanel(p.id, "left")).toBe(true); // a new layout change
    expect(m.redoDepth).toBe(0);
    expect(m.redo()).toBe(false);
  });
});

describe("item 4: live identity comes only from verified resolution (S4/D2)", () => {
  function capture(seen: WidgetMountContext[]): WidgetRegistration {
    return {
      codes: ["DES"],
      title: "des",
      supportedAssetClasses: [],
      mount(container, ctx) {
        seen.push(ctx);
        container.textContent = "DES widget";
        return { unmount() {}, setVisible() {} };
      },
    };
  }

  it("`AAPL DES` without verified resolution: zero live subscriptions and no synthetic canonicalFigi", async () => {
    const { client, subs } = stubClient();
    const seen: WidgetMountContext[] = [];
    h = makeShell("32:9", { registry: realRegistry(client, [capture(seen)]) });
    h.open("AAPL DES");
    h.open("AAPL G"); // no widget registered for G: placeholder path
    await tick();
    expect(subs).toHaveLength(0);
    expect(seen).toHaveLength(1);
    expect("canonicalFigi" in seen[0]!).toBe(false);
    expect(seen[0]).toMatchObject({ commandCode: "DES", invokedCode: "DES", symbolDisplay: "AAPL" });
    for (const p of h.shell.layout.panels) {
      expect(p.figi, p.title).toBeUndefined();
      expect(p.freshness, p.title).toMatchObject({ code: "STALE", sourceProvider: "pending" });
    }
    const text = h.root.textContent ?? "";
    expect(text).not.toContain(mockFigi("AAPL"));
    expect(h.root.querySelector(".placeholder")?.textContent).toContain("unresolved");
  });

  it("an unknown ticker makes zero subscriptions on the live path", async () => {
    const { client, subs } = stubClient();
    h = makeShell("32:9", { registry: realRegistry(client) });
    h.open("ZZQX DES");
    h.open("ZZQX US EQ G 5y");
    await tick();
    expect(subs).toHaveLength(0);
    expect(h.shell.layout.panels.every((p) => p.figi === undefined)).toBe(true);
  });

  it("a supplied canonical FIGI (frozen onNavigateSymbol path) subscribes to market:quote:<thatFIGI>", async () => {
    const { client, subs } = stubClient();
    const seen: WidgetMountContext[] = [];
    h = makeShell("32:9", { registry: realRegistry(client, [capture(seen)]) });
    h.open("AAPL DES");
    h.open("AAPL G");
    seen[0]!.onNavigateSymbol(FIGI_AAPL, "AAPL"); // widget-supplied canonical identity
    expect(seen[1]).toMatchObject({ canonicalFigi: FIGI_AAPL, symbolDisplay: "AAPL" });
    h.shell.layout.setSymbol(h.shell.layout.panels[1]!.id, FIGI_AAPL, "AAPL"); // placeholder panel
    await tick();
    expect(FIGI_AAPL).not.toBe(mockFigi("AAPL"));
    expect(subs.map((s) => s.topic)).toEqual([`market:quote:${FIGI_AAPL}`]);
  });

  it("the dispatcher never invents a FIGI by default; the mock path keeps its simulated FIGI and freshness", async () => {
    const live = planCommand("AAPL DES");
    expect(live.ok && live.spec.figi).toBeUndefined();
    const mock = planCommand("AAPL DES", mockIdentityResolver);
    expect(mock.ok && mock.spec).toMatchObject({ figi: mockFigi("AAPL"), exchange: "US", assetClass: "EQ" });
    const unknown = planCommand("ZZQX DES", mockIdentityResolver);
    expect(unknown.ok && unknown.spec.figi).toBe(mockFigi("ZZQX"));

    h = makeShell(); // mock DataHub
    h.open("AAPL DES");
    expect(h.shell.layout.panels[0]?.figi).toBe(mockFigi("AAPL"));
    await tick();
    expect(h.shell.layout.panels[0]?.freshness.code).toBe("A");
  });
});
