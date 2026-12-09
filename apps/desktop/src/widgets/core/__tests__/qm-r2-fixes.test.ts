// @vitest-environment jsdom
// QM Tech Lead review round 2 (PR #92): F3 session_ref refresh at the market-local session rollover, F5
// exchange / asset class re-resolved on load, QM-LISTS-1 delete of the only list, QM-LISTS-2 undo of a
// rename onto a taken name, QM-ENGINE-1 a queue job hung on a lost client, QM-GRID-1 modified header
// clicks, and the owner capture note (the columns fill the panel width).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CanonicalIdentity, IdentityQuery, UserStateStore } from "../../../registry/contracts";
import type { PanelHost } from "../../../ui";
import { registerPanelHost } from "../../../ui";
import { clearLogs } from "../../../telemetry/logger";
import { encodeRows } from "../data/arrow";
import { DATASET_SCHEMAS, DATASET_SESSION_REF } from "../data/datasets";
import { DEMO_QM_LIST, demoSecurityByFigi } from "../data/demo-securities";
import { demoDataset } from "../data/fixtures";
import { createMemoryUserState, resetDemoUserState } from "../data/user-state";
import { mountQm, QM_EMPTY_LEAD, SESSION_REF_RETRY_MS } from "../qm";
import { RESIZE_DEBOUNCE_MS, sortGesture } from "../qm/grid";
import {
  buildViewConfig,
  FRESH_COLUMN_NAME,
  FRESH_COLUMN_WIDTH_PX,
  LOCAL_DAY_COLUMN,
  MIN_COLUMN_WIDTH_PX,
  SCROLLBAR_ALLOWANCE_PX,
  TZ_OFFSET_COLUMN,
} from "../qm/grid-columns";
import { exportJson, LISTS_NS, ORDER_KEY, serializeListDoc } from "../qm/lists";
import { createFakeHub, createMockHub, defineFakeViewer, engine, makeCtx, settle, viewers, type FakeHub, type FakeViewer } from "./helpers/qm-fakes";

vi.mock("../../../ui/engines/perspective", async () => (await import("./helpers/qm-fakes")).fakePerspectiveModule());

const ITEMS = DEMO_QM_LIST.slice(0, 3).map((i) => ({ figi: i.figi, symbol: i.symbol }));
const [A, B] = ITEMS as [{ figi: string; symbol: string }, { figi: string; symbol: string }];
/** A syntactically canonical FIGI outside the demo directory (no demo exchange to fall back on). */
const REAL = { figi: "BBG000B9XRY4", symbol: "AAPL" };
const DAY_MS = 86_400_000;

type SessionQuery = { kind: string; dataset?: string; key: string; params: Record<string, string>; asOfUtc: string };

function realHub(): FakeHub {
  return createFakeHub(async (req) => {
    const r = req as { kind: string; dataset?: string; key?: string };
    if (r.kind === "dataset" && r.dataset === DATASET_SESSION_REF && r.key !== undefined) {
      return demoDataset(DATASET_SESSION_REF, r.key) ?? new ArrayBuffer(0);
    }
    // v0.1 live EOD: QM reads stored daily bars; this hub has none stored.
    if (r.kind === "ohlcv") return new ArrayBuffer(0);
    throw { kind: "invalid_request" };
  });
}

/** A hub whose `mkt.session_ref` rows carry the session date and prev close the test sets. */
function sessionHub(state: { date: string; prev: number; hang?: boolean }): FakeHub {
  return createFakeHub(async (req) => {
    const r = req as { kind: string; dataset?: string; key?: string };
    if (r.kind === "ohlcv") return new ArrayBuffer(0); // v0.1 live EOD: no stored bars
    if (r.kind !== "dataset" || r.dataset !== DATASET_SESSION_REF || r.key === undefined) throw { kind: "invalid_request" };
    if (state.hang === true) return new Promise<ArrayBuffer>(() => undefined);
    const rows = r.key.split(",").map((figi) => ({ instrument: figi, session_date: state.date, prev_close: state.prev, ytd_base: state.prev }));
    return encodeRows(DATASET_SCHEMAS[DATASET_SESSION_REF], rows);
  });
}

function storeWith(items: readonly { figi: string; symbol: string }[] = ITEMS): UserStateStore {
  return createMemoryUserState([
    [LISTS_NS, ORDER_KEY, JSON.stringify(["MAIN"])],
    [LISTS_NS, "MAIN", serializeListDoc({ v: 1, name: "MAIN", items, cols: null })],
  ]);
}

function fakeHost(): PanelHost & { calls: Record<string, unknown[][]> } {
  const calls: Record<string, unknown[][]> = {};
  const rec =
    (name: string) =>
    (...args: unknown[]): void => {
      (calls[name] ??= []).push(args);
    };
  return {
    calls,
    panelId: "qm-1",
    initialFunctionTab: undefined,
    setFunctionTabs: rec("setFunctionTabs"),
    setActiveFunctionTab: rec("setActiveFunctionTab"),
    clearFunctionTabs: rec("clearFunctionTabs"),
    setExportHandler: rec("setExportHandler"),
    setSettingsRenderer: rec("setSettingsRenderer"),
    setHelp: rec("setHelp"),
    setTitleSuffix: rec("setTitleSuffix"),
    setDemoData: rec("setDemoData"),
    setBusy: rec("setBusy"),
    setRefreshHandler: rec("setRefreshHandler"),
  };
}

function table() {
  const t = engine.clients[engine.clients.length - 1]?.tables[0];
  if (t === undefined) throw new Error("no table");
  return t;
}

function viewer(): FakeViewer {
  const v = viewers[viewers.length - 1];
  if (v === undefined) throw new Error("no viewer");
  return v;
}

function add(text: string): void {
  const input = container.querySelector<HTMLInputElement>(".qm__add input");
  if (input === null) throw new Error("no add input");
  input.value = text;
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
}

function sessionRefQueries(hub: FakeHub): SessionQuery[] {
  return (hub.queries as SessionQuery[]).filter((q) => q.kind === "dataset" && q.dataset === DATASET_SESSION_REF);
}

/** Renders the QM settings the widget registered on the host. */
function openSettings(host: ReturnType<typeof fakeHost>): HTMLElement {
  const render = host.calls["setSettingsRenderer"]?.at(-1)?.[0] as ((c: HTMLElement) => () => void) | undefined;
  if (render === undefined) throw new Error("no settings renderer");
  const box = document.createElement("div");
  document.body.append(box);
  render(box);
  return box;
}

function button(box: HTMLElement, label: string): HTMLButtonElement {
  const b = [...box.querySelectorAll<HTMLButtonElement>("button")].find((x) => x.textContent === label);
  if (b === undefined) throw new Error(`no button ${label}`);
  return b;
}

function field(box: HTMLElement, placeholder: string): HTMLInputElement {
  const i = box.querySelector<HTMLInputElement>(`input[placeholder="${placeholder}"]`);
  if (i === null) throw new Error(`no field ${placeholder}`);
  return i;
}

async function stored(store: UserStateStore, name: string): Promise<{ name: string; items: { figi: string; symbol: string }[] } | null> {
  const raw = await store.get(LISTS_NS, name);
  return raw === undefined ? null : (JSON.parse(raw) as { name: string; items: { figi: string; symbol: string }[] });
}

let container: HTMLElement;

beforeEach(() => {
  defineFakeViewer();
  engine.reset();
  resetDemoUserState();
  clearLogs();
  container = document.createElement("div");
  document.body.append(container);
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  container.remove();
  document.body.replaceChildren();
});

describe("F3: mkt.session_ref is reloaded when a row's market-local session rolls over", () => {
  // NVDA's demo MIC is XNAS: New York, UTC-5 in December, so local midnight of 2026-12-08 is 05:00Z.
  const NY = { figi: A.figi, symbol: A.symbol };
  const MIDNIGHT_NY = Date.parse("2026-12-08T05:00:00Z");

  it("crossing the exchange's local midnight reloads only the stale row, with a fresh as_of; then stays quiet", async () => {
    expect(demoSecurityByFigi(NY.figi)?.exchangeMic).toBe("XNAS");
    vi.useFakeTimers({ now: MIDNIGHT_NY - 120_000, toFake: ["Date", "setInterval", "clearInterval", "setTimeout", "clearTimeout"] });
    const state = { date: "2026-12-07", prev: 100 };
    const hub = sessionHub(state);
    const w = mountQm(container, makeCtx(hub, { userState: storeWith([NY]) }));
    await settle();
    const first = sessionRefQueries(hub).length;
    expect(first).toBeGreaterThan(0);
    expect(table().rows.get(NY.figi)?.["prev_close"]).toBe(100);
    // Still 2026-12-07 in New York: the session date is current, so the ticks reload nothing.
    await vi.advanceTimersByTimeAsync(60_000);
    await settle();
    expect(sessionRefQueries(hub)).toHaveLength(first);
    // The provider rolls to the 2026-12-08 session; the first tick after New York midnight reloads it.
    state.date = "2026-12-08";
    state.prev = 110;
    await vi.advanceTimersByTimeAsync(90_000);
    await settle();
    const after = sessionRefQueries(hub);
    expect(after).toHaveLength(first + 1);
    expect(after.at(-1)?.key).toBe(NY.figi);
    expect(Date.parse(after.at(-1)?.asOfUtc ?? "")).toBeGreaterThanOrEqual(MIDNIGHT_NY);
    expect(table().rows.get(NY.figi)?.["prev_close"]).toBe(110);
    // The new session date equals the local day: nothing more is loaded.
    await vi.advanceTimersByTimeAsync(10 * 60_000);
    await settle();
    expect(sessionRefQueries(hub)).toHaveLength(first + 1);
    w.unmount();
  });

  it("a provider that has not rolled yet is retried at most every SESSION_REF_RETRY_MS, never on every tick", async () => {
    vi.useFakeTimers({ now: MIDNIGHT_NY - 10_000, toFake: ["Date", "setInterval", "clearInterval", "setTimeout", "clearTimeout"] });
    const state = { date: "2026-12-07", prev: 100 };
    const hub = sessionHub(state);
    const w = mountQm(container, makeCtx(hub, { userState: storeWith([NY]) }));
    await settle();
    const first = sessionRefQueries(hub).length;
    await vi.advanceTimersByTimeAsync(60_000); // past midnight: one reload, the date is still old
    await settle();
    expect(sessionRefQueries(hub)).toHaveLength(first + 1);
    // The reload ran on the tick at local midnight; the next try is due SESSION_REF_RETRY_MS later.
    await vi.advanceTimersByTimeAsync(SESSION_REF_RETRY_MS - 60_000);
    await settle();
    expect(sessionRefQueries(hub)).toHaveLength(first + 1);
    await vi.advanceTimersByTimeAsync(20_000);
    await settle();
    expect(sessionRefQueries(hub)).toHaveLength(first + 2);
    w.unmount();
  });

  it("hidden across midnight: no load while hidden, one reload on setVisible(true)", async () => {
    vi.useFakeTimers({ now: MIDNIGHT_NY - 60_000, toFake: ["Date", "setInterval", "clearInterval", "setTimeout", "clearTimeout"] });
    const state = { date: "2026-12-07", prev: 100 };
    const hub = sessionHub(state);
    const w = mountQm(container, makeCtx(hub, { userState: storeWith([NY]) }));
    await settle();
    const first = sessionRefQueries(hub).length;
    w.setVisible(false);
    state.date = "2026-12-08";
    state.prev = 120;
    await vi.advanceTimersByTimeAsync(5 * 60_000);
    await settle();
    expect(sessionRefQueries(hub)).toHaveLength(first);
    w.setVisible(true);
    await settle();
    expect(sessionRefQueries(hub)).toHaveLength(first + 1);
    expect(table().rows.get(NY.figi)?.["prev_close"]).toBe(120);
    expect(table().rows.get(NY.figi)?.[LOCAL_DAY_COLUMN]).toBe(Math.floor((MIDNIGHT_NY - 5 * 3_600_000) / DAY_MS));
    w.unmount();
  });

  it("a reload that never answers is not repeated while it is in flight", async () => {
    vi.useFakeTimers({ now: MIDNIGHT_NY - 10_000, toFake: ["Date", "setInterval", "clearInterval", "setTimeout", "clearTimeout"] });
    const state: { date: string; prev: number; hang?: boolean } = { date: "2026-12-07", prev: 100 };
    const hub = sessionHub(state);
    const w = mountQm(container, makeCtx(hub, { userState: storeWith([NY]) }));
    await settle();
    const first = sessionRefQueries(hub).length;
    state.hang = true;
    await vi.advanceTimersByTimeAsync(3 * SESSION_REF_RETRY_MS);
    await settle();
    expect(sessionRefQueries(hub)).toHaveLength(first + 1);
    w.unmount();
  });

  it("demo mode (a pinned instant) never refreshes", async () => {
    // The frozen demo workspace (?freeze=1) pins the instant and runs no demo tick timers, so ten minutes
    // of fake time stay cheap (a ticking 16-row demo list made this test time out on a busy machine).
    const before = window.location.href;
    window.history.replaceState(null, "", "/?freeze=1");
    try {
      vi.useFakeTimers({ now: MIDNIGHT_NY - 10_000, toFake: ["Date", "setInterval", "clearInterval", "setTimeout", "clearTimeout"] });
      const hub = createMockHub();
      const w = mountQm(container, makeCtx(hub));
      await settle();
      const first = hub.queries.length;
      expect(first).toBeGreaterThan(0);
      await vi.advanceTimersByTimeAsync(2 * SESSION_REF_RETRY_MS);
      await settle();
      expect(hub.queries).toHaveLength(first);
      w.unmount();
    } finally {
      window.history.replaceState(null, "", before);
    }
  });
});

describe("F5: exchange and asset class are re-resolved on load", () => {
  const tokyo = (q: IdentityQuery): Promise<CanonicalIdentity | undefined> =>
    Promise.resolve(q.symbol === REAL.figi ? { figi: REAL.figi, symbolDisplay: "AAPL", exchange: "XTKS", assetClass: "EQ", resolution: "canonical_input" } : undefined);

  it("a stored list remounted with a resolver: Class and the Time column's zone come from the resolved identity", async () => {
    const store = storeWith([REAL]);
    // First mount without a resolver: no exchange is known, so the clock is UTC.
    const w1 = mountQm(container, makeCtx(realHub(), { userState: store }));
    await settle();
    expect(table().rows.get(REAL.figi)?.[TZ_OFFSET_COLUMN]).toBe(0);
    expect(table().rows.get(REAL.figi)?.["class"]).toBeNull();
    w1.unmount();
    await settle();
    // Reload: the identity is resolved again from the FIGI, and the row's clock is re-written.
    const resolveIdentity = vi.fn(tokyo);
    const w2 = mountQm(container, makeCtx(realHub(), { userState: store, resolveIdentity }));
    await settle();
    expect(resolveIdentity).toHaveBeenCalledWith({ symbol: REAL.figi });
    expect(table().rows.get(REAL.figi)?.[TZ_OFFSET_COLUMN]).toBe(9 * 3_600_000);
    expect(table().rows.get(REAL.figi)?.["class"]).toBe("EQ");
    w2.unmount();
  });

  it("a FIGI pasted directly is resolved the same way; a resolver failure or a different FIGI changes nothing", async () => {
    const resolveIdentity = vi.fn(async (q: IdentityQuery): Promise<CanonicalIdentity | undefined> => {
      if (q.symbol === REAL.figi) return tokyo(q);
      if (q.symbol === "BBG000BLNNH6") return { figi: "BBG000BPH459", symbolDisplay: "X", exchange: "XTKS", resolution: "canonical_input" };
      throw new Error("resolver down");
    });
    const w = mountQm(container, makeCtx(realHub(), { userState: createMemoryUserState(), resolveIdentity }));
    await settle();
    add(`${REAL.figi} BBG000BLNNH6 BBG000BVPV84`);
    await settle();
    expect(table().rows.get(REAL.figi)?.[TZ_OFFSET_COLUMN]).toBe(9 * 3_600_000);
    expect(table().rows.get("BBG000BLNNH6")?.[TZ_OFFSET_COLUMN]).toBe(0);
    expect(table().rows.get("BBG000BVPV84")?.[TZ_OFFSET_COLUMN]).toBe(0);
    w.unmount();
  });

  it("demo mode: the demo directory is the source and the resolver is not asked", async () => {
    const resolveIdentity = vi.fn(tokyo);
    const w = mountQm(container, makeCtx(createMockHub(), { resolveIdentity }));
    await settle();
    expect(resolveIdentity).not.toHaveBeenCalled();
    w.unmount();
  });
});

describe("QM-LISTS-1: deleting the only list", () => {
  it("clears its rows and the next edit saves only the new security", async () => {
    const host = fakeHost();
    registerPanelHost(container, host);
    const store = storeWith();
    const w = mountQm(container, makeCtx(realHub(), { userState: store }));
    await settle();
    expect(table().rows.size).toBe(3);
    const box = openSettings(host);
    button(box, "Delete list").click();
    await settle();
    expect(table().rows.size).toBe(0);
    expect(container.querySelector(".qm__overlay")?.textContent).toContain(QM_EMPTY_LEAD);
    expect((await stored(store, "MAIN"))?.items).toEqual([]);
    add(B.figi);
    await settle();
    expect((await stored(store, "MAIN"))?.items.map((i) => i.figi)).toEqual([B.figi]);
    expect([...table().rows.keys()]).toEqual([B.figi]);
    w.unmount();
  });
});

describe("QM-LISTS-2: undoing a rename onto a name taken meanwhile", () => {
  it("keeps the store's free name (MAIN_2) and never overwrites the other list", async () => {
    const host = fakeHost();
    registerPanelHost(container, host);
    const store = storeWith();
    const w = mountQm(container, makeCtx(realHub(), { userState: store }));
    await settle();
    const box = openSettings(host);
    field(box, "Rename to").value = "X";
    button(box, "Rename").click();
    await settle();
    expect(await store.get(LISTS_NS, "MAIN")).toBeUndefined();
    // A list named MAIN arrives while this one is X (an import).
    (box.querySelector<HTMLTextAreaElement>('textarea[aria-label="Import"]') as HTMLTextAreaElement).value = exportJson(
      [{ v: 1, name: "MAIN", items: [{ figi: B.figi, symbol: B.symbol }], cols: null }],
      new Date(0),
    );
    button(box, "Import").click();
    await settle();
    expect((await stored(store, "MAIN"))?.items.map((i) => i.figi)).toEqual([B.figi]);
    // Undo the rename: MAIN is taken, so the store picks MAIN_2.
    const grid = container.querySelector(".qm__grid") as HTMLElement;
    grid.dispatchEvent(new KeyboardEvent("keydown", { key: "z", ctrlKey: true, bubbles: true, cancelable: true }));
    await settle();
    expect((await stored(store, "MAIN"))?.items.map((i) => i.figi)).toEqual([B.figi]);
    expect((await stored(store, "MAIN_2"))?.items.map((i) => i.figi)).toEqual(ITEMS.map((i) => i.figi));
    expect(await store.get(LISTS_NS, "X")).toBeUndefined();
    expect(host.calls["setTitleSuffix"]?.at(-1)?.[0]).toBe("MAIN_2");
    // A later edit goes to MAIN_2 as well.
    add("BBG000B9XRY4");
    await settle();
    expect((await stored(store, "MAIN"))?.items.map((i) => i.figi)).toEqual([B.figi]);
    expect((await stored(store, "MAIN_2"))?.items.map((i) => i.figi)).toContain("BBG000B9XRY4");
    w.unmount();
  });
});

describe("QM-ENGINE-1: a queue job hung on the lost client", () => {
  it("is cut at the loss, so a settings list action still completes", async () => {
    const host = fakeHost();
    registerPanelHost(container, host);
    const store = storeWith();
    const w = mountQm(container, makeCtx(realHub(), { userState: store }));
    await settle();
    const box = openSettings(host);
    // Every client call now hangs (a lost worker never answers); an add is stuck inside the queue.
    table().update.mockImplementation(() => new Promise<void>(() => undefined));
    add(REAL.figi);
    await settle();
    engine.lose();
    await settle();
    field(box, "New list name").value = "NEW";
    button(box, "Create").click();
    await settle();
    expect(box.querySelector(".qm-settings__current")?.textContent).toBe("Current list: NEW");
    expect(await store.get(LISTS_NS, "NEW")).toBeDefined();
    w.unmount();
  });
});

describe("QM-GRID-1: Ctrl/Meta/Alt+click on a header sorts by the clicked column", () => {
  it("sortGesture reads the clicked column from the terms the Datagrid appended or rotated", () => {
    const applied: [string, string][] = [
      ["__missing_last", "asc"],
      ["Last", "desc"],
      ["list_index", "asc"],
    ];
    // Modified click on another header: the Datagrid keeps the existing terms and appends it.
    expect(sortGesture([...applied, ["Bid", "desc"]], applied)).toEqual({ kind: "column", key: "bid" });
    expect(sortGesture([...applied, ["Bid", "desc abs"]], applied)).toEqual({ kind: "column", key: "bid" });
    // Modified click on the active header rotates it in place.
    expect(sortGesture([["__missing_last", "asc"], ["Last", "asc"], ["list_index", "asc"]], applied)).toEqual({ kind: "column", key: "last" });
    // ... and past ascending removes it: list order.
    const asc: [string, string][] = [
      ["__missing_last", "asc"],
      ["Last", "asc"],
      ["list_index", "asc"],
    ];
    expect(sortGesture([["__missing_last", "asc"], ["list_index", "asc"]], asc)).toEqual({ kind: "clear" });
    // List order, modified click: the hidden list order is kept first.
    expect(sortGesture([["list_index", "asc"], ["%", "desc"]], [["list_index", "asc"]])).toEqual({ kind: "column", key: "pct" });
    // The freshness column stays not sortable.
    expect(sortGesture([...applied, [FRESH_COLUMN_NAME, "desc"]], applied)).toEqual({ kind: "revert" });
  });

  it("in the widget: Ctrl+click on Bid while sorted by Last sorts by Bid; Ctrl+click on the active header rotates it", async () => {
    const w = mountQm(container, makeCtx(realHub(), { userState: storeWith() }));
    await settle();
    const v = viewer();
    v.emitConfig([["Last", "desc"]]); // plain click on Last
    await settle();
    const byLast = v.lastConfig()["sort"] as [string, string][];
    expect(byLast[1]).toEqual(["Last", "desc"]);
    v.emitConfig([...byLast, ["Bid", "desc"]]); // Ctrl+click on Bid
    await settle();
    const byBid = v.lastConfig()["sort"] as [string, string][];
    expect(byBid[1]).toEqual(["Bid", "desc"]);
    v.emitConfig(byBid.map(([n, d]) => [n, n === "Bid" ? "asc" : d])); // Ctrl+click on Bid again: asc
    await settle();
    expect((v.lastConfig()["sort"] as [string, string][])[1]).toEqual(["Bid", "asc"]);
    v.emitConfig([["__missing_bid", "asc"], ["list_index", "asc"]]); // and once more: list order
    await settle();
    expect(v.lastConfig()["sort"]).toEqual([["list_index", "asc"]]);
    w.unmount();
  });
});

describe("owner capture note: the columns use the panel width (Datagrid column_size_override)", () => {
  const base = { table: "t", mode: "quote" as const, cols: null, sort: null, filter: "" };

  it("buildViewConfig sizes every column to fill the width, keeps each column's format, and sizes nothing without a width", () => {
    const cfg = buildViewConfig({ ...base, width: 1200 });
    const widths = cfg.columns.map((c) => cfg.columns_config[c]?.["column_size_override"] as number);
    expect(widths.every((x) => Number.isInteger(x) && x >= MIN_COLUMN_WIDTH_PX - 16)).toBe(true);
    expect(cfg.columns_config[FRESH_COLUMN_NAME]?.["column_size_override"]).toBe(FRESH_COLUMN_WIDTH_PX);
    const total = widths.reduce((s, x) => s + x, 0);
    expect(total).toBeLessThanOrEqual(1200 - SCROLLBAR_ALLOWANCE_PX);
    expect(total).toBeGreaterThan(1200 - SCROLLBAR_ALLOWANCE_PX - cfg.columns.length);
    expect(cfg.columns_config["Last"]).toMatchObject({ fg_mode: "disabled" });
    expect(cfg.columns_config["Symbol"]?.["column_size_override"]).toBeGreaterThan(cfg.columns_config["Class"]?.["column_size_override"] as number);
    const perf = buildViewConfig({ ...base, mode: "performance", width: 900 });
    expect(perf.columns_config["52W range"]).toMatchObject({ fg_mode: "bar", fg_gradient: 1 });
    expect(perf.columns.reduce((s, c) => s + (perf.columns_config[c]?.["column_size_override"] as number), 0)).toBeLessThanOrEqual(900 - SCROLLBAR_ALLOWANCE_PX);
    const none = buildViewConfig(base);
    expect(Object.values(none.columns_config).some((c) => "column_size_override" in c)).toBe(false);
    // A narrow panel never gets columns below the minimum (it scrolls instead).
    const narrow = buildViewConfig({ ...base, width: 200 });
    expect(narrow.columns.filter((c) => c !== FRESH_COLUMN_NAME).every((c) => (narrow.columns_config[c]?.["column_size_override"] as number) === MIN_COLUMN_WIDTH_PX)).toBe(true);
  });

  it("the widget restores the viewer with widths filling its host, and re-fits them after a host resize (debounced)", async () => {
    let fire: (() => void) | undefined;
    const observed: Element[] = [];
    const disconnect = vi.fn();
    vi.stubGlobal(
      "ResizeObserver",
      class {
        constructor(cb: () => void) {
          fire = cb;
        }
        observe(el: Element): void {
          observed.push(el);
        }
        disconnect(): void {
          disconnect();
        }
      },
    );
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    const w = mountQm(container, makeCtx(realHub(), { userState: storeWith() }));
    const host = container.querySelector(".qm__grid") as HTMLElement;
    let width = 1000;
    Object.defineProperty(host, "clientWidth", { configurable: true, get: () => width });
    await settle();
    const sum = (cfg: Record<string, unknown>): number => {
      const cc = cfg["columns_config"] as Record<string, { column_size_override?: number }>;
      return (cfg["columns"] as string[]).reduce((s, c) => s + (cc[c]?.column_size_override ?? 0), 0);
    };
    expect(observed).toEqual([host]);
    expect(sum(viewer().lastConfig())).toBeLessThanOrEqual(1000 - SCROLLBAR_ALLOWANCE_PX);
    expect(sum(viewer().lastConfig())).toBeGreaterThan(1000 - SCROLLBAR_ALLOWANCE_PX - 12);
    const restores = engine.helperCalls.length;
    width = 1400;
    fire?.();
    fire?.();
    await vi.advanceTimersByTimeAsync(RESIZE_DEBOUNCE_MS - 1);
    expect(engine.helperCalls).toHaveLength(restores);
    await vi.advanceTimersByTimeAsync(1);
    await settle();
    expect(engine.helperCalls).toHaveLength(restores + 1);
    expect(sum(viewer().lastConfig())).toBeGreaterThan(1400 - SCROLLBAR_ALLOWANCE_PX - 12);
    // An observer callback with an unchanged width restores nothing.
    fire?.();
    await vi.advanceTimersByTimeAsync(RESIZE_DEBOUNCE_MS * 2);
    await settle();
    expect(engine.helperCalls).toHaveLength(restores + 1);
    w.unmount();
    expect(disconnect).toHaveBeenCalled();
  });
});
