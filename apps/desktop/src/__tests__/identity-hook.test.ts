// @vitest-environment jsdom
// SPEC-0011 §4.5: live identity-resolution hook (D1, no undo entry), the layout.ts:515 and
// PanelView.ts:152 follow-ups, and widget-pack discovery.
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { buildRegistry, pickIdentityResolver, type ModuleMap, type Registry } from "../registry/bootstrap";
import type {
  CanonicalIdentity,
  DataHubClient,
  IdentityQuery,
  ResolveIdentityFn,
  WidgetMountContext,
  WidgetRegistration,
} from "../registry/contracts";
import { mockFreshness } from "../registry/mock-datahub";
import { LayoutManager } from "../shell/layout";
import { createMemoryPersistence } from "../shell/persistence";
import { Shell } from "../shell/Shell";
import { clearLogs, recentLogs } from "../telemetry/logger";

const liveHub: DataHubClient = {
  subscribeTopic: () => Promise.resolve(() => Promise.resolve()),
  queryArrowBatch: () => Promise.resolve(new ArrayBuffer(0)),
  executeControlCommand: <T>() => Promise.resolve(undefined as T),
};

const AAPL: CanonicalIdentity = {
  figi: "BBG000B9XRY4",
  symbolDisplay: "AAPL",
  exchange: "US",
  assetClass: "EQ",
  resolution: "deterministic_verified",
};

const warnings = () => recentLogs().filter((r) => r.level === "warn");

/** Resolver whose promises settle only when the test says so. */
function deferredResolver() {
  const queries: IdentityQuery[] = [];
  const settle: ((v: CanonicalIdentity | undefined) => void)[] = [];
  const fail: ((e: unknown) => void)[] = [];
  const fn: ResolveIdentityFn = (q) => {
    queries.push(q);
    return new Promise<CanonicalIdentity | undefined>((res, rej) => {
      settle.push(res);
      fail.push(rej);
    });
  };
  return { fn, queries, settle, fail };
}

const liveRegistry = (resolveIdentity: unknown, widgets: ModuleMap = {}): Registry =>
  buildRegistry({ "../ipc/index.ts": { createDataHubClient: () => liveHub, resolveIdentity } }, widgets);

let shell: Shell | undefined;
function mount(registry: Registry): Shell {
  document.body.replaceChildren();
  const root = document.createElement("div");
  document.body.append(root);
  // SPEC-0020: the workspace persists; tests start from an empty in-memory store.
  shell = new Shell(root, { registry, persistence: createMemoryPersistence(), clock: false, autosave: false });
  return shell;
}

beforeEach(() => clearLogs());
afterEach(() => {
  shell?.destroy();
  shell = undefined;
});

describe("1. pickIdentityResolver", () => {
  it("is silent when the export is absent", () => {
    expect(pickIdentityResolver({ "../ipc/index.ts": { createDataHubClient: () => liveHub } })).toBeUndefined();
    expect(pickIdentityResolver({})).toBeUndefined();
    expect(warnings()).toEqual([]);
  });

  it("warns once and returns undefined for a non-function export", () => {
    expect(pickIdentityResolver({ "../ipc/index.ts": { resolveIdentity: "nope" } })).toBeUndefined();
    const w = warnings();
    expect(w).toHaveLength(1);
    expect(w[0]?.message).toBe("ipc module resolveIdentity export is not a function; identity resolution disabled");
    expect(w[0]?.fields).toEqual({ module: "../ipc/index.ts" });
  });

  it("returns a function export", () => {
    const fn: ResolveIdentityFn = () => Promise.resolve(undefined);
    expect(pickIdentityResolver({ "../ipc/index.ts": { resolveIdentity: fn } })).toBe(fn);
  });
});

describe("2. wiring", () => {
  it("wires the resolver only next to a real DataHub", () => {
    const fn: ResolveIdentityFn = () => Promise.resolve(undefined);
    const live = liveRegistry(fn);
    expect(live.usingMockDataHub).toBe(false);
    expect(live.resolveIdentity).toBe(fn);

    // No real DataHub (missing factory): the resolver is never picked, and no extra warning.
    const mock = buildRegistry({ "../ipc/index.ts": { resolveIdentity: fn } }, {});
    expect(mock.usingMockDataHub).toBe(true);
    expect("resolveIdentity" in mock).toBe(false);
    expect(warnings().some((r) => r.message.includes("resolveIdentity"))).toBe(false);

    // Real DataHub without the optional export: property absent (exactOptionalPropertyTypes).
    expect("resolveIdentity" in liveRegistry(undefined)).toBe(false);
  });
});

describe("3-6. live identity resolution", () => {
  it("opens one unresolved panel with one undo entry, then applies the identity without another", async () => {
    const r = deferredResolver();
    const s = mount(liveRegistry(r.fn));
    expect(s.executeInput("AAPL US EQ DES")).toBeUndefined();
    const panel = s.layout.panels[0];
    expect(s.layout.panels).toHaveLength(1);
    expect(panel?.figi).toBeUndefined(); // no FIGI is ever invented on the live path
    expect(s.layout.undoDepth).toBe(1);
    expect(r.queries).toEqual([{ symbol: "AAPL", exchange: "US", assetClass: "EQ" }]);

    r.settle[0]?.({ ...AAPL, exchange: "XNAS" });
    await s.whenIdentityResolved();
    expect(s.layout.panels[0]).toMatchObject({ symbol: "AAPL", figi: "BBG000B9XRY4", exchange: "XNAS", assetClass: "EQ" });
    expect(s.layout.undoDepth).toBe(1);

    expect(s.layout.undo()).toBe(true);
    expect(s.layout.panels).toHaveLength(0);
  });

  it("falls back to the typed exchange / asset class when the identity omits them", async () => {
    const r = deferredResolver();
    const s = mount(liveRegistry(r.fn));
    s.executeInput("AAPL US EQ DES");
    r.settle[0]?.({ figi: "BBG000B9XRY4", symbolDisplay: "AAPL", resolution: "canonical_input" });
    await s.whenIdentityResolved();
    expect(s.layout.panels[0]).toMatchObject({ figi: "BBG000B9XRY4", exchange: "US", assetClass: "EQ" });
  });

  it("only security commands start a resolution", async () => {
    const r = deferredResolver();
    const s = mount(liveRegistry(r.fn));
    s.executeInput("MOST");
    s.executeInput(".VOLARB");
    s.executeInput("?why");
    await s.whenIdentityResolved();
    expect(r.queries).toEqual([]);
  });

  it("4. leaves a closed or re-symboled panel untouched", async () => {
    const r = deferredResolver();
    const s = mount(liveRegistry(r.fn));
    s.executeInput("AAPL DES");
    s.executeInput("MSFT DES");
    const [closed, moved] = s.layout.panels;
    s.layout.closePanel(closed!.id);
    s.layout.setSymbol(moved!.id, "BBG000BPH459", "MSFT.N");
    const depth = s.layout.undoDepth;

    r.settle[0]?.(AAPL);
    r.settle[1]?.({ ...AAPL, figi: "BBG000BPH459", symbolDisplay: "MSFT" });
    await s.whenIdentityResolved();
    expect(s.layout.panels).toHaveLength(1);
    expect(s.layout.panels[0]).toMatchObject({ symbol: "MSFT.N", figi: "BBG000BPH459" });
    expect(s.layout.undoDepth).toBe(depth);

    // Direct contract of applyResolvedIdentity.
    expect(s.layout.applyResolvedIdentity(closed!.id, "AAPL", AAPL)).toBe(false);
    expect(s.layout.applyResolvedIdentity(moved!.id, "MSFT", AAPL)).toBe(false);
  });

  it("5. a rejecting or undefined resolver changes nothing and logs no symbol", async () => {
    const r = deferredResolver();
    const s = mount(liveRegistry(r.fn));
    s.executeInput("ZZTOP DES");
    s.executeInput("QQQQ DES");
    const before = JSON.stringify(s.layout.panels);
    r.fail[0]?.(new Error("lookup failed for ZZTOP"));
    r.settle[1]?.(undefined);
    await s.whenIdentityResolved();
    expect(JSON.stringify(s.layout.panels)).toBe(before);
    expect(s.layout.undoDepth).toBe(2);
    const w = warnings();
    expect(w.map((x) => x.message)).toEqual(["identity resolution failed"]);
    expect(w[0]?.fields).toEqual({ panel: s.layout.panels[0]?.id });
    const everything = JSON.stringify(recentLogs());
    expect(everything).not.toContain("ZZTOP");
    expect(everything).not.toContain("QQQQ");
    expect(everything).not.toContain("lookup failed");
  });

  it("5b. a synchronously throwing resolver is handled like a rejection", async () => {
    const s = mount(
      liveRegistry(() => {
        throw new Error("sync boom");
      }),
    );
    expect(s.executeInput("AAPL DES")).toBeUndefined();
    await s.whenIdentityResolved();
    expect(s.layout.panels[0]?.figi).toBeUndefined();
    expect(warnings().map((x) => x.message)).toEqual(["identity resolution failed"]);
  });

  it("6. group members adopt the resolved identity without an undo entry", async () => {
    const r = deferredResolver();
    const s = mount(liveRegistry(r.fn));
    s.executeInput("AAPL US EQ DES");
    s.executeInput("MOST");
    s.executeInput("N");
    const [lead, chart, news] = s.layout.panels;
    s.layout.setGroup(chart!.id, "A");
    s.layout.setGroup(news!.id, "A");
    s.layout.setGroup(lead!.id, "A");
    const depth = s.layout.undoDepth;

    r.settle[0]?.(AAPL);
    await s.whenIdentityResolved();
    for (const p of s.layout.panels) {
      expect(p).toMatchObject({ symbol: "AAPL", figi: "BBG000B9XRY4", exchange: "US", assetClass: "EQ", group: "A" });
    }
    expect(s.layout.undoDepth).toBe(depth);
    // A panel opened later in group A adopts the full group identity.
    const later = s.layout.openPanel({ commandCode: "DES", title: "DES", group: "A", symbol: "X", freshness: mockFreshness() });
    expect(later).toMatchObject({ symbol: "AAPL", figi: "BBG000B9XRY4", exchange: "US", assetClass: "EQ" });
  });

  it("rejects a malformed identity from the ipc boundary", async () => {
    const s = mount(liveRegistry(() => Promise.resolve({ figi: 42 } as unknown as CanonicalIdentity)));
    s.executeInput("AAPL DES");
    await s.whenIdentityResolved();
    expect(s.layout.panels[0]?.figi).toBeUndefined();
    expect(warnings().map((x) => x.message)).toEqual(["identity resolution returned an invalid identity; ignored"]);
  });
});

describe("7. layout.ts:515 navigation clears a stale exchange / asset class", () => {
  it("setSymbol replaces the full identity and keeps its public signature", () => {
    const m = new LayoutManager({ preset: "32:9" });
    const p = m.openPanel({
      commandCode: "DES",
      title: "DES",
      symbol: "PETR4",
      figi: "BBG000BBSNB3",
      exchange: "B3",
      assetClass: "EQ",
      freshness: mockFreshness(),
    });
    expect(m.setSymbol(p!.id, "BBG000B9XRY4", "AAPL")).toBe(true);
    const after = m.getPanel(p!.id)!;
    expect(after).toMatchObject({ symbol: "AAPL", figi: "BBG000B9XRY4" });
    expect("exchange" in after).toBe(false);
    expect("assetClass" in after).toBe(false);
    expect(after.freshness.code).not.toBe("A"); // D5: identity changed -> pending
    expect(m.undo()).toBe(true);
    expect(m.getPanel(p!.id)).toMatchObject({ symbol: "PETR4", exchange: "B3", assetClass: "EQ" });
  });

  it("group propagation carries the full identity to every member", () => {
    const m = new LayoutManager({ preset: "32:9" });
    const a = m.openPanel({ commandCode: "DES", title: "DES", symbol: "PETR4", figi: "BBG000BBSNB3", exchange: "B3", assetClass: "EQ", freshness: mockFreshness() });
    const b = m.openPanel({ commandCode: "G", title: "G", symbol: "VALE3", figi: "BBG000BBNJ44", exchange: "B3", assetClass: "EQ", freshness: mockFreshness() });
    m.setGroup(a!.id, "B");
    m.setGroup(b!.id, "B");
    expect(m.getPanel(b!.id)).toMatchObject({ symbol: "PETR4", exchange: "B3", assetClass: "EQ" });
    m.setSymbol(a!.id, "BBG000B9XRY4", "AAPL");
    for (const id of [a!.id, b!.id]) {
      const p = m.getPanel(id)!;
      expect(p).toMatchObject({ symbol: "AAPL", figi: "BBG000B9XRY4" });
      expect("exchange" in p || "assetClass" in p).toBe(false);
    }
  });
});

describe("8. PanelView.ts:152 a throwing unmount() does not abort the remount", () => {
  it("remounts and logs the throw once without the error text", () => {
    let mounts = 0;
    const widget: WidgetRegistration = {
      codes: ["DES"],
      title: "Description",
      supportedAssetClasses: ["EQ"],
      mount(container) {
        mounts += 1;
        container.textContent = `mount ${mounts}`;
        return {
          unmount() {
            throw new Error("secret widget failure");
          },
          setVisible() {},
        };
      },
    };
    const s = mount(buildRegistry({}, { "../widgets/index.ts": { WIDGET_REGISTRATIONS: [widget] } }));
    s.executeInput("AAPL DES");
    const id = s.layout.panels[0]!.id;
    expect(() => s.layout.setSymbol(id, "BBG000BPH459", "MSFT")).not.toThrow();
    expect(mounts).toBe(2);
    expect(document.querySelector(".panel__body")?.textContent).toBe("mount 2");
    // SPEC-0020 §4.7 item 1: one `error` record `widget unmount threw` with { panel, code }.
    const w = recentLogs().filter((r) => r.level === "error");
    expect(w.map((x) => x.message)).toEqual(["widget unmount threw"]);
    expect(w[0]?.fields).toEqual({ panel: id, code: "DES" });
    expect(JSON.stringify(recentLogs())).not.toContain("secret widget failure");
  });
});

describe("9. the mock path never calls resolveIdentity", () => {
  it("ignores a resolver even if one is present on a mock registry", async () => {
    let calls = 0;
    const registry: Registry = {
      ...buildRegistry({}, {}),
      resolveIdentity: () => {
        calls += 1;
        return Promise.resolve(AAPL);
      },
    };
    expect(registry.usingMockDataHub).toBe(true);
    const s = mount(registry);
    s.executeInput("AAPL US EQ DES");
    await s.whenIdentityResolved();
    expect(calls).toBe(0);
    expect(s.layout.panels[0]?.figi).toBeDefined(); // mock resolver path, unchanged
  });
});

describe("11. C5: a mounted widget gets the live resolver (v0.1: QM's add field)", () => {
  const capture = (seen: WidgetMountContext[]): ModuleMap => ({
    "../widgets/index.ts": {
      WIDGET_REGISTRATIONS: [
        {
          codes: ["QM"],
          title: "Quote monitor",
          supportedAssetClasses: [],
          mount(_c: HTMLElement, ctx: WidgetMountContext) {
            seen.push(ctx);
            return { unmount() {}, setVisible() {} };
          },
        },
      ],
    },
  });

  it("is passed on a real DataHub and absent on the mock path", () => {
    const seen: WidgetMountContext[] = [];
    const { fn } = deferredResolver();
    mount(liveRegistry(fn, capture(seen))).executeInput("QM");
    expect(seen[0]?.resolveIdentity).toBe(fn);

    const mock: WidgetMountContext[] = [];
    mount({ ...buildRegistry({}, capture(mock)), resolveIdentity: fn }).executeInput("QM");
    expect(mock[0]?.resolveIdentity).toBeUndefined();
  });
});

describe("10. widget-pack discovery", () => {
  const reg = (codes: string[], title: string): WidgetRegistration => ({
    codes,
    title,
    supportedAssetClasses: ["EQ"],
    mount: () => ({ unmount() {}, setVisible() {} }),
  });

  it("merges packs in path order; a duplicate code keeps the first and warns once", () => {
    const fromA = reg(["DES", "FA"], "pack a");
    const fromB = reg(["DES", "G"], "pack b");
    const registry = buildRegistry(
      {},
      {
        "../widgets/b/index.ts": { WIDGET_REGISTRATIONS: [fromB] },
        "../widgets/a/index.ts": { WIDGET_REGISTRATIONS: [fromA] },
      },
    );
    expect(registry.widgets).toEqual([fromA, fromB]);
    expect(registry.findWidget("DES")).toBe(fromA);
    expect(registry.findWidget("FA")).toBe(fromA);
    expect(registry.findWidget("G")).toBe(fromB);
    const w = warnings();
    expect(w.map((x) => x.message)).toEqual(["duplicate widget code ignored"]);
    expect(w[0]?.fields).toEqual({ code: "DES", module: "../widgets/b/index.ts" });
  });

  it("skips a pack exporting a non-array with the existing warning", () => {
    const fromA = reg(["DES"], "pack a");
    const registry = buildRegistry(
      {},
      {
        "../widgets/a/index.ts": { WIDGET_REGISTRATIONS: [fromA] },
        "../widgets/c/index.ts": { WIDGET_REGISTRATIONS: { DES: fromA } },
      },
    );
    expect(registry.widgets).toEqual([fromA]);
    expect(warnings().map((x) => [x.message, x.fields["module"]])).toEqual([
      ["widgets module present but WIDGET_REGISTRATIONS export is missing; using placeholders", "../widgets/c/index.ts"],
    ]);
  });
});
