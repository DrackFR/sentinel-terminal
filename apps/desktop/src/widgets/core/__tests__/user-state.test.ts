// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UserStateStore, WidgetMountContext } from "../../../registry/contracts";
import type { DrawingsDocV1 } from "../chart/drawings/types";
import { DEMO_QM_LIST, demoSecurityBySymbol } from "../data/demo-securities";
import { demoDaily } from "../data/fixtures";
import {
  DRAWINGS_NS,
  createLocalStorageUserState,
  createMemoryUserState,
  drawingsKey,
  resetDemoUserState,
  resolveUserState,
  seedDemoDrawings,
} from "../data/user-state";

const NVDA = demoSecurityBySymbol("NVDA");
if (NVDA === undefined) throw new Error("NVDA missing");
const FIGI = NVDA.figi;
const SEEDED_KEY = `${FIGI}|D|SplitAdjusted`;

function ctx(userState?: UserStateStore): WidgetMountContext {
  return {
    panelId: "p1",
    commandCode: "G",
    invokedCode: "G",
    tickerGroup: "A",
    dataHub: {
      subscribeTopic: () => Promise.resolve(() => Promise.resolve()),
      queryArrowBatch: () => Promise.resolve(new ArrayBuffer(0)),
      executeControlCommand: <T>() => Promise.resolve(undefined as T),
    },
    onFreshnessChange: () => undefined,
    onNavigateSymbol: () => undefined,
    ...(userState === undefined ? {} : { userState }),
  };
}

function storageSpies() {
  return [
    vi.spyOn(Storage.prototype, "getItem"),
    vi.spyOn(Storage.prototype, "setItem"),
    vi.spyOn(Storage.prototype, "removeItem"),
    vi.spyOn(Storage.prototype, "clear"),
    vi.spyOn(Storage.prototype, "key"),
  ];
}

beforeEach(() => {
  resetDemoUserState();
  localStorage.clear();
});
afterEach(() => {
  vi.restoreAllMocks();
});

describe("resolveUserState (C4 / demo / localStorage)", () => {
  it("prefers the C4 store when present (demo or not)", () => {
    const c4 = createMemoryUserState();
    expect(resolveUserState(ctx(c4), true)).toBe(c4);
    expect(resolveUserState(ctx(c4), false)).toBe(c4);
  });

  it("demo store never touches localStorage", async () => {
    const spies = storageSpies();
    const store = resolveUserState(ctx(), true);
    expect(await store.get(DRAWINGS_NS, SEEDED_KEY)).toBeDefined();
    await store.put(DRAWINGS_NS, SEEDED_KEY, '{"v":1}');
    await store.put("qm.lists", "lists", "[]");
    expect(await store.get("qm.lists", "lists")).toBe("[]");
    await store.delete(DRAWINGS_NS, SEEDED_KEY);
    seedDemoDrawings(DEMO_QM_LIST[1]?.figi ?? "", DEMO_QM_LIST[1]?.symbol);
    for (const s of spies) expect(s).not.toHaveBeenCalled();
    expect(localStorage.length).toBe(0);
  });

  it("demo store is seeded with exactly 3 G drawings under chart.drawings / <FIGI>|D|SplitAdjusted", async () => {
    expect(drawingsKey(FIGI, "D", "SplitAdjusted")).toBe(SEEDED_KEY);
    const store = resolveUserState(ctx(), true);
    const json = await store.get(DRAWINGS_NS, SEEDED_KEY);
    if (json === undefined) throw new Error("not seeded");
    const doc = JSON.parse(json) as DrawingsDocV1;
    expect(doc).toMatchObject({ v: 1, figi: FIGI, scope: "D", mode: "SplitAdjusted" });
    expect(doc.items.map((d) => d.kind)).toEqual(["trend", "fib-retracement", "text"]);
    expect(doc.items[2]?.text).toBeTruthy();
    for (const d of doc.items) {
      expect(d.style.color).toMatch(/^[a-z][a-z0-9-]*$/); // a token name, never a colour value
      expect(d.locked).toBe(false);
      expect(d.hidden).toBe(false);
    }
    // Every point lies on the demo daily series within the last year (visible in a 1Y view).
    const bars = demoDaily(FIGI);
    const times = new Set(Array.from(bars.time));
    const end = bars.time[bars.length - 1] ?? 0;
    for (const d of doc.items) {
      for (const p of d.points) {
        expect(times.has(p.t)).toBe(true);
        expect(p.t).toBeGreaterThan(end - 365 * 86_400);
        expect(p.p).toBeGreaterThan(0);
      }
    }
    expect(JSON.parse((await store.get(DRAWINGS_NS, SEEDED_KEY)) ?? "")).toEqual(doc);
    // Other scopes / modes are not seeded.
    expect(await store.get(DRAWINGS_NS, `${FIGI}|D|Raw`)).toBeUndefined();
    expect(await store.get(DRAWINGS_NS, `${FIGI}|I|SplitAdjusted`)).toBeUndefined();
  });

  it("the seeded set is not re-seeded after a delete or an overwrite", async () => {
    const store = resolveUserState(ctx(), true);
    await store.delete(DRAWINGS_NS, SEEDED_KEY);
    expect(await store.get(DRAWINGS_NS, SEEDED_KEY)).toBeUndefined();
    seedDemoDrawings(FIGI, "NVDA");
    expect(await store.get(DRAWINGS_NS, SEEDED_KEY)).toBeUndefined();
    const other = DEMO_QM_LIST[3]?.figi ?? "";
    await store.put(DRAWINGS_NS, `${other}|D|SplitAdjusted`, "x");
    expect(await store.get(DRAWINGS_NS, `${other}|D|SplitAdjusted`)).toBe("x");
  });

  it("localStorage adapter stores under sentinel.v1.<ns>.<key>", async () => {
    const store = resolveUserState(ctx(), false);
    await store.put(DRAWINGS_NS, SEEDED_KEY, '{"v":1}');
    expect(localStorage.getItem(`sentinel.v1.chart.drawings.${SEEDED_KEY}`)).toBe('{"v":1}');
    expect(await store.get(DRAWINGS_NS, SEEDED_KEY)).toBe('{"v":1}');
    expect(await store.get(DRAWINGS_NS, "absent")).toBeUndefined();
    await store.delete(DRAWINGS_NS, SEEDED_KEY);
    expect(localStorage.getItem(`sentinel.v1.chart.drawings.${SEEDED_KEY}`)).toBeNull();
    // Non-demo mode is never seeded.
    expect(await store.get(DRAWINGS_NS, SEEDED_KEY)).toBeUndefined();
  });

  it("localStorage adapter degrades to memory when storage throws", async () => {
    const broken = {
      getItem: () => {
        throw new Error("denied");
      },
      setItem: () => {
        throw new Error("denied");
      },
      removeItem: () => {
        throw new Error("denied");
      },
    } as unknown as Storage;
    const store = createLocalStorageUserState(broken);
    await expect(store.put("a", "b", "c")).rejects.toThrow();
    expect(await store.get("a", "b")).toBeUndefined();
    await store.delete("a", "b");
  });

  it("memory store round-trips and is isolated per instance", async () => {
    const a = createMemoryUserState([["ns", "k", "1"]]);
    const b = createMemoryUserState();
    expect(await a.get("ns", "k")).toBe("1");
    expect(await b.get("ns", "k")).toBeUndefined();
    await a.delete("ns", "k");
    expect(await a.get("ns", "k")).toBeUndefined();
  });
});
