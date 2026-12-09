// @vitest-environment jsdom
// QM review fixes (PR #92): §4.6 demo mode for user state, unmount during an async list update, the
// exchange clock of live demo ticks, the Columns settings redraw, the toolbar before the grid
// exists, a lists-store failure, and the session_ref params.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, UserStateStore } from "../../../registry/contracts";
import type { PanelHost } from "../../../ui";
import { registerPanelHost } from "../../../ui";
import { clearLogs, recentLogs } from "../../../telemetry/logger";
import { DATASET_SESSION_REF, figiListKey } from "../data/datasets";
import { DEMO_QM_LIST } from "../data/demo-securities";
import { demoDataset } from "../data/fixtures";
import { DEMO_INSTANT_MS } from "../data/types";
import { createMemoryUserState, localStorageKey, resetDemoUserState } from "../data/user-state";
import { mountQm, QM_EMPTY_LEAD, QM_LISTS_LEAD, QM_LISTS_REST } from "../qm";
import { LOCAL_DAY_COLUMN } from "../qm/grid-columns";
import { LISTS_NS, ORDER_KEY, serializeListDoc } from "../qm/lists/doc";
import { createFakeHub, createMockHub, defineFakeViewer, engine, makeCtx, settle, viewers, type FakeHub } from "./helpers/qm-fakes";

vi.mock("../../../ui/engines/perspective", async () => (await import("./helpers/qm-fakes")).fakePerspectiveModule());

const ITEMS = DEMO_QM_LIST.slice(0, 3).map((i) => ({ figi: i.figi, symbol: i.symbol }));
const [A, B] = ITEMS as [{ figi: string; symbol: string }, { figi: string; symbol: string }];
const NOT_READY = { kind: "not_ready", detail: { component: "fetch_dataset_arrow" } };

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

/** Today's release build: every dataset and topic is not_ready, so the DEMO adapter serves (§4.6 (b)). */
function notReadyHub(): FakeHub {
  const hub = createFakeHub(() => Promise.reject(NOT_READY));
  hub.subscribeTopic = (topic) => {
    hub.topics.push(topic);
    return Promise.reject(NOT_READY);
  };
  return hub;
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

function addInput(): HTMLInputElement {
  const input = container.querySelector<HTMLInputElement>(".qm__add input");
  if (input === null) throw new Error("no add input");
  return input;
}

function add(text: string): void {
  const input = addInput();
  input.value = text;
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
}

function sessionRefQueries(hub: FakeHub): { key: string; params: Record<string, string> }[] {
  return (hub.queries as { kind: string; dataset?: string; key: string; params: Record<string, string> }[]).filter(
    (q) => q.kind === "dataset" && q.dataset === DATASET_SESSION_REF,
  );
}

let container: HTMLElement;

beforeEach(() => {
  defineFakeViewer();
  engine.reset();
  resetDemoUserState();
  localStorage.clear();
  clearLogs();
  container = document.createElement("div");
  document.body.append(container);
});

afterEach(() => {
  vi.useRealTimers();
  container.remove();
  document.body.replaceChildren();
  localStorage.clear();
});

describe("finding 1/2: §4.6 demo mode for user state = frozen workspace or a mock hub only", () => {
  it("a real hub that is not_ready keeps lists persistent (localStorage fallback) and sends no synthetic probe", async () => {
    const hub = notReadyHub();
    const host = fakeHost();
    registerPanelHost(container, host);
    const w = mountQm(container, makeCtx(hub));
    await settle();
    // Not demo mode for user state: the stored (absent) list is an empty MAIN, not the demo list.
    expect(table().rows.size).toBe(0);
    add(A.figi);
    await settle();
    expect(table().rows.has(A.figi)).toBe(true);
    // v0.1 live QM: outside demo mode no demo quote or reference stands in for a live row (§4.6 (b)
    // no longer applies to QM); the row keeps its typed missing cells and the panel is not badged.
    expect(host.calls["setDemoData"]?.some((c) => c[0] === true) ?? false).toBe(false);
    expect(table().rows.get(A.figi)?.["last"] ?? null).toBeNull();
    const stored = localStorage.getItem(localStorageKey(LISTS_NS, "MAIN"));
    expect(stored).not.toBeNull();
    expect((JSON.parse(stored ?? "{}") as { items: { figi: string }[] }).items.map((i) => i.figi)).toEqual([A.figi]);
    // No request is keyed by the demo list's FIGIs.
    const demoKey = figiListKey(DEMO_QM_LIST.map((i) => i.figi));
    expect(sessionRefQueries(hub).some((q) => q.key === demoKey)).toBe(false);
    w.unmount();
    await settle();

    // A remount (a restart) finds the list again.
    const w2 = mountQm(container, makeCtx(notReadyHub()));
    await settle();
    expect([...table().rows.keys()]).toEqual([A.figi]);
    w2.unmount();
  });

  it("a stored list with C4 on a not_ready hub is loaded from C4 and saved back to it", async () => {
    const c4 = storeWith([A]);
    const put = vi.spyOn(c4, "put");
    const w = mountQm(container, makeCtx(notReadyHub(), { userState: c4 }));
    await settle();
    expect([...table().rows.keys()]).toEqual([A.figi]);
    add(B.figi);
    await settle();
    expect(put).toHaveBeenCalledWith(LISTS_NS, "MAIN", expect.stringContaining(B.figi));
    w.unmount();
  });

  it("a mock hub is demo mode: the seeded demo list in memory, never written to the shell's C4", async () => {
    const c4 = createMemoryUserState();
    const put = vi.spyOn(c4, "put");
    const del = vi.spyOn(c4, "delete");
    const w = mountQm(container, makeCtx(createMockHub(), { userState: c4 }));
    await settle();
    expect(table().rows.size).toBe(DEMO_QM_LIST.length);
    add(ITEMS[2]?.figi ?? "");
    await settle();
    expect(put).not.toHaveBeenCalled();
    expect(del).not.toHaveBeenCalled();
    expect(localStorage.length).toBe(0);
    w.unmount();
  });
});

describe("finding 3: no subscription outlives the mount", () => {
  it("unmount while the list upsert is pending → zero open subscriptions after it resolves", async () => {
    const hub = realHub();
    const w = mountQm(container, makeCtx(hub, { userState: createMemoryUserState() }));
    await settle();
    const t = table();
    let release: (() => void) | undefined;
    t.update.mockImplementationOnce(
      () =>
        new Promise<void>((r) => {
          release = r;
        }),
    );
    add(A.figi);
    await settle();
    expect(release).toBeDefined(); // the upsert is pending
    w.unmount();
    release?.();
    await settle();
    expect(hub.topics).toEqual([]);
    expect(hub.active.size).toBe(0);
  });

  it("a subscription resolving after unmount is closed at once", async () => {
    const hub = realHub();
    const base = hub.subscribeTopic.bind(hub);
    let open: (() => void) | undefined;
    hub.subscribeTopic = (topic, cb) =>
      new Promise((resolve) => {
        open = () => void base(topic, cb).then(resolve);
      });
    const w = mountQm(container, makeCtx(hub, { userState: storeWith([A]) }));
    await settle();
    expect(open).toBeDefined();
    w.unmount();
    open?.();
    await settle();
    expect(hub.active.size).toBe(0);
  });
});

describe("finding 4: live (non-frozen) demo ticks use the real exchange day", () => {
  it("the Time column's local day is today's, not the demo instant's", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    const now = DEMO_INSTANT_MS + 3 * 86_400_000;
    vi.setSystemTime(now);
    const w = mountQm(container, makeCtx(createMockHub()));
    await vi.advanceTimersByTimeAsync(0);
    await settle();
    // NVDA is XNAS: New York, UTC-5 in December.
    const nvda = DEMO_QM_LIST.find((i) => i.symbol === "NVDA");
    if (nvda === undefined) throw new Error("NVDA missing");
    expect(table().rows.get(nvda.figi)?.[LOCAL_DAY_COLUMN]).toBe(Math.floor((now - 5 * 3_600_000) / 86_400_000));
    w.unmount();
  });
});

describe("finding 5: the Columns settings redraw from the new column set", () => {
  it("Move up and uncheck redraw with the new order and checked state", async () => {
    const host = fakeHost();
    registerPanelHost(container, host);
    const store = storeWith();
    const w = mountQm(container, makeCtx(realHub(), { userState: store }));
    await settle();
    const render = host.calls["setSettingsRenderer"]?.at(-1)?.[0] as (c: HTMLElement) => () => void;
    const box = document.createElement("div");
    document.body.append(box);
    const dispose = render(box);
    const labels = (): string[] => [...box.querySelectorAll(".qm-settings__col .ui-check__label")].map((e) => e.textContent ?? "");
    const rowOf = (label: string): HTMLElement => {
      const row = [...box.querySelectorAll<HTMLElement>(".qm-settings__col")].find((r) => r.querySelector(".ui-check__label")?.textContent === label);
      if (row === undefined) throw new Error(`no row ${label}`);
      return row;
    };
    expect(labels().slice(0, 3)).toEqual(["Symbol", "Class", "Last"]);
    rowOf("Class").querySelector<HTMLButtonElement>('button[aria-label="Move up"]')?.click();
    expect(labels().slice(0, 3)).toEqual(["Class", "Symbol", "Last"]);
    rowOf("Net").querySelector<HTMLElement>('[role="checkbox"]')?.click();
    expect(rowOf("Net").querySelector('[role="checkbox"]')?.getAttribute("aria-checked")).toBe("false");
    expect(rowOf("Net").querySelector('button[aria-label="Move up"]')).toBeNull();
    await settle();
    // The queued save wrote the same set the list shows.
    const saved = JSON.parse((await store.get(LISTS_NS, "MAIN")) ?? "{}") as { cols: string[] };
    expect(saved.cols.slice(0, 3)).toEqual(["class", "symbol", "last"]);
    expect(saved.cols).not.toContain("net");
    dispose();
    w.unmount();
  });
});

describe("finding 6: the toolbar is disabled until the grid exists", () => {
  it("disabled at mount, enabled once the grid is created; a security added then is kept", async () => {
    const store = createMemoryUserState();
    const w = mountQm(container, makeCtx(realHub(), { userState: store }));
    expect(addInput().disabled).toBe(true);
    expect(container.querySelector(".qm__toolbar")?.getAttribute("aria-disabled")).toBe("true");
    await settle();
    expect(addInput().disabled).toBe(false);
    add(A.figi);
    await settle();
    expect(table().rows.has(A.figi)).toBe(true);
    w.unmount();
  });
});

describe("finding 7: a lists-store failure is not an engine failure", () => {
  it("keeps the grid and the lease, shows the lists statement, warns once, runs on an in-memory MAIN", async () => {
    const broken: UserStateStore = {
      get: () => Promise.reject(new Error("sqlite busy")),
      put: () => Promise.reject(new Error("sqlite busy")),
      delete: () => Promise.reject(new Error("sqlite busy")),
    };
    const hub = realHub();
    const w = mountQm(container, makeCtx(hub, { userState: broken }));
    await settle();
    expect(engine.released).toBe(0);
    expect(viewers).toHaveLength(1);
    expect(viewers[0]?.isConnected).toBe(true);
    const note = container.querySelector(".qm__note");
    expect(note?.hasAttribute("hidden")).toBe(false);
    expect(note?.textContent).toBe(`${QM_LISTS_LEAD} ${QM_LISTS_REST}`);
    expect(container.querySelector(".qm__overlay")?.textContent).toBe(`${QM_EMPTY_LEAD} Add a security with the field above.`);
    const warns = recentLogs().filter((r) => r.level === "warn");
    expect(warns.map((r) => r.message)).toEqual(["qm lists unavailable"]);
    expect(addInput().disabled).toBe(false);
    add(A.figi);
    await settle();
    expect(table().rows.has(A.figi)).toBe(true);
    expect(hub.topics).toEqual([`market:quote:${A.figi}`]);
    expect(note?.textContent).toBe(`${QM_LISTS_LEAD} ${QM_LISTS_REST}`); // stays shown
    w.unmount();
    expect(engine.released).toBe(1);
  });
});

describe("finding 8: session_ref params never carry the panel's symbol", () => {
  it("a list key sends {}; a single-FIGI key sends that row's own symbol", async () => {
    const hub = realHub();
    const w = mountQm(container, makeCtx(hub, { userState: storeWith([A, ITEMS[2] ?? A]), symbolDisplay: "PETR4" }));
    await settle();
    add(B.figi);
    await settle();
    const qs = sessionRefQueries(hub);
    expect(qs.length).toBeGreaterThan(0);
    expect(qs.every((q) => q.params["symbol"] !== "PETR4")).toBe(true);
    expect(qs.filter((q) => q.key.includes(",")).every((q) => Object.keys(q.params).length === 0)).toBe(true);
    expect(qs.find((q) => q.key === B.figi)?.params).toEqual({ symbol: B.symbol });
    w.unmount();
  });

  it("the mock probe goes to the hub itself, keyed by the stored list (no demo badge on a real empty list)", async () => {
    const calls: unknown[] = [];
    const raw: DataHubClient = {
      subscribeTopic: () => Promise.reject(NOT_READY),
      queryArrowBatch: (r) => {
        calls.push(r);
        return Promise.reject(NOT_READY);
      },
      executeControlCommand: <T>() => Promise.reject<T>(new Error("no")),
    };
    const host = fakeHost();
    registerPanelHost(container, host);
    const w = mountQm(container, makeCtx(raw, { userState: createMemoryUserState() }));
    await settle();
    expect(calls).toHaveLength(1);
    expect(calls[0]).toMatchObject({ kind: "dataset", dataset: DATASET_SESSION_REF, key: "", params: {} });
    expect(host.calls["setDemoData"]?.some((c) => c[0] === true) ?? false).toBe(false);
    w.unmount();
  });
});
