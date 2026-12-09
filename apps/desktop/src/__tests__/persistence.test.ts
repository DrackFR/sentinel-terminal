// @vitest-environment jsdom
// SPEC-0020 §4.9 workspace persistence (v1): round trip, fallbacks, caps, quota, demo isolation,
// S4/D2 mock-FIGI drop, and the A1 rect repair (PersonalBB P-25 (semantics)).
import { afterEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { buildRegistry } from "../registry/bootstrap";
import type { DataHubClient } from "../registry/contracts";
import {
  CAPS,
  type PersistedWorkspaceV1,
  WORKSPACE_STORAGE_KEY,
  createLocalStoragePersistence,
  createMemoryPersistence,
  createRecoveryPersistence,
  validatePage,
  validateWorkspace,
} from "../shell/persistence";
import { Shell } from "../shell/Shell";
import { WorkspaceModel } from "../shell/workspace";
import { clearLogs, recentLogs } from "../telemetry/logger";

class MapStorage implements Storage {
  readonly m = new Map<string, string>();
  quota = false;
  calls = 0;
  get length(): number {
    return this.m.size;
  }
  clear(): void {
    this.m.clear();
  }
  getItem(k: string): string | null {
    this.calls += 1;
    return this.m.get(k) ?? null;
  }
  key(i: number): string | null {
    return [...this.m.keys()][i] ?? null;
  }
  removeItem(k: string): void {
    this.m.delete(k);
  }
  setItem(k: string, v: string): void {
    this.calls += 1;
    if (this.quota) throw new DOMException("full", "QuotaExceededError");
    this.m.set(k, v);
  }
}

function sample(): PersistedWorkspaceV1 {
  const ws = new WorkspaceModel({
    persistence: createMemoryPersistence(),
    autosave: false,
    now: () => Date.parse("2026-12-07T15:45:01Z"),
  });
  const l = ws.activePage.layout;
  const p = l.openPanel({
    commandCode: "DES",
    invokedCode: "DES",
    title: "Security description",
    symbol: "AAPL",
    figi: "BBG000B9XRY4",
    exchange: "US",
    assetClass: "EQ",
    freshness: {
      code: "A",
      sourceProvider: "mock",
      updatedAtUtc: "2026-12-07T15:45:00Z",
    },
  })!;
  l.markFigiOrigin(p.id, "verified");
  l.setGroup(p.id, "C");
  l.openPanel({
    commandCode: "NASK",
    invokedCode: "NASK",
    title: "Ask",
    modifier: "why",
    freshness: {
      code: "STALE",
      sourceProvider: "mock",
      updatedAtUtc: "1970-01-01T00:00:00.000Z",
    },
  });
  ws.renameTab(ws.activeTab.id, "Desk");
  ws.addPage();
  ws.saveScreen("Morning");
  ws.addRecent("AAPL DES");
  ws.setPinned(["AAPL", "PETR4"]);
  ws.setMarketClockZone("LN");
  const out = ws.toPersisted();
  ws.destroy();
  return out;
}

afterEach(() => {
  vi.useRealTimers();
  clearLogs();
});

describe("persistence v1", () => {
  it("round trip is lossless and never contains freshness", () => {
    const a = sample();
    const store = new MapStorage();
    const p = createLocalStoragePersistence(store);
    expect(p.save(a)).toBe(true);
    const text = store.m.get(WORKSPACE_STORAGE_KEY)!;
    expect(text).not.toMatch(/freshness|updatedAtUtc|sourceProvider/);
    const b = p.load()!;
    expect(b).toEqual(a);
    const ws = new WorkspaceModel({
      persistence: createMemoryPersistence(b),
      autosave: false,
      now: () => Date.parse("2026-12-07T15:45:01Z"),
    });
    expect(ws.toPersisted()).toEqual(a);
    ws.destroy();
  });

  it("corrupt JSON and version 2 fall back; the v2 payload is backed up", () => {
    const store = new MapStorage();
    const p = createLocalStoragePersistence(store);
    store.m.set(WORKSPACE_STORAGE_KEY, "{not json");
    expect(p.load()).toBeUndefined();
    const v2 = JSON.stringify({ ...sample(), version: 2 });
    store.m.set(WORKSPACE_STORAGE_KEY, v2);
    expect(p.load()).toBeUndefined();
    expect(store.m.get("sentinel.workspace.v2.bak")).toBe(v2);
    const ws = new WorkspaceModel({ persistence: p, autosave: false });
    expect(ws.tabs).toHaveLength(1);
    ws.destroy();
  });

  it("caps and integer rects are re-enforced on load", () => {
    const a = sample();
    const tab = a.tabs[0]!;
    const many = {
      ...a,
      tabs: Array.from({ length: 20 }, (_, i) => ({ ...tab, id: `t${i}` })),
      activeTabId: "t0",
    };
    many.tabs[0]!.pages[0]!.panels[0]!.rect = {
      x: 10.6,
      y: 20.2,
      w: 400.4,
      h: 300.7,
    };
    const v = validateWorkspace(JSON.parse(JSON.stringify(many)))!;
    expect(v.tabs.length).toBeLessThanOrEqual(CAPS.tabs);
    // Rects are carried by the validator and made integer when the page is built (sanitizeRect).
    const ws = new WorkspaceModel({
      persistence: createMemoryPersistence(v),
      autosave: false,
    });
    expect(ws.tabs).toHaveLength(CAPS.tabs);
    const r = ws.tabs[0]!.pages[0]!.layout.panels[0]!.rect;
    expect(r).toEqual({ x: 11, y: 20, w: 400, h: 301 });
    ws.destroy();
  });

  it("a quota error returns false, keeps memory state and logs no payload", () => {
    const store = new MapStorage();
    store.quota = true;
    const p = createLocalStoragePersistence(store);
    clearLogs();
    expect(p.save(sample())).toBe(false);
    const logs = JSON.stringify(recentLogs());
    expect(logs).toContain("workspace save failed");
    expect(logs).not.toMatch(/AAPL|Desk|Morning|PETR4/);
  });

  it("demo mode never calls localStorage", () => {
    const get = vi.spyOn(Storage.prototype, "getItem");
    const set = vi.spyOn(Storage.prototype, "setItem");
    document.body.replaceChildren();
    const root = document.createElement("div");
    document.body.append(root);
    const s = new Shell(root, {
      registry: buildRegistry({}, {}),
      demo: { screen: "01", frozenWallClockUtc: "2026-12-07T15:45:01Z" },
      clock: false,
    });
    s.executeInput("AAPL DES");
    s.tabs.flush();
    s.destroy();
    expect(get).not.toHaveBeenCalled();
    expect(set).not.toHaveBeenCalled();
    get.mockRestore();
    set.mockRestore();
  });

  it("under a live DataHub a persisted mock FIGI is dropped and makes zero market:quote subscriptions (S4/D2)", async () => {
    const topics: string[] = [];
    let mounts = 0;
    const live: DataHubClient = {
      subscribeTopic: (topic: string) => {
        topics.push(topic);
        return Promise.resolve(() => Promise.resolve());
      },
      queryArrowBatch: () => Promise.resolve(new ArrayBuffer(0)),
      executeControlCommand: <T>() => Promise.resolve(undefined as T),
    } as unknown as DataHubClient;
    const a = sample();
    const panel = a.tabs[0]!.pages[0]!.panels[0]!;
    panel.figiOrigin = "mock";
    panel.figi = "BBGMOCK00001";
    a.tabs[0]!.activePageIndex = 0;
    const registry = buildRegistry(
      { "../ipc/index.ts": { createDataHubClient: () => live } },
      {
        w: {
          WIDGET_REGISTRATIONS: [
            {
              codes: ["DES"],
              title: "Description",
              supportedAssetClasses: ["EQ"],
              mount(
                _c: HTMLElement,
                ctx: { canonicalFigi?: string; dataHub: DataHubClient },
              ) {
                mounts += 1;
                if (ctx.canonicalFigi !== undefined)
                  void ctx.dataHub.subscribeTopic(
                    `market:quote:${ctx.canonicalFigi}`,
                    () => undefined,
                  );
                return { unmount() {}, setVisible() {} };
              },
            },
          ],
        },
      },
    );
    document.body.replaceChildren();
    const root = document.createElement("div");
    document.body.append(root);
    const s = new Shell(root, {
      registry,
      persistence: createMemoryPersistence(a),
      clock: false,
      autosave: false,
    });
    await Promise.resolve();
    expect(registry.usingMockDataHub).toBe(false);
    expect(mounts).toBeGreaterThan(0);
    expect(s.layout.panels[0]?.figi).toBeUndefined();
    expect(topics.filter((t) => t.startsWith("market:quote:"))).toEqual([]);
    s.destroy();
  });

  it("a mock-path widget navigation stamps the FIGI \"mock\"; a live restore drops it with zero market:quote subscriptions (S4/D2)", async () => {
    const desWidget = (onMount: (ctx: { canonicalFigi?: string; dataHub: DataHubClient; onNavigateSymbol: (f: string, s: string) => void }) => void) => ({
      w: {
        WIDGET_REGISTRATIONS: [
          {
            codes: ["DES"],
            title: "Description",
            supportedAssetClasses: ["EQ"],
            mount(_c: HTMLElement, ctx: { canonicalFigi?: string; dataHub: DataHubClient; onNavigateSymbol: (f: string, s: string) => void }) {
              onMount(ctx);
              return { unmount() {}, setVisible() {} };
            },
          },
        ],
      },
    });
    const store = createMemoryPersistence();
    // Session 1: mock path. The widget navigates to a synthetic FIGI on its first mount.
    let navigated = false;
    const mockRegistry = buildRegistry({}, desWidget((ctx) => {
      if (!navigated) {
        navigated = true;
        ctx.onNavigateSymbol("BBGSYNTHETIC1", "MSFT");
      }
    }));
    expect(mockRegistry.usingMockDataHub).toBe(true);
    document.body.replaceChildren();
    const root1 = document.createElement("div");
    document.body.append(root1);
    const s1 = new Shell(root1, { registry: mockRegistry, persistence: store, clock: false, autosave: false });
    expect(s1.executeInput("AAPL US DES")).toBeUndefined();
    await Promise.resolve();
    expect(navigated).toBe(true);
    const after = s1.layout.panels[0]!;
    expect(after.figi).toBe("BBGSYNTHETIC1");
    expect(after.figiOrigin).toBe("mock");
    s1.destroy();
    const saved = store.load()!.tabs[0]!.pages[0]!.panels[0]!;
    expect(saved.figi).toBe("BBGSYNTHETIC1");
    expect(saved.figiOrigin).toBe("mock");
    // Session 2: same store, live stub DataHub without a resolver.
    const topics: string[] = [];
    const live: DataHubClient = {
      subscribeTopic: (topic: string) => {
        topics.push(topic);
        return Promise.resolve(() => Promise.resolve());
      },
      queryArrowBatch: () => Promise.resolve(new ArrayBuffer(0)),
      executeControlCommand: <T>() => Promise.resolve(undefined as T),
    } as unknown as DataHubClient;
    const liveRegistry = buildRegistry(
      { "../ipc/index.ts": { createDataHubClient: () => live } },
      desWidget((ctx) => {
        if (ctx.canonicalFigi !== undefined) void ctx.dataHub.subscribeTopic(`market:quote:${ctx.canonicalFigi}`, () => undefined);
      }),
    );
    expect(liveRegistry.usingMockDataHub).toBe(false);
    document.body.replaceChildren();
    const root2 = document.createElement("div");
    document.body.append(root2);
    const s2 = new Shell(root2, { registry: liveRegistry, persistence: store, clock: false, autosave: false });
    await Promise.resolve();
    expect(s2.layout.panels[0]?.symbol).toBe("MSFT");
    expect(s2.layout.panels[0]?.figi).toBeUndefined();
    expect(topics.filter((t) => t.startsWith("market:quote:"))).toEqual([]);
    s2.destroy();
  });

  it("under a live DataHub a persisted FIGI without an origin counts as unverified and is dropped (S4/D2)", () => {
    const a = sample();
    const panel = a.tabs[0]!.pages[0]!.panels[0]!;
    panel.figi = "BBGNOORIGIN1";
    delete panel.figiOrigin;
    const liveWs = new WorkspaceModel({ persistence: createMemoryPersistence(a), autosave: false, live: true });
    expect(liveWs.tabs[0]!.pages[0]!.layout.panels[0]!.figi).toBeUndefined();
    expect(liveWs.tabs[0]!.pages[0]!.layout.panels[0]!.symbol).toBe("AAPL");
    liveWs.destroy();
    const mockWs = new WorkspaceModel({ persistence: createMemoryPersistence(a), autosave: false, live: false });
    expect(mockWs.tabs[0]!.pages[0]!.layout.panels[0]!.figi).toBe("BBGNOORIGIN1");
    mockWs.destroy();
    const verified = sample();
    const vws = new WorkspaceModel({ persistence: createMemoryPersistence(verified), autosave: false, live: true });
    expect(vws.tabs[0]!.pages[0]!.layout.panels[0]!.figi).toBe("BBG000B9XRY4");
    vws.destroy();
  });

  it("huge numeric tab, page and panel ids are re-keyed: two newTab and two openPanel calls give unique ids", () => {
    const a = sample();
    a.tabs[0]!.id = "t99999999999999999999";
    a.activeTabId = "t99999999999999999999";
    a.tabs[0]!.pages[0]!.id = "p99999999999999999999";
    const panels = a.tabs[0]!.pages[0]!.panels;
    panels[0]!.id = "p1:panel-99999999999999999999";
    panels[1]!.id = "p1:panel-100000000000000000000";
    const ws = new WorkspaceModel({ persistence: createMemoryPersistence(a), autosave: false });
    const t1 = ws.newTab();
    const t2 = ws.newTab();
    expect(t1).toBeDefined();
    expect(t2).toBeDefined();
    const tabIds = ws.tabs.map((t) => t.id);
    expect(new Set(tabIds).size).toBe(tabIds.length);
    for (const id of tabIds) expect(id).toMatch(/^t\d{1,9}$/);
    const pageIds = ws.tabs.flatMap((t) => t.pages.map((p) => p.id));
    expect(new Set(pageIds).size).toBe(pageIds.length);
    for (const id of pageIds) expect(id).toMatch(/^p\d{1,9}$/);
    const layout = ws.tabs[0]!.pages[0]!.layout;
    const spec = { commandCode: "DES", invokedCode: "DES", title: "Description", freshness: { code: "STALE" as const, sourceProvider: "mock", updatedAtUtc: "1970-01-01T00:00:00.000Z" } };
    expect(layout.openPanel(spec)).toBeDefined();
    expect(layout.openPanel(spec)).toBeDefined();
    const panelIds = layout.panels.map((p) => p.id);
    expect(panelIds.length).toBe(4);
    expect(new Set(panelIds).size).toBe(4);
    for (const id of panelIds) expect(/(\d+)$/.exec(id)![1]!.length).toBeLessThanOrEqual(9);
    ws.destroy();
  });

  it("corrupt rects are re-placed and logged with only a count (A1)", () => {
    const a = sample();
    const page = a.tabs[0]!.pages[0]!;
    const good = { ...page.panels[0]!.rect };
    page.panels[1]!.rect = { x: 1, y: 1, w: -1, h: -1 };
    page.panels.push({
      ...page.panels[1]!,
      id: "bad2",
      rect: { x: "0", y: 0, w: 10, h: 10 } as never,
    });
    clearLogs();
    const ws = new WorkspaceModel({
      persistence: createMemoryPersistence(JSON.parse(JSON.stringify(a))),
      autosave: false,
      canvas: () => ({ width: 1920, height: 1000 }),
    });
    const panels = ws.tabs[0]!.pages[0]!.layout.panels;
    expect(panels[0]!.rect).toEqual(good);
    for (const p of panels.slice(1)) expect(p.rect.w).toBeGreaterThan(0);
    const rec = recentLogs().filter(
      (r) => r.message === "workspace rects repaired",
    );
    expect(rec.map((r) => r.fields)).toEqual([{ count: 2 }]);
    ws.destroy();
  });
  it("prototype keys are not presets: preset \"constructor\" or \"__proto__\" rejects the page", () => {
    const a = sample();
    const page = a.tabs[0]!.pages[0]!;
    for (const preset of ["constructor", "__proto__", "toString", "hasOwnProperty"]) {
      expect(validatePage({ ...page, preset })).toBeUndefined();
    }
    expect(validatePage({ ...page })?.preset).toBe(page.preset);
  });

  it("a persisted exchange \"constructor\" boots the Shell, tiles and logs no error", () => {
    const a = sample();
    const page = a.tabs[0]!.pages[0]!;
    page.panels[0]!.exchange = "constructor";
    page.panels[1]!.exchange = "__proto__";
    a.tabs[0]!.activePageIndex = 0;
    clearLogs();
    document.body.replaceChildren();
    const root = document.createElement("div");
    document.body.append(root);
    const s = new Shell(root, {
      registry: buildRegistry({}, {}),
      persistence: createMemoryPersistence(JSON.parse(JSON.stringify(a))),
      clock: false,
      autosave: false,
    });
    expect(s.layout.panels.map((p) => p.exchange)).toEqual(["constructor", "__proto__"]);
    expect(() => s.layout.tile(s.layout.preset.id)).not.toThrow();
    expect(recentLogs().filter((r) => r.level === "error")).toEqual([]);
    s.destroy();
  });
  it("boot recovery backs up the raw payload once, loads nothing and saves normally", () => {
    const st = new MapStorage();
    st.m.set(WORKSPACE_STORAGE_KEY, '{"broken":true}');
    clearLogs();
    const rec = createRecoveryPersistence(st);
    expect(st.m.get(`${WORKSPACE_STORAGE_KEY}.crash.bak`)).toBe('{"broken":true}');
    expect(rec.load()).toBeUndefined();
    const a = sample();
    expect(rec.save(a)).toBe(true);
    expect(JSON.parse(st.m.get(WORKSPACE_STORAGE_KEY)!)).toEqual(a);
    expect(recentLogs().map((r) => r.message)).toEqual(["workspace reset after a failed start"]);
    expect(JSON.stringify(recentLogs())).not.toContain("broken");
  });

  it("a shell that throws during construction leaves no listeners and never saves", () => {
    vi.useFakeTimers();
    document.body.replaceChildren();
    const root = document.createElement("div");
    const keyTarget = document.createElement("div");
    document.body.append(root, keyTarget);
    const saved = JSON.stringify(sample());
    const save = vi.fn((_ws: PersistedWorkspaceV1) => true);
    expect(
      () =>
        new Shell(root, {
          registry: buildRegistry({}, {}),
          persistence: { load: () => JSON.parse(saved) as PersistedWorkspaceV1, save },
          keyTarget,
          clock: false,
          measureHost: () => {
            throw new Error("boom");
          },
        }),
    ).toThrow("boom");
    expect(root.classList.contains("shell")).toBe(false);

    // jsdom reports listener exceptions as window 'error' events rather than rethrowing them.
    const reported: unknown[] = [];
    const onError = (e: ErrorEvent): void => {
      reported.push(e.error);
      e.preventDefault();
    };
    window.addEventListener("error", onError);
    onTestFinished(() => window.removeEventListener("error", onError));
    window.dispatchEvent(new Event("pagehide"));
    const vis = Object.getOwnPropertyDescriptor(document, "visibilityState");
    Object.defineProperty(document, "visibilityState", { configurable: true, get: () => "hidden" });
    try {
      document.dispatchEvent(new Event("visibilitychange"));
    } finally {
      if (vis !== undefined) Object.defineProperty(document, "visibilityState", vis);
      else delete (document as unknown as { visibilityState?: string }).visibilityState;
    }
    expect(() =>
      keyTarget.dispatchEvent(new KeyboardEvent("keydown", { key: "t", ctrlKey: true, bubbles: true, cancelable: true })),
    ).not.toThrow();
    vi.advanceTimersByTime(5_000);
    expect(save).not.toHaveBeenCalled();
    expect(reported).toEqual([]);
  });
});
