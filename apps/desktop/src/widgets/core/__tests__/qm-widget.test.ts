// @vitest-environment jsdom
// QM widget on the shared Perspective engine (SPEC-0008 §4.5, §7 "QM runs Perspective on the shared
// SPEC-0020 M2 engine", "Grid engine unavailable (A3.4)", "QM lists", setVisible and leak items) and
// the SPEC-0020 A6 pack rules: the A6.1 viewer lifecycle (engine helper or the #89 stand-in), no
// draw and no fixed viewer, no grid styling (A6.2), and the A6.4 worker-loss path.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PanelHost } from "../../../ui";
import { registerPanelHost } from "../../../ui";
import { clearLogs, recentLogs } from "../../../telemetry/logger";
import { encodeQuotes } from "../data/arrow";
import { DATASET_SESSION_REF } from "../data/datasets";
import { DEMO_QM_LIST } from "../data/demo-securities";
import { demoDataset } from "../data/fixtures";
import { createMemoryUserState, resetDemoUserState } from "../data/user-state";
import { DEMO_INSTANT_MS } from "../data/types";
import {
  mountQm,
  QM_EMPTY_LEAD,
  QM_EMPTY_REST,
  QM_ENGINE_LEAD,
  QM_ENGINE_REST,
  QM_PERFORMANCE_HEADERS,
  QM_QUOTE_HEADERS,
  viewHeaders,
} from "../qm";
import { FRESH_COLUMN_NAME, gridColumnByName, LOCAL_DAY_COLUMN, TZ_OFFSET_COLUMN } from "../qm/grid-columns";
import { LISTS_NS, ORDER_KEY, serializeListDoc } from "../qm/lists/doc";
import {
  createFakeHub,
  createMockHub,
  defineFakeViewer,
  engine,
  makeCtx,
  settle,
  viewers,
  type FakeHub,
  type FakeViewer,
} from "./helpers/qm-fakes";

vi.mock("../../../ui/engines/perspective", async () => (await import("./helpers/qm-fakes")).fakePerspectiveModule());

const ITEMS = DEMO_QM_LIST.slice(0, 3).map((i) => ({ figi: i.figi, symbol: i.symbol }));
const [A, B] = ITEMS as [{ figi: string; symbol: string }, { figi: string; symbol: string }];

function realHub(): FakeHub {
  return createFakeHub(async (req) => {
    const r = req as { kind: string; dataset?: string; key?: string };
    if (r.kind === "dataset" && r.dataset === DATASET_SESSION_REF && r.key !== undefined) {
      return demoDataset(DATASET_SESSION_REF, r.key) ?? new ArrayBuffer(0);
    }
    throw { kind: "invalid_request" };
  });
}

function storeWith(items: readonly { figi: string; symbol: string }[] = ITEMS) {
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

function quote(figi: string, last: number | null, tsMs = DEMO_INSTANT_MS): ArrayBuffer {
  return encodeQuotes([{ figi, tsNs: tsMs * 1e6, bid: Number.NaN, ask: Number.NaN, last: last ?? Number.NaN, bidSize: Number.NaN, askSize: Number.NaN, volume: Number.NaN }]);
}

function viewer(): FakeViewer {
  const v = viewers[viewers.length - 1];
  if (v === undefined) throw new Error("no viewer");
  return v;
}

function table() {
  const t = engine.clients[engine.clients.length - 1]?.tables[0];
  if (t === undefined) throw new Error("no table");
  return t;
}

function key(target: EventTarget, init: KeyboardEventInit): KeyboardEvent {
  const ev = new KeyboardEvent("keydown", { bubbles: true, cancelable: true, ...init });
  target.dispatchEvent(ev);
  return ev;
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
  container.remove();
  document.body.replaceChildren();
});

describe("QM on the shared Perspective engine (A3.2)", () => {
  it("takes one lease, creates the viewer after it and in flow, runs the A6.1 stand-in (load, restore, flush, resize), never draws, releases on unmount", async () => {
    const WorkerSpy = vi.fn();
    vi.stubGlobal("Worker", WorkerSpy);
    const hub = realHub();
    const w = mountQm(container, makeCtx(hub, { userState: storeWith() }));
    expect(container.querySelector("perspective-viewer")).toBeNull(); // created only after acquire resolves
    await settle();
    expect(engine.acquired).toBe(1);
    const client = engine.clients[0];
    const v = viewer();
    // Pre-M2.1 engine (no restorePerspectiveViewer export): the #89 shim runs the A6.1 steps itself.
    expect(engine.helperCalls).toEqual([]);
    expect(v.load).toHaveBeenCalledTimes(1);
    expect(v.load.mock.calls[0]?.[0]).toBe(client); // the client, never a table
    expect(v.calls).toEqual(["load", "restore", "flush", "resize"]);
    expect(v.connectedAtRestore).toEqual([true]);
    const t = table();
    expect(t.options).toEqual({ index: "figi", name: t.name });
    const cfg = v.lastConfig();
    expect(cfg["table"]).toBe(t.name);
    expect(cfg["plugin"]).toBe("Datagrid");
    // A later restore (mode switch) loads nothing again: restore, flush, resize only.
    [...container.querySelectorAll<HTMLButtonElement>(".ui-seg__item")].find((b) => b.textContent === "Performance")?.click();
    await settle();
    expect(v.load).toHaveBeenCalledTimes(1);
    expect(v.calls).toEqual(["load", "restore", "flush", "resize", "restore", "flush", "resize"]);
    // No manual draw, no plugin access, no fixed viewer, no inline style (A6.1, A6.2).
    expect(v.plugin.draw).not.toHaveBeenCalled();
    expect(v.getPlugin).not.toHaveBeenCalled();
    expect(getComputedStyle(v).position).not.toBe("fixed");
    expect(v.style.position).not.toBe("fixed");
    expect(v.getAttribute("style")).toBeNull();
    expect(v.parentElement?.classList.contains("qm__grid")).toBe(true);
    expect(WorkerSpy).not.toHaveBeenCalled();
    w.unmount();
    await settle();
    expect(engine.released).toBe(1);
    expect(v.deleted).toBe(1);
    expect(v.isConnected).toBe(false);
    expect(t.deleted).toBe(true);
    vi.unstubAllGlobals();
  });

  it("with an M2.1 engine, restores only through restorePerspectiveViewer: once per viewer, with the lease and the table config", async () => {
    engine.exportRestore = true;
    const hub = realHub();
    const w = mountQm(container, makeCtx(hub, { userState: storeWith() }));
    await settle();
    const v = viewer();
    expect(engine.helperCalls).toHaveLength(1);
    const call = engine.helperCalls[0];
    expect(call?.viewer).toBe(v);
    expect((call?.lease as { client: unknown }).client).toBe(engine.clients[0]);
    expect(call?.config["table"]).toBe(table().name);
    expect(call?.config["plugin"]).toBe("Datagrid");
    expect(v.connectedAtRestore).toEqual([true]);
    expect(v.load).not.toHaveBeenCalled();
    expect(v.restore).not.toHaveBeenCalled();
    expect(v.flush).not.toHaveBeenCalled();
    expect(v.resize).not.toHaveBeenCalled();
    expect(v.plugin.draw).not.toHaveBeenCalled();
    expect(v.getPlugin).not.toHaveBeenCalled();
    expect(getComputedStyle(v).position).not.toBe("fixed");
    // Every later restore goes through the helper too.
    [...container.querySelectorAll<HTMLButtonElement>(".ui-seg__item")].find((b) => b.textContent === "Performance")?.click();
    await settle();
    expect(engine.helperCalls).toHaveLength(2);
    expect(engine.helperCalls.every((c) => c.viewer === v)).toBe(true);
    expect(v.load).not.toHaveBeenCalled();
    expect(v.restore).not.toHaveBeenCalled();
    w.unmount();
    await settle();
    expect(engine.released).toBe(1);
  });

  it("passes every quote ArrayBuffer to table.update unchanged (identity), with no decoding on the way", async () => {
    const hub = realHub();
    const w = mountQm(container, makeCtx(hub, { userState: storeWith() }));
    await settle();
    expect(hub.topics.sort()).toEqual(ITEMS.map((i) => `market:quote:${i.figi}`).sort());
    const t = table();
    const sent: ArrayBuffer[] = [];
    for (const it of ITEMS) {
      const buf = quote(it.figi, 100);
      sent.push(buf);
      hub.emit(`market:quote:${it.figi}`, buf);
    }
    const buffers = t.update.mock.calls.map((c) => c[0]).filter((x): x is ArrayBuffer => x instanceof ArrayBuffer);
    expect(buffers).toHaveLength(3);
    sent.forEach((b, i) => expect(buffers[i]).toBe(b));
    expect(sent.every((b) => b.byteLength > 0)).toBe(true); // not detached
    w.unmount();
  });

  it("creates zero table elements and shows the exact §4.5 column sets", async () => {
    const hub = realHub();
    const w = mountQm(container, makeCtx(hub, { userState: storeWith() }));
    await settle();
    expect(document.querySelectorAll("table").length).toBe(0);
    const quoteCols = viewer().lastConfig()["columns"] as string[];
    expect(quoteCols).toEqual(["Symbol", "Class", "Last", "Net", "%", "Bid", "Ask", "Volume", "Time", FRESH_COLUMN_NAME]);
    expect(FRESH_COLUMN_NAME.trim()).toBe(""); // the freshness column's header is blank (§4.5)
    expect(viewHeaders(quoteCols.map((n) => gridColumnByName(n)?.key ?? n))).toEqual(QM_QUOTE_HEADERS);
    expect(QM_QUOTE_HEADERS).toEqual(["Symbol", "Class", "Last", "Net", "%", "Bid", "Ask", "Volume", "Time", ""]);
    const exprs = viewer().lastConfig()["expressions"] as Record<string, string>;
    expect(Object.keys(exprs)).toEqual(expect.arrayContaining(["updated_utc"])); // hidden but present
    // Performance view through the toolbar Segmented.
    const perf = [...container.querySelectorAll<HTMLButtonElement>(".ui-seg__item")].find((b) => b.textContent === "Performance");
    perf?.click();
    await settle();
    const perfCols = viewer().lastConfig()["columns"] as string[];
    expect(perfCols).toEqual(["Symbol", "Last", "%", "5D %", "1M %", "YTD %", "52W range"]);
    expect(viewHeaders(perfCols.map((n) => gridColumnByName(n)?.key ?? n))).toEqual(QM_PERFORMANCE_HEADERS);
    expect((viewer().lastConfig()["columns_config"] as Record<string, Record<string, unknown>>)["52W range"]?.["fg_mode"]).toBe("bar");
    expect(document.querySelectorAll("table").length).toBe(0);
    w.unmount();
  });

  it("row click calls onNavigateSymbol; double-click opens DES through C3", async () => {
    const hub = realHub();
    const openFunction = vi.fn();
    const ctx = makeCtx(hub, { userState: storeWith(), openFunction });
    const w = mountQm(container, ctx);
    await settle();
    viewer().dispatchEvent(new CustomEvent("perspective-click", { detail: { row: { Symbol: B.symbol }, column_names: ["Last"], config: {} } }));
    expect(ctx.onNavigateSymbol).toHaveBeenCalledWith(B.figi, B.symbol);
    // A6.2: the selection is named in the footer, never drawn inside the grid.
    expect(container.querySelector(".qm__foot")?.textContent).toBe(`3 securities · list order · selected ${B.symbol}`);
    viewer().dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    expect(openFunction).toHaveBeenCalledWith("DES", { figi: B.figi, symbolDisplay: B.symbol });
    w.unmount();
  });

  it("Datagrid header clicks become the §4.5.1 three-state sort (missing last, list order last); its own restores are ignored", async () => {
    const hub = realHub();
    const w = mountQm(container, makeCtx(hub, { userState: storeWith() }));
    await settle();
    const v = viewer();
    const restores = v.restores.length;
    // The fake re-emits "perspective-config-update" after every restore (as 5.12.0 does): no loop.
    await settle();
    expect(v.restores.length).toBe(restores);
    // The Datagrid's own header click on "%" (override_sort: a new header starts at desc).
    v.emitConfig([["%", "desc"]]);
    await settle();
    let cfg = v.lastConfig();
    expect(cfg["sort"]).toEqual([["__missing_pct", "asc"], ["%", "desc"], ["list_index", "asc"]]);
    expect((cfg["expressions"] as Record<string, string>)["__missing_pct"]).toBe('if (is_null("last") or is_null("prev_close")) { 1 } else { 0 }');
    // Second click: the Datagrid rotates "%" desc → asc.
    v.emitConfig([["%", "asc"]]);
    await settle();
    cfg = v.lastConfig();
    expect(cfg["sort"]).toEqual([["__missing_pct", "asc"], ["%", "asc"], ["list_index", "asc"]]);
    // Third click: asc → none → list order.
    v.emitConfig([]);
    await settle();
    expect(v.lastConfig()["sort"]).toEqual([["list_index", "asc"]]);
    // Time sorts by the hidden datetime; a second click rotates it although the Datagrid restarts at desc.
    v.emitConfig([["Time", "desc"]]);
    await settle();
    expect(v.lastConfig()["sort"]).toEqual([["__missing_time", "asc"], ["updated_utc", "desc"], ["list_index", "asc"]]);
    v.emitConfig([["Time", "desc"]]);
    await settle();
    expect(v.lastConfig()["sort"]).toEqual([["__missing_time", "asc"], ["updated_utc", "asc"], ["list_index", "asc"]]);
    // The freshness column is not sortable: the pack's sort is restored unchanged.
    v.emitConfig([[FRESH_COLUMN_NAME, "desc"]]);
    await settle();
    expect(v.lastConfig()["sort"]).toEqual([["__missing_time", "asc"], ["updated_utc", "asc"], ["list_index", "asc"]]);
    expect(container.querySelector(".qm__foot")?.textContent).toBe("3 securities · sorted by Time ascending");
    w.unmount();
  });

  it("panel host: export CSV of the view, settings, title suffix, busy; demo data on the mock hub", async () => {
    const host = fakeHost();
    registerPanelHost(container, host);
    const hub = createMockHub();
    const ctxDemo = makeCtx(hub);
    const w = mountQm(container, ctxDemo);
    await settle();
    expect(host.calls["setDemoData"]?.some((c) => c[0] === true)).toBe(true);
    // Demo inputs report "*" (§4.6).
    expect(vi.mocked(ctxDemo.onFreshnessChange).mock.calls.at(-1)?.[0]).toMatchObject({ code: "*", sourceProvider: "demo" });
    expect(container.querySelector(".ui-demo-badge")).toBeNull(); // the host label is used instead
    expect(host.calls["setTitleSuffix"]?.at(-1)?.[0]).toBe("MAIN");
    expect(host.calls["setBusy"]?.map((c) => c[0])).toEqual([true, false]);
    // Demo mode seeds the demo list (16 securities) and subscribes each quote topic.
    expect(table().rows.size).toBe(DEMO_QM_LIST.length);
    expect(new Set(hub.topics)).toEqual(new Set(DEMO_QM_LIST.map((i) => `market:quote:${i.figi}`)));
    const exp = host.calls["setExportHandler"]?.at(-1);
    expect(exp?.[1]).toEqual(["csv"]);
    const handler = exp?.[0] as (f: "csv") => Promise<{ filename: string; mime: string; data: string }>;
    const res = await handler("csv");
    expect(res.mime).toBe("text/csv");
    expect(res.data.split("\n")).toHaveLength(DEMO_QM_LIST.length + 1);
    expect(table().views.every((v) => v.deleted)).toBe(true);
    const render = host.calls["setSettingsRenderer"]?.at(-1)?.[0] as (c: HTMLElement) => () => void;
    const box = document.createElement("div");
    const dispose = render(box);
    expect(box.textContent).toContain("Columns");
    expect(box.textContent).toContain("Export JSON");
    dispose();
    expect(box.childElementCount).toBe(0);
    w.unmount();
    expect(host.calls["setDemoData"]?.at(-1)?.[0]).toBe(false);
    expect(host.calls["setExportHandler"]?.at(-1)?.[0]).toBeUndefined();
  });

  it("without a host the Demo data badge is rendered in the body", async () => {
    const w = mountQm(container, makeCtx(createMockHub()));
    await settle();
    expect(container.querySelector(".ui-demo-badge")?.textContent).toBe("Demo data");
    w.unmount();
    expect(container.childElementCount).toBe(0);
  });

  it("an empty list shows the §4.5 statement", async () => {
    const w = mountQm(container, makeCtx(realHub(), { userState: createMemoryUserState() }));
    await settle();
    const overlay = container.querySelector(".qm__overlay");
    expect(overlay?.hasAttribute("hidden")).toBe(false);
    expect(overlay?.textContent).toBe(`${QM_EMPTY_LEAD} ${QM_EMPTY_REST}`);
    w.unmount();
  });

  it("adds a security by FIGI and a pasted block; unresolved tokens are named", async () => {
    const hub = realHub();
    const store = createMemoryUserState();
    const resolveIdentity = vi.fn(async (q: { symbol: string }) =>
      q.symbol === "AVGO" ? { figi: B.figi, symbolDisplay: "AVGO", assetClass: "EQ", exchange: "XNAS", resolution: "deterministic_verified" as const } : undefined,
    );
    const w = mountQm(container, makeCtx(hub, { userState: store, resolveIdentity }));
    await settle();
    const input = container.querySelector<HTMLInputElement>(".qm__add input");
    if (input === null) throw new Error("no add input");
    input.value = A.figi;
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect(table().rows.has(A.figi)).toBe(true);
    const paste = new Event("paste", { bubbles: true, cancelable: true }) as Event & { clipboardData: unknown };
    paste.clipboardData = { getData: () => "ticker\nAVGO, ZZZQ" };
    input.dispatchEvent(paste);
    await settle();
    expect(table().rows.has(B.figi)).toBe(true);
    expect(container.querySelector(".qm__note")?.textContent).toBe("Not found: ZZZQ");
    const saved = JSON.parse((await store.get(LISTS_NS, "MAIN")) ?? "{}") as { items: { figi: string }[] };
    expect(saved.items.map((i) => i.figi)).toEqual([A.figi, B.figi]);
    w.unmount();
  });
});

describe("Grid engine unavailable (A3.4)", () => {
  it("shows exactly the statement, disables the toolbar, subscribes nothing, logs one warning, unmounts cleanly", async () => {
    vi.useFakeTimers();
    engine.fail = true;
    const g = globalThis as unknown as { process?: { on(e: string, f: (r: unknown) => void): void; off(e: string, f: (r: unknown) => void): void } };
    const unhandled: unknown[] = [];
    const onUnhandled = (r: unknown): void => {
      unhandled.push(r);
    };
    g.process?.on("unhandledRejection", onUnhandled);
    const hub = realHub();
    const host = fakeHost();
    registerPanelHost(container, host);
    const w = mountQm(container, makeCtx(hub, { userState: storeWith() }));
    await settle();
    const overlay = container.querySelector(".qm__overlay");
    expect(overlay?.hasAttribute("hidden")).toBe(false);
    expect(overlay?.textContent).toBe(`${QM_ENGINE_LEAD} ${QM_ENGINE_REST}`);
    expect(overlay?.textContent).toBe("Grid engine unavailable. Other panels keep working; restart Sentinel to retry.");
    const controls = [...container.querySelectorAll<HTMLButtonElement | HTMLInputElement>(".qm__toolbar button, .qm__toolbar input")];
    expect(controls.length).toBeGreaterThanOrEqual(4);
    expect(controls.every((c) => c.disabled)).toBe(true);
    expect(container.querySelector(".qm__toolbar")?.getAttribute("aria-disabled")).toBe("true");
    expect(hub.topics).toEqual([]);
    expect(document.querySelectorAll("table").length).toBe(0);
    expect(container.querySelector("perspective-viewer")).toBeNull();
    const warns = recentLogs().filter((r) => r.level === "warn");
    expect(warns).toHaveLength(1);
    expect(warns[0]?.message).toBe("perspective engine unavailable");
    expect(warns[0]?.fields).toEqual({ panel: "qm-1" });
    expect(JSON.stringify(warns[0])).not.toContain("failed to start");
    // Nothing retries.
    await vi.advanceTimersByTimeAsync(120_000);
    expect(engine.acquired).toBe(1);
    expect(host.calls["setExportHandler"]).toBeUndefined();
    w.unmount();
    await settle();
    expect(container.childElementCount).toBe(0);
    expect(engine.released).toBe(0);
    g.process?.off("unhandledRejection", onUnhandled);
    expect(unhandled).toEqual([]);
  });
});

describe("worker lost after start (SPEC-0020 A6.4, A3.4 statement)", () => {
  type Proc = { on(e: string, f: (r: unknown) => void): void; off(e: string, f: (r: unknown) => void): void };
  const proc = (globalThis as unknown as { process?: Proc }).process;

  it("lease.lost rejects → viewer removed without awaiting any viewer/client call, topics unsubscribed, lease released, one warning, the statement; unmount stays clean", async () => {
    engine.withLost = true;
    engine.deleteHangs = true; // a call on a lost client can hang: removal must not wait for it
    const unhandled: unknown[] = [];
    const onUnhandled = (r: unknown): void => {
      unhandled.push(r);
    };
    proc?.on("unhandledRejection", onUnhandled);
    const hub = realHub();
    const host = fakeHost();
    registerPanelHost(container, host);
    const w = mountQm(container, makeCtx(hub, { userState: storeWith() }));
    await settle();
    const v = viewer();
    const t = table();
    expect(v.isConnected).toBe(true);
    expect(hub.active.size).toBe(3);
    clearLogs();
    engine.lose();
    await Promise.resolve(); // the rejection settles; nothing else is awaited
    expect(v.isConnected).toBe(false);
    expect(container.querySelector("perspective-viewer")).toBeNull();
    expect(v.delete).not.toHaveBeenCalled();
    expect(t.delete).not.toHaveBeenCalled();
    expect(engine.released).toBe(1);
    expect(hub.active.size).toBe(0);
    const overlay = container.querySelector(".qm__overlay");
    expect(overlay?.hasAttribute("hidden")).toBe(false);
    expect(overlay?.textContent).toBe("Grid engine unavailable. Other panels keep working; restart Sentinel to retry.");
    const controls = [...container.querySelectorAll<HTMLButtonElement | HTMLInputElement>(".qm__toolbar button, .qm__toolbar input")];
    expect(controls.every((c) => c.disabled)).toBe(true);
    const warns = recentLogs().filter((r) => r.level === "warn");
    expect(warns).toHaveLength(1);
    expect(warns[0]?.message).toBe("perspective engine unavailable");
    expect(warns[0]?.fields).toEqual({ panel: "qm-1" });
    expect(JSON.stringify(recentLogs())).not.toContain("stopped");
    expect(container.textContent).not.toContain("stopped");
    expect(host.calls["setExportHandler"]?.at(-1)?.[0]).toBeUndefined();
    // Keys do nothing, nothing retries, no further table write.
    const writes = t.update.mock.calls.length;
    key(container.querySelector<HTMLElement>(".qm__grid") ?? container, { key: "ArrowDown" });
    await settle();
    expect(t.update.mock.calls.length).toBe(writes);
    expect(engine.acquired).toBe(1);
    w.unmount();
    await settle();
    expect(container.childElementCount).toBe(0);
    expect(engine.released).toBe(1);
    expect(recentLogs().filter((r) => r.level === "warn")).toHaveLength(1);
    await new Promise((r) => setTimeout(r, 0));
    proc?.off("unhandledRejection", onUnhandled);
    expect(unhandled).toEqual([]);
  });

  it("a loss before the grid exists leaves no viewer; a loss after unmount is a no-op", async () => {
    engine.withLost = true;
    const unhandled: unknown[] = [];
    const onUnhandled = (r: unknown): void => {
      unhandled.push(r);
    };
    proc?.on("unhandledRejection", onUnhandled);
    const hub = realHub();
    const w = mountQm(container, makeCtx(hub, { userState: storeWith() }));
    await Promise.resolve();
    await Promise.resolve();
    expect(engine.lostRejects).toHaveLength(1); // the lease resolved and its `lost` is observed
    engine.lose();
    await settle();
    expect(container.querySelector("perspective-viewer")).toBeNull();
    expect(container.querySelector(".qm__overlay")?.textContent).toBe(`${QM_ENGINE_LEAD} ${QM_ENGINE_REST}`);
    expect(hub.active.size).toBe(0);
    expect(engine.released).toBe(1);
    w.unmount();
    expect(engine.released).toBe(1);

    // Mounted, unmounted, then the (released) lease's `lost` rejects anyway: nothing happens.
    clearLogs();
    const w2 = mountQm(container, makeCtx(hub, { userState: storeWith() }));
    await settle();
    w2.unmount();
    await settle();
    engine.lose();
    await settle();
    expect(recentLogs().filter((r) => r.level === "warn")).toEqual([]);
    expect(container.childElementCount).toBe(0);
    expect(engine.released).toBe(2);
    await new Promise((r) => setTimeout(r, 0));
    proc?.off("unhandledRejection", onUnhandled);
    expect(unhandled).toEqual([]);
  });
});

describe("keyboard (§4.5 Interaction, §4.5.1 undo keys)", () => {
  it("consumes Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y only in the grid or toolbar, outside text inputs, with a non-empty stack", async () => {
    const hub = realHub();
    const store = storeWith();
    const w = mountQm(container, makeCtx(hub, { userState: store }));
    await settle();
    const reached = vi.fn();
    document.addEventListener("keydown", reached);
    const grid = container.querySelector<HTMLElement>(".qm__grid");
    const filter = container.querySelector<HTMLInputElement>(".qm__filter input");
    const select = container.querySelector<HTMLElement>(".qm__list");
    if (grid === null || filter === null || select === null) throw new Error("missing parts");

    // Empty stack: not consumed.
    let ev = key(grid, { key: "z", ctrlKey: true });
    expect(ev.defaultPrevented).toBe(false);
    expect(reached).toHaveBeenCalledTimes(1);

    // Make one change (Delete on the selected row) so the undo stack is non-empty.
    viewer().dispatchEvent(new CustomEvent("perspective-click", { detail: { row: { Symbol: A.symbol } } }));
    ev = key(grid, { key: "Delete" });
    expect(ev.defaultPrevented).toBe(true);
    await settle();
    expect(table().rows.has(A.figi)).toBe(false);
    reached.mockClear();

    // In a text input: not consumed.
    ev = key(filter, { key: "z", ctrlKey: true });
    expect(ev.defaultPrevented).toBe(false);
    expect(reached).toHaveBeenCalledTimes(1);
    // Outside the QM: not consumed.
    ev = key(document.body, { key: "z", ctrlKey: true });
    expect(reached).toHaveBeenCalledTimes(2);
    // In the grid with a non-empty stack: consumed, and the shell's document listener never sees it.
    ev = key(grid, { key: "z", ctrlKey: true });
    expect(ev.defaultPrevented).toBe(true);
    expect(reached).toHaveBeenCalledTimes(2);
    await settle();
    expect(table().rows.has(A.figi)).toBe(true);
    // Redo stack non-empty: Ctrl+Shift+Z consumed from the toolbar (the list Select).
    ev = key(select, { key: "Z", ctrlKey: true, shiftKey: true });
    expect(ev.defaultPrevented).toBe(true);
    expect(reached).toHaveBeenCalledTimes(2);
    await settle();
    expect(table().rows.has(A.figi)).toBe(false);
    // Redo stack now empty: Ctrl+Y passes through.
    ev = key(grid, { key: "y", ctrlKey: true });
    expect(ev.defaultPrevented).toBe(false);
    expect(reached).toHaveBeenCalledTimes(3);
    // Undo, then Ctrl+Y redoes and is consumed.
    key(grid, { key: "z", ctrlKey: true });
    await settle();
    ev = key(grid, { key: "y", ctrlKey: true });
    expect(ev.defaultPrevented).toBe(true);
    document.removeEventListener("keydown", reached);
    w.unmount();
  });

  it("↑/↓ move the selection, Enter navigates, / focuses the filter; global keys are never consumed", async () => {
    const hub = realHub();
    const ctx = makeCtx(hub, { userState: storeWith() });
    const w = mountQm(container, ctx);
    await settle();
    const grid = container.querySelector<HTMLElement>(".qm__grid");
    const filter = container.querySelector<HTMLInputElement>(".qm__filter input");
    if (grid === null || filter === null) throw new Error("missing parts");
    expect(key(grid, { key: "ArrowDown" }).defaultPrevented).toBe(true);
    await settle();
    expect(key(grid, { key: "ArrowDown" }).defaultPrevented).toBe(true);
    await settle();
    expect(container.querySelector(".qm__foot")?.textContent).toBe(`3 securities · list order · selected ${B.symbol}`);
    expect(key(grid, { key: "Enter" }).defaultPrevented).toBe(true);
    expect(ctx.onNavigateSymbol).toHaveBeenLastCalledWith(B.figi, B.symbol);
    key(grid, { key: "ArrowUp" });
    await settle();
    key(grid, { key: "Enter" });
    expect(ctx.onNavigateSymbol).toHaveBeenLastCalledWith(A.figi, A.symbol);
    expect(key(grid, { key: "/" }).defaultPrevented).toBe(true);
    expect(document.activeElement).toBe(filter);
    // "/" typed inside the filter is text, not a shortcut.
    expect(key(filter, { key: "/" }).defaultPrevented).toBe(false);
    for (const init of [
      { key: "k", ctrlKey: true },
      { key: "`" },
      { key: "§" },
      { key: "F1" },
      { key: "Tab" },
      { key: "ArrowDown", shiftKey: true },
      { key: "ArrowDown", altKey: true },
      { key: "ArrowUp", ctrlKey: true, altKey: true },
      { key: "t", ctrlKey: true },
      { key: "w", ctrlKey: true },
      { key: "Tab", ctrlKey: true },
      { key: "s", ctrlKey: true },
      { key: "Escape" },
    ]) {
      expect(key(grid, init).defaultPrevented).toBe(false);
    }
    w.unmount();
  });
});

describe("cells come from the view config only (A6.2): freshness code, exchange clock, labels", () => {
  it("writes the per-row freshness code (A, then S after 30 s of silence) and the exchange clock of each row's MIC; no inline style on the viewer", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(DEMO_INSTANT_MS);
    const hub = realHub();
    const unknown = { figi: "BCG000000017", symbol: "ZZ" };
    const ctx = makeCtx(hub, { userState: storeWith([A, unknown]) });
    const w = mountQm(container, ctx);
    await settle();
    const t = table();
    // Exchange clock: NVDA is XNAS (New York, UTC-5 in December), an unknown MIC is UTC (§4.5.1).
    const day = (off: number): number => Math.floor((DEMO_INSTANT_MS + off) / 86_400_000);
    expect(t.rows.get(A.figi)?.[TZ_OFFSET_COLUMN]).toBe(-5 * 3_600_000);
    expect(t.rows.get(A.figi)?.[LOCAL_DAY_COLUMN]).toBe(day(-5 * 3_600_000));
    expect(t.rows.get(unknown.figi)?.[TZ_OFFSET_COLUMN]).toBe(0);
    expect(t.rows.get(unknown.figi)?.[LOCAL_DAY_COLUMN]).toBe(day(0));
    // Display labels: the grid's Symbol shows the label only, never the FIGI.
    expect(t.rows.get(A.figi)?.["symbol"]).toBe(A.symbol);
    expect(t.rows.get(A.figi)?.["fresh"]).toBeUndefined();
    hub.emit(`market:quote:${A.figi}`, quote(A.figi, 100), { updatedAtUtc: new Date(DEMO_INSTANT_MS).toISOString() });
    expect(t.rows.get(A.figi)?.["fresh"]).toBe("A");
    expect(vi.mocked(ctx.onFreshnessChange).mock.calls.at(-1)?.[0].code).toBe("A");
    const writes = t.update.mock.calls.length;
    hub.emit(`market:quote:${A.figi}`, quote(A.figi, 101));
    expect(t.update.mock.calls.length).toBe(writes + 1); // unchanged code: only the quote buffer is written
    // Silence past 30 s: the row's code is S (per-row stale), and the panel reports S (D5).
    await vi.advanceTimersByTimeAsync(36_000);
    expect(t.rows.get(A.figi)?.["fresh"]).toBe("S");
    expect(vi.mocked(ctx.onFreshnessChange).mock.calls.at(-1)?.[0].code).toBe("S");
    expect(viewer().getAttribute("style")).toBeNull();
    w.unmount();
  });

  it("duplicate symbols get unique labels, and a click on either label resolves to its own FIGI", async () => {
    const hub = realHub();
    const twin = { figi: "BCG000000017", symbol: A.symbol };
    const ctx = makeCtx(hub, { userState: storeWith([A, twin]) });
    const w = mountQm(container, ctx);
    await settle();
    expect(table().rows.get(twin.figi)?.["symbol"]).toBe(`${A.symbol} (2)`);
    viewer().dispatchEvent(new CustomEvent("perspective-click", { detail: { row: { Symbol: `${A.symbol} (2)` } } }));
    expect(ctx.onNavigateSymbol).toHaveBeenLastCalledWith(twin.figi, A.symbol);
    viewer().dispatchEvent(new CustomEvent("perspective-click", { detail: { row: { Symbol: A.symbol } } }));
    expect(ctx.onNavigateSymbol).toHaveBeenLastCalledWith(A.figi, A.symbol);
    w.unmount();
  });
});

describe("lifecycle (§4.2)", () => {
  it("setVisible(false) stops demo ticks and polls; frames only mark dirty until visible", async () => {
    vi.useFakeTimers();
    const hub = createMockHub();
    const w = mountQm(container, makeCtx(hub));
    await vi.advanceTimersByTimeAsync(0);
    await settle();
    const t = table();
    await vi.advanceTimersByTimeAsync(1000);
    const before = t.update.mock.calls.filter((c) => c[0] instanceof ArrayBuffer).length;
    expect(before).toBeGreaterThan(DEMO_QM_LIST.length); // 2 Hz demo ticks are flowing
    w.setVisible(false);
    expect(vi.getTimerCount()).toBe(0);
    const hidden = t.update.mock.calls.length;
    await vi.advanceTimersByTimeAsync(5000);
    expect(t.update.mock.calls.length).toBe(hidden);
    w.setVisible(true);
    await vi.advanceTimersByTimeAsync(1000);
    expect(t.update.mock.calls.length).toBeGreaterThan(hidden);
    w.unmount();
    expect(vi.getTimerCount()).toBe(0);
  });

  it("20 mount/unmount cycles: one lease each, released; viewer/table/views deleted; topics unsubscribed; no growth", async () => {
    const hub = realHub();
    const docListeners = vi.spyOn(document, "addEventListener");
    const baseline = document.body.querySelectorAll("*").length;
    for (let i = 0; i < 20; i++) {
      const w = mountQm(container, makeCtx(hub, { userState: storeWith() }));
      await settle();
      if (i % 2 === 1) w.setVisible(false);
      w.unmount();
      await settle();
    }
    expect(engine.acquired).toBe(20);
    expect(engine.released).toBe(20);
    expect(viewers).toHaveLength(20);
    expect(viewers.every((v) => v.deleted === 1 && !v.isConnected)).toBe(true);
    expect(viewers.every((v) => v.plugin.draw.mock.calls.length === 0 && v.getPlugin.mock.calls.length === 0)).toBe(true);
    const tables = engine.clients.flatMap((c) => c.tables);
    expect(tables).toHaveLength(20);
    expect(tables.every((t) => t.deleted && t.views.every((v) => v.deleted))).toBe(true);
    expect(hub.active.size).toBe(0);
    expect(container.childElementCount).toBe(0);
    expect(document.body.querySelectorAll("*").length).toBe(baseline);
    expect(docListeners).not.toHaveBeenCalled();
    docListeners.mockRestore();
  });

  it("unmount before the engine resolves releases the late lease and creates nothing", async () => {
    const w = mountQm(container, makeCtx(realHub(), { userState: storeWith() }));
    w.unmount();
    await settle();
    expect(engine.acquired).toBe(1);
    expect(engine.released).toBe(1);
    expect(viewers).toHaveLength(0);
  });
});

describe("perf (§5)", () => {
  it("main-thread work for one 16 ms batch (8 quote frames) < 8.33 ms", async () => {
    const items = DEMO_QM_LIST.map((i) => ({ figi: i.figi, symbol: i.symbol }));
    const hub = realHub();
    const w = mountQm(container, makeCtx(hub, { userState: storeWith(items) }));
    await settle();
    const buffers = items.slice(0, 8).map((it) => quote(it.figi, 100));
    const samples: number[] = [];
    for (let run = 0; run < 60; run++) {
      const t0 = performance.now();
      buffers.forEach((b, i) => hub.emit(`market:quote:${items[i]?.figi ?? ""}`, b));
      samples.push(performance.now() - t0);
    }
    const sorted = samples.slice(20).sort((a, b) => a - b);
    const median = sorted[Math.floor(sorted.length / 2)] ?? Number.NaN;
    const p95 = sorted[Math.floor(sorted.length * 0.95)] ?? Number.NaN;
    (globalThis as unknown as { process?: { stdout?: { write(s: string): void } } }).process?.stdout?.write(
      `qm batch (8 frames): median ${median.toFixed(3)} ms, p95 ${p95.toFixed(3)} ms\n`,
    );
    expect(median).toBeLessThan(8.33);
    expect(p95).toBeLessThan(8.33);
    w.unmount();
  });
});
