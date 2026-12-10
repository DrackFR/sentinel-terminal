// @vitest-environment jsdom
// Charts and breadth pack (batch J): registrations, the host-read lifecycle of the chart panels and the
// market boards. Synthetic Arrow buffers shaped like `apps/desktop/src-tauri/src/commands/charts.rs`.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => {
  const mod = (await import("../../core/__tests__/helpers/fake-lwc")).fakeLightweightCharts();
  return { ...mod, createSeriesMarkers: () => ({ detach: () => undefined, setMarkers: () => undefined }) };
});

import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
import { gmmRows, topMoves } from "../data";
import { WIDGET_REGISTRATIONS } from "../index";
import { fromOf } from "../views";

interface Query {
  readonly dataset: string;
  readonly key: string;
  readonly params: Readonly<Record<string, string>>;
}

const FIGI = "BBG000TEST01";
const meta = (s: Record<string, unknown>, personal = false): Record<string, string> => ({
  "sentinel.status": JSON.stringify(s),
  ...(personal ? { "sentinel.use_class": "personal_use" } : {}),
});

function hubOf(serve: (q: Query) => ArrayBuffer): DataHubClient & { queries: Query[]; commands: string[] } {
  const queries: Query[] = [];
  const commands: string[] = [];
  return {
    queries,
    commands,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: <T>(cmd: string) => {
      commands.push(cmd);
      return Promise.resolve({ state: "fresh" } as T);
    },
    queryArrowBatch: (request) => {
      if (request.kind !== "dataset") return Promise.reject(new Error("kind"));
      const q = { dataset: request.dataset, key: request.key, params: request.params };
      queries.push(q);
      try {
        return Promise.resolve(serve(q));
      } catch (e) {
        return Promise.reject(e);
      }
    },
  } as DataHubClient & { queries: Query[]; commands: string[] };
}

function ctxOf(hub: DataHubClient, code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return { panelId: "p1", commandCode: code, invokedCode: code, tickerGroup: "none", dataHub: hub, onFreshnessChange: vi.fn(), onNavigateSymbol: vi.fn(), openFunction: vi.fn(), ...extra };
}
const security = { canonicalFigi: FIGI, symbolDisplay: "PETR4 B3" };

async function settle(): Promise<void> {
  for (let r = 0; r < 6; r++) {
    for (let i = 0; i < 20; i++) await Promise.resolve();
    await new Promise((res) => setTimeout(res, 0));
  }
}

let host: HTMLElement;
function mount(ctx: WidgetMountContext): { unmount(): void } {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes(ctx.commandCode));
  if (reg === undefined) throw new Error("no registration");
  return reg.mount(host, ctx);
}
const text = (): string => host.textContent ?? "";

beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => {
  host.remove();
  vi.restoreAllMocks();
});

// ---- fixtures -------------------------------------------------------------------------------------------

const dates = ["2026-12-07", "2026-12-08", "2026-12-09"];
const f64 = (name: string, values: (number | null)[]): ColumnSpec => ({ name, type: "f64", values });
const utf8 = (name: string, values: (string | null)[]): ColumnSpec => ({ name, type: "utf8", values });

const seasPaths = (): ArrayBuffer =>
  encodeTable([f64("year", [2025, 2025, 2026, 2026]), utf8("date", ["2025-01-02", "2025-01-03", "2026-01-02", "2026-01-05"]), f64("day", [2, 3, 2, 5]), f64("change", [0.01, 0.02, -0.01, 0.03])], meta({ splits: [] }));
const seasMonths = (): ArrayBuffer =>
  encodeTable(
    [utf8("label", ["2026", "Mean"]), utf8("stat", ["0", "1"]), ...["m01", "m02", "m03", "m04", "m05", "m06", "m07", "m08", "m09", "m10", "m11", "m12"].map((m) => f64(m, [0.0123, 0.01])), f64("total", [0.05, 0.04])],
    meta({ splits: [] }),
  );
const gvVol = (): ArrayBuffer =>
  encodeTable([utf8("date", dates), f64("close", [30, 31, 32]), f64("vol10", [0.2, 0.21, 0.22]), f64("vol20", [0.2, null, 0.25]), f64("vol60", [null, null, 0.3]), f64("vol120", [null, null, null]), f64("parkinson20", [0.18, 0.19, 0.2])], meta({ splits: [{ date: "2026-12-08", ratio: 2 }] }));
const hrh = (): ArrayBuffer =>
  encodeTable([f64("lo", [-0.02, 0]), f64("hi", [0, 0.02]), f64("count", [5, 7]), f64("normal", [5.5, 6.5])], meta({ splits: [], stats: { n: 12, mean: 0.001, last: 0.01, ann_vol: 0.25 }, start: "2025-12-09", end: "2026-12-09" }));
const breadthSummary = (): ArrayBuffer =>
  encodeTable(
    [f64("members", [3]), f64("advancers", [2]), f64("decliners", [1]), f64("unchanged", [0]), f64("net_advance_ratio", [0.33]), f64("above_sma20", [0.66]), f64("above_sma50", [0.5]), f64("above_sma200", [0.4]), f64("new_highs_52w", [1]), f64("new_lows_52w", [0]), f64("new_highs_1m", [1]), f64("new_lows_1m", [0]), f64("up_1m", [0.6]), f64("up_3m", [0.7]), f64("up_down_volume", [1.5]), f64("trin", [0.8]), f64("mean_change_pct", [0.4])],
    meta({ state: "live", reason: null, source: "screener", personal_use: true, known_at_ms: Date.UTC(2026, 11, 9), refreshing: false }, true),
  );
const breadthMembersBuf = (): ArrayBuffer =>
  encodeTable(
    [utf8("ticker", ["AAAA3", "BBBB4"]), utf8("name", ["Alpha", "Beta"]), utf8("sector", ["Energy", "Banks"]), f64("close", [10, 20]), f64("change_pct", [1.5, -0.5]), f64("perf_1m", [3, -2]), f64("perf_3m", [5, 1]), f64("vs_sma50_pct", [2, -1]), f64("vs_sma200_pct", [4, 3]), { name: "high_52w", type: "bool", values: [true, false] }, { name: "low_52w", type: "bool", values: [false, false] }, f64("traded_value", [1e6, 2e6])],
    meta({ state: "live", personal_use: true }, true),
  );
const breadthOff = (): ArrayBuffer => encodeTable([f64("members", [null])], meta({ state: "unavailable", reason: "NO_SOURCE", refreshing: false }));

// ---- tests ----------------------------------------------------------------------------------------------

describe("registrations", () => {
  it("registers the eleven batch J codes", () => {
    const codes = WIDGET_REGISTRATIONS.flatMap((r) => r.codes).sort();
    expect(codes).toEqual(["BRDTH", "CIX", "GG", "GMM", "GN", "GR", "HMS", "HOME", "HRH", "SEAS", "GV"].sort());
  });
});

describe("windows", () => {
  it("computes a trailing window start and none for MAX", () => {
    const now = Date.UTC(2026, 11, 10);
    expect(fromOf("3Y", now)).toBe("2023-12-10");
    expect(fromOf("MAX", now)).toBeNull();
  });
});

describe("SEAS", () => {
  it("reads seas.paths at now, syncs the listing and draws one line per year", async () => {
    const hub = hubOf((q) => (q.dataset === "seas.paths" ? seasPaths() : seasMonths()));
    const w = mount(ctxOf(hub, "SEAS", security));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "seas.paths", key: FIGI, params: { years: "10" } });
    expect(hub.commands).toContain("request_ohlcv_sync");
    expect(host.querySelector(".cj-chart")?.getAttribute("data-series")).toBe("2");
    expect(text()).toContain("2 years");
    const monthly = [...host.querySelectorAll("button")].find((b) => b.textContent === "Monthly");
    monthly?.click();
    await settle();
    expect(hub.queries.some((q) => q.dataset === "seas.months")).toBe(true);
    expect(text()).toContain("+1.2%");
    w.unmount();
    expect(host.childElementCount).toBe(0);
  });

  it("asks for a security when the panel has none", async () => {
    const hub = hubOf(() => seasPaths());
    const w = mount(ctxOf(hub, "SEAS"));
    await settle();
    expect(hub.queries).toHaveLength(0);
    w.unmount();
  });

  it("says the listing is not synced when the host has no bars", async () => {
    const hub = hubOf(() => {
      throw { kind: "not_ready" };
    });
    hub.executeControlCommand = () => Promise.reject(new Error("down"));
    const w = mount(ctxOf(hub, "SEAS", security));
    await settle();
    expect(host.querySelector(".cj-chart")).toBeNull();
    w.unmount();
  });
});

describe("GV and HRH", () => {
  it("draws the volatility panes and lists the neutralised splits", async () => {
    const hub = hubOf(() => gvVol());
    const w = mount(ctxOf(hub, "GV", security));
    await settle();
    expect(hub.queries[0]?.dataset).toBe("gv.vol");
    expect(hub.queries[0]?.params["from"]).toMatch(/^\d{4}-\d{2}-\d{2}$/);
    expect(host.querySelector(".cj-chart")?.getAttribute("data-series")).toBe("6");
    expect(text()).toContain("2026-12-08 (×2.000)");
    w.unmount();
  });

  it("draws the histogram with its statistics", async () => {
    const hub = hubOf(() => hrh());
    const w = mount(ctxOf(hub, "HRH", security));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "hrh.histogram", params: { freq: "daily", window: "3Y", bins: "50" } });
    expect(host.querySelectorAll(".cj-hist__bar")).toHaveLength(2);
    expect(text()).toContain("12 returns");
    expect(text()).toContain("+1.00%");
    w.unmount();
  });
});

describe("GR, HMS and CIX inputs", () => {
  it("GR waits for a second listing instead of reading", async () => {
    const hub = hubOf(() => gvVol());
    const w = mount(ctxOf(hub, "GR", security));
    await settle();
    expect(hub.queries).toHaveLength(0);
    expect(text()).toContain("Ratio chart needs a second listing.");
    w.unmount();
  });

  it("GR reads gr.ratio once the modifier resolves", async () => {
    const hub = hubOf(() =>
      encodeTable([utf8("date", dates), f64("a", [1, 2, 3]), f64("b", [1, 1, 1]), f64("ratio", [1, 2, 3]), f64("spread", [0, 1, 2]), f64("a_rebased", [100, 200, 300]), f64("b_rebased", [100, 100, 100]), f64("ratio_z", [null, null, 1])], meta({ splits: [] })),
    );
    const resolveIdentity = vi.fn(() => Promise.resolve({ figi: "BBG000OTHER1", symbolDisplay: "VALE3 B3" }));
    const w = mount(ctxOf(hub, "GR", { ...security, modifier: "VALE3 B3", resolveIdentity } as unknown as Partial<WidgetMountContext>));
    await settle();
    expect(hub.queries.find((q) => q.dataset === "gr.ratio")?.params["other"]).toBe("BBG000OTHER1");
    expect(text()).toContain("PETR4 B3 vs VALE3 B3");
    w.unmount();
  });

  it("CIX asks for members without a security", async () => {
    const hub = hubOf(() => gvVol());
    const w = mount(ctxOf(hub, "CIX"));
    await settle();
    expect(text()).toContain("Custom index needs members.");
    w.unmount();
  });
});

describe("BRDTH", () => {
  it("shows the breadth tiles and the member table, labelled personal use", async () => {
    const hub = hubOf((q) => (q.dataset === "brdth.summary" ? breadthSummary() : breadthMembersBuf()));
    const w = mount(ctxOf(hub, "BRDTH"));
    await settle();
    expect(hub.queries.map((q) => `${q.dataset}:${q.key}`).sort()).toEqual(["brdth.members:IBOV", "brdth.summary:IBOV"]);
    expect(text()).toContain("2 / 1");
    expect(text()).toContain("AAAA3");
    expect(text()).toContain("IBOV members (2)");
    w.unmount();
  });

  it("says personal-use sources are off", async () => {
    const hub = hubOf(() => breadthOff());
    const w = mount(ctxOf(hub, "BRDTH", { modifier: "SPX" }));
    await settle();
    expect(hub.queries[0]?.key).toBe("SPX");
    expect(text()).toContain("Market breadth needs personal-use sources.");
    w.unmount();
  });
});

describe("GMM", () => {
  const snap = (id: string, last: number, prev: number) => ({ instrument: id, state: "eod", reason: null, personalUse: false, last, prevClose: prev, close1m: prev, ytdBase: prev, close1y: prev, knownAtMs: 1 });
  it("moves in percent, rates in basis points, ranked per class", () => {
    const rows = gmmRows([snap("gmm:cm:GC", 110, 100), snap("gmm:cm:CL", 90, 100), snap("gmm:rt:US10Y", 4.25, 4.0), snap("idx:SPX", 1, 1)], "1D");
    expect(rows).toHaveLength(3);
    expect(rows.find((r) => r.id === "gmm:rt:US10Y")).toMatchObject({ unit: "bp", move: 25 });
    const { up, down } = topMoves(rows, "cm", 5);
    expect(up.map((r) => r.name)).toEqual(["Gold"]);
    expect(down.map((r) => r.name)).toEqual(["WTI crude"]);
  });
});

describe("HOME", () => {
  it("composes its sections from host datasets and survives a missing one", async () => {
    const hub = hubOf((q) => {
      if (q.dataset === "brdth.summary") return breadthSummary();
      throw new Error("unavailable");
    });
    const w = mount(ctxOf(hub, "HOME"));
    await settle();
    expect(hub.queries.some((q) => q.dataset === "brdth.summary" && q.key === "IBOV")).toBe(true);
    expect(text()).toContain("Index levels unavailable.");
    expect(text()).toContain("2 / 1");
    w.unmount();
  });
});
