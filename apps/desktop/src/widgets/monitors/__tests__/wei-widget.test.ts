// @vitest-environment jsdom
// WEI / WEIF widget (SPEC-0021 §4.3, A2): the shared Perspective engine (one lease, the A6.1 helper only,
// "Grid engine unavailable"), host-served rows through the DEMO adapter, honest labels and states, the
// keyboard table, setVisible and unmount.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { clearLogs, recentLogs } from "../../../telemetry/logger";
import { encodeTable } from "../data/arrow";
import { WEI_CASH_INDICES } from "../data/universes/wei";
import { WIDGET_REGISTRATIONS } from "../index";
import { WEI_ENGINE_LEAD, WEI_FUTURES_LEAD, WEI_HOST_LEAD, WEI_NO_MATCH_LEAD } from "../wei";

// ---- fake engine -----------------------------------------------------------------------------------------
class FakeTable {
  rows: Record<string, unknown[]> = {};
  deleted = false;
  constructor(
    readonly schema: Record<string, string>,
    readonly options: { index: string; name: string },
  ) {}
  replace = vi.fn(async (data: Record<string, unknown[]>): Promise<void> => {
    this.rows = data;
  });
  delete = vi.fn(async (): Promise<void> => {
    this.deleted = true;
  });
}

const state = {
  fail: false,
  acquired: 0,
  released: 0,
  tables: [] as FakeTable[],
  restores: [] as Record<string, unknown>[],
  lose: [] as ((e: Error) => void)[],
};

vi.mock("../../../ui/engines/perspective", () => ({
  PERSPECTIVE_THEME: {},
  perspectiveWorkerCount: () => 0,
  restorePerspectiveViewer: async (viewer: HTMLElement, _lease: unknown, config: Record<string, unknown>) => {
    if (!viewer.isConnected) throw new Error("perspective viewer is not mounted");
    state.restores.push(config);
  },
  acquirePerspective: async () => {
    state.acquired += 1;
    if (state.fail) throw new Error("perspective engine failed to start");
    let released = false;
    return {
      client: {
        table: async (schema: Record<string, string>, options: { index: string; name: string }) => {
          const t = new FakeTable(schema, options);
          state.tables.push(t);
          return t;
        },
      },
      lost: new Promise<never>((_, reject) => state.lose.push(reject)),
      release() {
        if (!released) {
          released = true;
          state.released += 1;
        }
      },
    };
  },
}));

class FakeViewer extends HTMLElement {
  delete = vi.fn(async (): Promise<void> => undefined);
}
if (customElements.get("perspective-viewer") === undefined) customElements.define("perspective-viewer", FakeViewer);

// ---- host data -------------------------------------------------------------------------------------------
const NOW_ISO = "2026-12-08T18:00:00Z";

function snapshot(personal: boolean, opts: { refreshing?: boolean } = {}): ArrayBuffer {
  const ids = WEI_CASH_INDICES.map((i) => i.id);
  const served = (id: string): boolean => personal || id === "idx:SPX";
  return encodeTable([
    { name: "instrument", type: "utf8", values: ids },
    { name: "source", type: "utf8", values: ids.map((id) => (served(id) ? (personal ? "yahoo" : "fred_alfred") : null)) },
    { name: "use_class", type: "utf8", values: ids.map(() => (personal ? "personal_use" : "official")) },
    { name: "state", type: "utf8", values: ids.map((id) => (served(id) ? (personal ? "live" : "eod") : "unavailable")) },
    { name: "reason", type: "utf8", values: ids.map((id) => (served(id) ? null : "NO_SOURCE")) },
    { name: "last", type: "f64", values: ids.map((id) => (served(id) ? 6_000 : null)) },
    { name: "last_ns", type: "ts_ns", values: ids.map((id) => (served(id) && personal ? Date.parse("2026-12-08T17:45:00Z") : null)) },
    { name: "session_date", type: "utf8", values: ids.map((id) => (served(id) ? "2026-12-08" : null)) },
    { name: "prev_close", type: "f64", values: ids.map((id) => (served(id) ? 5_950 : null)) },
    { name: "ytd_base", type: "f64", values: ids.map((id) => (served(id) ? 5_000 : null)) },
    { name: "known_at_ns", type: "ts_ns", values: ids.map((id) => (served(id) ? Date.parse(NOW_ISO) : null)) },
    { name: "spark_interval", type: "utf8", values: ids.map((id) => (served(id) ? "15m" : null)) },
    { name: "refreshing", type: "bool", values: ids.map(() => opts.refreshing === true) },
  ]);
}

function sparse(): ArrayBuffer {
  return encodeTable([
    { name: "instrument", type: "utf8", values: ["idx:SPX", "idx:SPX", "idx:SPX"] },
    { name: "ts_ns", type: "i64", values: [1e18, 1.0001e18, 1.0002e18] },
    { name: "close", type: "f64", values: [5_990, 5_995, 6_000] },
  ]);
}

interface Hub extends DataHubClient {
  readonly queries: { dataset: string; key: string; asOfUtc: string }[];
}

function hubOf(serve: (dataset: string) => Promise<ArrayBuffer>): Hub {
  const queries: Hub["queries"] = [];
  return {
    queries,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: () => Promise.reject(new Error("no")),
    queryArrowBatch: (request) => {
      if (request.kind !== "dataset") return Promise.reject(new Error("kind"));
      queries.push({ dataset: request.dataset, key: request.key, asOfUtc: request.asOfUtc });
      return serve(request.dataset);
    },
  };
}

const realHub = (personal = true): Hub => hubOf((d) => Promise.resolve(d === "mkt.index_snapshot" ? snapshot(personal) : sparse()));

function ctxOf(hub: DataHubClient, code = "WEI"): WidgetMountContext {
  return {
    panelId: "p1",
    commandCode: code,
    invokedCode: code,
    tickerGroup: "none",
    dataHub: hub,
    onFreshnessChange: vi.fn(),
    onNavigateSymbol: vi.fn(),
    openFunction: vi.fn(),
  };
}

async function settle(): Promise<void> {
  for (let i = 0; i < 12; i++) await Promise.resolve();
  await new Promise((r) => setTimeout(r, 0));
  for (let i = 0; i < 12; i++) await Promise.resolve();
}

const mount = (ctx: WidgetMountContext, host: HTMLElement): ReturnType<NonNullable<(typeof WIDGET_REGISTRATIONS)[number]>["mount"]> => {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes(ctx.commandCode));
  if (reg === undefined) throw new Error("no registration");
  return reg.mount(host, ctx);
};

const key = (target: HTMLElement, k: string): void => {
  target.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true }));
};

let host: HTMLElement;

beforeEach(() => {
  state.fail = false;
  state.acquired = 0;
  state.released = 0;
  state.tables = [];
  state.restores = [];
  state.lose = [];
  host = document.createElement("div");
  document.body.append(host);
  clearLogs();
  // jsdom has no 2D canvas: the overlay paints nothing without a context.
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});

afterEach(() => {
  host.remove();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("WEI registration", () => {
  it("registers WEI as one global widget with a delayed badge (WEIF is a batch U board)", () => {
    expect(WIDGET_REGISTRATIONS.map((r) => [...r.codes])).toEqual([["WEI"], ["GLCO", "CO"], ["MOST", "MOV"], ["IMAP", "HMAP"], ["GRID"], ["CRYP"], ["TOP", "N"], ["CENB"], ["BAS"]]);
    expect(WIDGET_REGISTRATIONS[0]?.supportedAssetClasses).toEqual([]);
    expect(WIDGET_REGISTRATIONS[0]?.freshnessMode).toBe("eod");
  });
});

describe("WEI on host data", () => {
  it("takes one lease, fills the grid grouped by region with personal-use levels, and labels them", async () => {
    const hub = realHub(true);
    const ctx = ctxOf(hub);
    const w = mount(ctx, host);
    await settle();
    expect(state.acquired).toBe(1);
    expect(hub.queries.map((q) => [q.dataset, q.key])).toEqual([
      ["mkt.index_snapshot", "WEI.CASH"],
      ["mkt.bars_sparse", "WEI.CASH"],
    ]);
    expect(Number.isFinite(Date.parse(hub.queries[0]?.asOfUtc ?? ""))).toBe(true);
    const table = state.tables[0];
    expect(table?.options.index).toBe("key");
    const labels = table?.rows["Index"] ?? [];
    expect(labels).toHaveLength(25);
    expect(labels[0]).toBe("▾ AMERICAS 6");
    expect(labels).toContain("S&P 500 *");
    expect(state.restores.at(-1)?.["columns"]).toEqual(["Index", "2D", "Value", "Net chg", "%Chg", "Δ AVAT", "Adv/Dec", "%YTD"]);
    expect(host.textContent).toContain("Personal use · delayed *");
    expect(vi.mocked(ctx.onFreshnessChange).mock.calls.at(-1)?.[0]).toMatchObject({ code: "*", sourceProvider: "personal use" });
    expect(host.querySelector(".ui-demo-badge")).toBeNull();
    // Breadth stays "—" on a live row.
    const at = labels.indexOf("S&P 500 *");
    expect(table?.rows["Adv/Dec"]?.[at]).toBe("—");
    w.unmount();
    await settle();
    expect(state.released).toBe(1);
    expect(table?.deleted).toBe(true);
    expect(host.childElementCount).toBe(0);
  });

  it("personal use off: FRED's EOD close for the S&P 500 and an honest reason for the rest", async () => {
    const ctx = ctxOf(realHub(false));
    const w = mount(ctx, host);
    await settle();
    const labels = state.tables[0]?.rows["Index"] ?? [];
    expect(labels).toContain("S&P 500 *");
    expect(labels).toContain("DAX");
    expect(host.textContent).toContain("21 indices have no level.");
    expect(host.textContent).toContain("Turn on personal-use sources in host.toml");
    expect(host.textContent).toContain("FRED close · end of day *");
    expect(vi.mocked(ctx.onFreshnessChange).mock.calls.at(-1)?.[0]).toMatchObject({ code: "*", sourceProvider: "FRED" });
    w.unmount();
  });

  it("the mock hub gets DEMO fixtures with the Demo data label", async () => {
    const ctx = ctxOf(hubOf(() => Promise.resolve(new ArrayBuffer(0))));
    const w = mount(ctx, host);
    await settle();
    expect(state.tables[0]?.rows["Index"]).toContain("S&P 500");
    expect(host.querySelector(".ui-demo-badge")?.textContent).toBe("Demo data");
    expect(vi.mocked(ctx.onFreshnessChange).mock.calls.at(-1)?.[0]).toMatchObject({ sourceProvider: "demo" });
    w.unmount();
  });

  it("a host error is a statement, never DEMO numbers", async () => {
    const w = mount(ctxOf(hubOf(() => Promise.reject({ kind: "host", detail: { code: "HOST_UNAVAILABLE" } }))), host);
    await settle();
    expect(host.textContent).toContain(WEI_HOST_LEAD);
    expect(state.acquired).toBe(0);
    // A host still starting is routine: no warning reaches the shell's status line.
    expect(recentLogs().filter((l) => l.level === "warn" || l.level === "error")).toHaveLength(0);
    w.unmount();
  });

  it("asks again soon while the host refreshes, and stops while hidden", async () => {
    vi.useFakeTimers();
    let refreshing = true;
    const hub = hubOf((d) => Promise.resolve(d === "mkt.index_snapshot" ? snapshot(true, { refreshing }) : sparse()));
    const w = mount(ctxOf(hub), host);
    await vi.advanceTimersByTimeAsync(10);
    expect(hub.queries).toHaveLength(2);
    expect(host.textContent).toContain("Refreshing…");
    refreshing = false;
    await vi.advanceTimersByTimeAsync(2_100);
    expect(hub.queries).toHaveLength(4);
    w.setVisible(false);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(hub.queries).toHaveLength(4);
    w.setVisible(true);
    await vi.advanceTimersByTimeAsync(10);
    expect(hub.queries).toHaveLength(6);
    w.unmount();
  });
});

describe("WEI states and keys", () => {
  it("invoked as WEIF, WEI opens in Futures mode with the licensed-feed statement; F toggles it", async () => {
    const w = mount({ ...ctxOf(realHub(true), "WEI"), invokedCode: "WEIF" }, host);
    await settle();
    expect(host.textContent).toContain(WEI_FUTURES_LEAD);
    expect(host.textContent).toContain("Add a BYOK futures provider in KEYS.");
    expect(state.acquired).toBe(0);
    const root = host.querySelector<HTMLElement>(".mon");
    if (root === null) throw new Error("no root");
    key(root, "F");
    await settle();
    expect(host.textContent).not.toContain(WEI_FUTURES_LEAD);
    expect(state.tables[0]?.rows["Index"]).toHaveLength(25);
    w.unmount();
  });

  it("V cycles views, / opens the filter, a filter without match states it, arrows and Space collapse a region", async () => {
    const w = mount(ctxOf(realHub(true)), host);
    await settle();
    const root = host.querySelector<HTMLElement>(".mon");
    if (root === null) throw new Error("no root");
    key(root, "V");
    await settle();
    expect(state.restores.at(-1)?.["columns"]).toEqual(["Index", "2D", "Value", "Net chg", "%Chg", "Time", "High", "Low", "%YTD"]);
    key(root, "ArrowDown"); // the AMERICAS header
    key(root, " ");
    await settle();
    expect(state.tables[0]?.rows["Index"]?.[0]).toBe("▸ AMERICAS 6");
    expect(state.tables[0]?.rows["Index"]).toHaveLength(19);
    key(root, "/");
    const input = host.querySelector<HTMLInputElement>(".mon-filter input");
    expect(input).not.toBeNull();
    expect(document.activeElement).toBe(input);
    if (input === null) throw new Error("no input");
    input.value = "zzz";
    input.dispatchEvent(new Event("input", { bubbles: true }));
    await settle();
    expect(host.textContent).toContain(WEI_NO_MATCH_LEAD);
    w.unmount();
  });

  it("an engine that fails to start shows the statement once, with one warning and no retry", async () => {
    state.fail = true;
    const w = mount(ctxOf(realHub(true)), host);
    await settle();
    expect(host.textContent).toContain(WEI_ENGINE_LEAD);
    expect(recentLogs().filter((l) => l.message === "perspective engine unavailable")).toHaveLength(1);
    const root = host.querySelector<HTMLElement>(".mon");
    if (root === null) throw new Error("no root");
    key(root, "V");
    await settle();
    expect(state.acquired).toBe(1);
    w.unmount();
  });

  it("a lost engine removes the grid and shows the statement", async () => {
    const w = mount(ctxOf(realHub(true)), host);
    await settle();
    expect(host.querySelector("perspective-viewer")).not.toBeNull();
    for (const r of state.lose) r(new Error("perspective engine stopped"));
    await settle();
    expect(host.querySelector("perspective-viewer")).toBeNull();
    expect(host.textContent).toContain(WEI_ENGINE_LEAD);
    expect(state.released).toBe(1);
    w.unmount();
  });
});
