// @vitest-environment jsdom
// Quant I statistics pack (batch P): registrations, the dataset reads of each panel and their draws. Synthetic
// Arrow buffers shaped like `apps/desktop/src-tauri/src/commands/quant.rs` (sentinel_core::quant batches).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => {
  const mod = (await import("../../core/__tests__/helpers/fake-lwc")).fakeLightweightCharts();
  return { ...mod, createSeriesMarkers: () => ({ detach: () => undefined, setMarkers: () => undefined }) };
});

import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
import { WIDGET_REGISTRATIONS } from "../index";
import { heatStep, heatTable } from "../views";

interface Query {
  readonly dataset: string;
  readonly key: string;
  readonly params: Readonly<Record<string, string>>;
}

const FIGI = "BBG000TEST01";
const OTHER = "BBG000OTHER1";
const meta = (s: Record<string, unknown>): Record<string, string> => ({ "sentinel.status": JSON.stringify({ splits: [], ...s }) });

function hubOf(serve: (q: Query) => ArrayBuffer): DataHubClient & { queries: Query[] } {
  const queries: Query[] = [];
  return {
    queries,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: <T>() => Promise.resolve({ state: "fresh" } as T),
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
  } as DataHubClient & { queries: Query[] };
}

function ctxOf(hub: DataHubClient, code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return { panelId: "p1", commandCode: code, invokedCode: code, tickerGroup: "none", dataHub: hub, onFreshnessChange: vi.fn(), onNavigateSymbol: vi.fn(), openFunction: vi.fn(), ...extra };
}
const security = { canonicalFigi: FIGI, symbolDisplay: "PETR4 B3" };
const withOther = (modifier = "VALE3 B3"): Partial<WidgetMountContext> =>
  ({ ...security, modifier, resolveIdentity: vi.fn(() => Promise.resolve({ figi: OTHER, symbolDisplay: "VALE3 B3" })) }) as unknown as Partial<WidgetMountContext>;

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

const dates = ["2026-12-07", "2026-12-08", "2026-12-09"];
const f64 = (name: string, values: (number | null)[]): ColumnSpec => ({ name, type: "f64", values });
const utf8 = (name: string, values: (string | null)[]): ColumnSpec => ({ name, type: "utf8", values });
const i32 = (name: string, values: (number | null)[]): ColumnSpec => ({ name, type: "u32", values });

const corrPair = (): ArrayBuffer =>
  encodeTable(
    [utf8("date", dates), f64("a_rebased", [100, 101, 103]), f64("b_rebased", [100, 100.5, 102]), f64("ret_a", [null, 0.01, 0.02]), f64("ret_b", [null, 0.005, 0.015]), f64("rolling", [null, null, 0.9])],
    meta({ n: 2, corr: 0.93, ci_lo: 0.8, ci_hi: 0.97, beta: 1.21, alpha: 0.0001, r2: 0.86, t_beta: 12.3, p_beta: 0.00001, level_corr: 0.99, vol_a: 0.3, vol_b: 0.25, relative: 0.01, window: 63 }),
  );
const matrix = (): ArrayBuffer =>
  encodeTable(
    [i32("row", [0, 0, 1, 1]), i32("col", [0, 1, 0, 1]), utf8("row_key", [FIGI, FIGI, OTHER, OTHER]), utf8("col_key", [FIGI, OTHER, FIGI, OTHER]), f64("corr", [1, 0.62, 0.62, 1]), i32("obs", [250, 248, 248, 250])],
    meta({ missing: [], leaves: [FIGI, OTHER], order: [FIGI, OTHER], merges: [{ left: 0, right: 1, height: 0.43, size: 2 }] }),
  );
const sdiagStats = (): ArrayBuffer =>
  encodeTable([utf8("section", ["Moments", "Normality"]), utf8("name", ["Standard deviation", "Jarque–Bera"]), f64("value", [0.018, 412.5]), f64("p", [null, 0.00001]), utf8("reading", ["", "Fat tails: not normal"])], meta({ n: 750, transform: "RET", start: "2024-01-02", end: "2026-12-09" }));
const sdiagHist = (): ArrayBuffer => encodeTable([f64("lo", [-0.02, 0]), f64("hi", [0, 0.02]), f64("count", [300, 320]), f64("normal", [310, 310])], meta({}));
const sdiagAcf = (): ArrayBuffer => encodeTable([i32("lag", [1, 2]), f64("acf", [0.03, -0.01]), f64("acf_sq", [0.2, 0.15]), f64("q", [0.7, 0.8]), f64("q_p", [0.4, 0.67]), f64("q_sq", [30, 50]), f64("q_sq_p", [0.0001, 0.00001])], meta({}));
const vols = (): ArrayBuffer =>
  encodeTable(
    [utf8("date", dates), f64("close", [30, 31, 29]), f64("sigma", [0.25, 0.27, 0.41]), utf8("state", ["Calm", "Transition", "Stress"]), f64("realized21", [0.22, 0.24, 0.38])],
    meta({ state: "Stress", sigma: 0.41, sigma_prev: 0.27, sigma_inf: 0.3, percentile: 93, p50: 0.26, p85: 0.36, alpha: 0.1, beta: 0.85, persistence: 0.95, half_life: 13.5, transition: [[0.95, 0.05, 0], [0.04, 0.9, 0.06], [0, 0.1, 0.9]], duration: [20, 10, 10] }),
  );
const draw = (): ArrayBuffer =>
  encodeTable(
    [utf8("date", dates), f64("close", [30, 31, 29]), f64("signal", [40, 55, 82]), f64("garch_pct", [50, 60, 90]), f64("momentum_pct", [30, 50, 74]), f64("fwd_drawdown", [-0.05, -0.12, null])],
    meta({ signal: 82, level: "High", garch_pct: 90, momentum_pct: 74, as_of_date: "2026-12-09", components_missing: ["HMM bear/crash probability"], thresholds: [{ threshold: 70, signals: 40, hit_rate: 0.45, base_rate: 0.2, lift: 2.25, coverage: 0.3 }], buckets: [{ label: "70–100", n: 40, event_rate: 0.45, mean_fwd_dd: -0.11 }] }),
  );
const anom = (): ArrayBuffer =>
  encodeTable(
    [utf8("key", [FIGI, OTHER]), utf8("date", ["2026-12-09", "2026-12-09"]), f64("close", [30, 60]), f64("ret", [0.06, 0.001]), f64("z", [3.4, 0.1]), f64("rel_value", [5, 1]), f64("gap", [0.01, 0]), f64("jump", [1.2, 0.9]), utf8("flags", ["Z RV", ""]), i32("flag_count", [2, 0]), f64("score", [2.5, 0.5]), i32("stale", [0, 0])],
    meta({ missing: [], session: "2026-12-09", thresholds: { z: 2.5, rv: 2, gap: 0.02, j: 2 } }),
  );
const evtsEvents = (): ArrayBuffer =>
  encodeTable(
    [utf8("key", [FIGI]), utf8("event", ["2025-09-15"]), utf8("day0", ["2025-09-16"]), utf8("dropped", [null]), f64("alpha", [0]), f64("beta", [1.1]), f64("sigma", [0.01]), i32("n_est", [220]), f64("car_1", [0.061]), f64("car_2", [0.058]), f64("car_3", [0.05]), f64("car_4", [0.06])],
    meta({ missing: [], custom: [-2, 10], timing: "amc", kept: 1, events: 1, windows: [{ from: -1, to: 1, n: 1, mean: 0.061, median: 0.061, t: null, t_p: null, patell_z: 6, patell_p: 0.00001, bmp_t: null, bmp_p: null, positive: 1, sign_p: 1 }] }),
  );
const evtsPath = (): ArrayBuffer => encodeTable([i32("rel", [-1, 0, 1]), i32("n", [1, 1, 1]), f64("mean_car", [0, 0.06, 0.061]), f64("lo", [null, null, null]), f64("hi", [null, null, null])], meta({}));
const fcstPath = (): ArrayBuffer =>
  encodeTable(
    [utf8("date", [...dates, "2026-12-10"]), f64("actual", [30, 31, 32, null]), f64("forecast", [null, null, 32, 32.1]), f64("lo80", [null, null, null, 31]), f64("hi80", [null, null, null, 33]), f64("lo95", [null, null, null, 30.5]), f64("hi95", [null, null, null, 33.6])],
    meta({ model: "DAMPED", auto: true, log: true, h: 1, n: 1200, end: "2026-12-09" }),
  );
const fcstModels = (): ArrayBuffer =>
  encodeTable([utf8("model", ["NAIVE", "DAMPED"]), i32("origins", [5, 5]), f64("mae", [0.5, 0.45]), f64("rmse", [0.6, 0.55]), f64("mape", [1.6, 1.4]), f64("mase", [1, 0.92]), i32("selected", [0, 1])], meta({}));

describe("registrations", () => {
  it("registers the nine batch P codes (DVOL stays Planned)", () => {
    const codes = WIDGET_REGISTRATIONS.flatMap((r) => r.codes).sort();
    expect(codes).toEqual(["ANOM", "CORM", "CORR", "DRAW", "EVTS", "FCST", "REG", "SDIAG", "VOLS"]);
  });
});

describe("heat table", () => {
  it("maps correlations to the seven heat steps and lays out the clustered order", () => {
    expect([heatStep(-1), heatStep(-0.2), heatStep(0), heatStep(0.5), heatStep(1), heatStep(null)]).toEqual([-3, -1, 0, 2, 3, 0]);
    const t = heatTable(
      [
        { row: 0, col: 0, row_key: "B", col_key: "B", corr: 1, obs: 10 },
        { row: 0, col: 1, row_key: "B", col_key: "A", corr: -0.6, obs: 10 },
        { row: 1, col: 0, row_key: "A", col_key: "B", corr: -0.6, obs: 10 },
        { row: 1, col: 1, row_key: "A", col_key: "A", corr: 1, obs: 10 },
      ],
      new Map([["A", "AAAA3"]]),
    );
    expect(t.querySelectorAll("tr")[1]?.textContent).toMatch(/^B1\.00[-−]0\.60$/);
    expect(t.querySelector(".qp-heat--n2")).not.toBeNull();
    expect(t.textContent).toContain("AAAA3");
  });
});

describe("panels", () => {
  it("CORR asks for a second listing, then reads corr.pair against the modifier", async () => {
    const hub = hubOf(() => corrPair());
    const a = mount(ctxOf(hub, "CORR", security));
    await settle();
    expect(text()).toContain("Correlation needs two listings.");
    a.unmount();
    host.textContent = "";
    const b = mount(ctxOf(hub, "CORR", withOther()));
    await settle();
    const q = hub.queries.find((x) => x.dataset === "corr.pair");
    expect(q?.key).toBe(FIGI);
    expect(q?.params["other"]).toBe(OTHER);
    expect(q?.params["freq"]).toBe("D");
    expect(text()).toContain("0.930");
    expect(text()).toContain("β (PETR4 B3 on VALE3 B3)");
    expect(host.querySelector(".qp-scatter__fit")).not.toBeNull();
    b.unmount();
  });

  it("CORM reads the clustered matrix and lists the merges", async () => {
    const hub = hubOf(() => matrix());
    const w = mount(ctxOf(hub, "CORM", withOther()));
    await settle();
    const q = hub.queries.find((x) => x.dataset === "corm.matrix");
    expect(q?.key).toBe("*");
    expect(q?.params["members"]).toBe(`${FIGI},${OTHER}`);
    expect(q?.params["linkage"]).toBe("average");
    expect(host.querySelector(".qp-heat")).not.toBeNull();
    expect(text()).toContain("PETR4 B3 + VALE3 B3");
    w.unmount();
  });

  it("REG reads coefficients and the fit of y on the regressors", async () => {
    const hub = hubOf((q) =>
      q.dataset === "reg.coefs"
        ? encodeTable([utf8("name", ["const", OTHER]), f64("coef", [0.0001, 1.2]), f64("se", [0.0002, 0.03]), f64("t", [0.5, 40]), f64("p", [0.6, 0.000001]), f64("lo", [-0.0003, 1.14]), f64("hi", [0.0005, 1.26]), f64("vif", [null, 1])], meta({ n: 700, df: 698, r2: 0.7, adj_r2: 0.7, f: 1600, f_p: 0, dw: 2.01, cov: "HC1", dropped: 3, warnings: ["Residuals are heteroskedastic (Breusch–Pagan p < 0.05): use HC errors."], start: "2024-01-03", end: "2026-12-09" }))
        : encodeTable([utf8("date", dates), f64("y", [0.01, 0.02, -0.01]), f64("fitted", [0.012, 0.018, -0.008]), f64("resid", [-0.002, 0.002, -0.002])], meta({})),
    );
    const w = mount(ctxOf(hub, "REG", withOther()));
    await settle();
    expect(hub.queries.find((x) => x.dataset === "reg.coefs")?.params["x"]).toBe(OTHER);
    expect(hub.queries.some((x) => x.dataset === "reg.fit")).toBe(true);
    expect(text()).toContain("VALE3 B3");
    expect(text()).toContain("1.2000");
    expect(text()).toContain("heteroskedastic");
    w.unmount();
  });

  it("SDIAG draws the tests, the histogram and the autocorrelation table", async () => {
    const hub = hubOf((q) => (q.dataset === "sdiag.stats" ? sdiagStats() : q.dataset === "sdiag.hist" ? sdiagHist() : sdiagAcf()));
    const w = mount(ctxOf(hub, "SDIAG", security));
    await settle();
    expect([...new Set(hub.queries.map((q) => q.dataset))].sort()).toEqual(["sdiag.acf", "sdiag.hist", "sdiag.stats"]);
    expect(text()).toContain("Jarque–Bera");
    expect(text()).toContain("Fat tails");
    expect(text()).toContain("McLeod–Li p");
    expect(text()).toContain("750 obs");
    w.unmount();
  });

  it("VOLS shows the state, the GARCH fit and the transition matrix", async () => {
    const hub = hubOf(() => vols());
    const w = mount(ctxOf(hub, "VOLS", security));
    await settle();
    expect(hub.queries[0]?.params["years"]).toBe("10");
    expect(text()).toContain("Stress");
    expect(text()).toContain("13.5 sessions");
    expect(text()).toContain("Expected stay");
    expect(text()).toContain("+14.00 pp");
    w.unmount();
  });

  it("DRAW shows the signal, the threshold table and the missing components", async () => {
    const hub = hubOf(() => draw());
    const w = mount(ctxOf(hub, "DRAW", security));
    await settle();
    expect(hub.queries[0]?.params).toEqual({ years: "10", h: "63", dd: "10" });
    expect(text()).toContain("High");
    expect(text()).toContain("2.25");
    expect(text()).toContain("Not available yet: HMM bear/crash probability.");
    w.unmount();
  });

  it("ANOM shows only the flagged listings by default", async () => {
    const hub = hubOf(() => anom());
    const w = mount(ctxOf(hub, "ANOM", withOther()));
    await settle();
    expect(hub.queries.find((x) => x.dataset === "anom.scan")?.params["z"]).toBe("2.5");
    expect(text()).toContain("Z RV");
    expect(text()).toContain("5.0×");
    expect(text()).not.toContain("VALE3 B3VALE3");
    w.unmount();
  });

  it("EVTS waits for a benchmark and dates", async () => {
    const hub = hubOf((q) => (q.dataset === "evts.events" ? evtsEvents() : evtsPath()));
    const w = mount(ctxOf(hub, "EVTS", security));
    await settle();
    expect(text()).toContain("Event study needs securities, a benchmark and event dates.");
    w.unmount();
  });

  it("EVTS draws the aggregate, the path and the events once filled in", async () => {
    const hub = hubOf((q) => (q.dataset === "evts.events" ? evtsEvents() : evtsPath()));
    const w = mount(ctxOf(hub, "EVTS", withOther("")));
    await settle();
    const inputs = [...host.querySelectorAll<HTMLInputElement>(".cj-field__input")];
    const enter = (el: HTMLInputElement | undefined, v: string): void => {
      if (el === undefined) throw new Error("no input");
      el.value = v;
      el.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    };
    enter(inputs[1], "BOVA11 B3");
    enter(inputs[2], "2025-09-15, nope");
    await settle();
    const q = hub.queries.find((x) => x.dataset === "evts.events");
    expect(q?.params["dates"]).toBe("2025-09-15");
    expect(q?.params["bench"]).toBe(OTHER);
    expect(q?.params["timing"]).toBe("amc");
    expect(text()).toContain("+6.10%");
    expect(host.querySelector(".qp-path__line")).not.toBeNull();
    w.unmount();
  });

  it("FCST draws the forecast bands and the back-test table", async () => {
    const hub = hubOf((q) => (q.dataset === "fcst.path" ? fcstPath() : fcstModels()));
    const w = mount(ctxOf(hub, "FCST", security));
    await settle();
    expect(hub.queries[0]?.params).toEqual({ h: "20", model: "AUTO", freq: "D", years: "5", log: "1" });
    expect(text()).toContain("DAMPED ●");
    expect(text()).toContain("lowest MASE");
    w.unmount();
  });
});
