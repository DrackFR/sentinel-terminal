// @vitest-environment jsdom
// Quant II pack (batch Q): registrations, the dataset reads of each panel and their draws, and the NEFIN / FAMA board
// requests. Synthetic Arrow buffers shaped like `apps/desktop/src-tauri/src/commands/quant_q.rs` and the host's
// `market.board` (made-up listings and numbers; no vendor payloads).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => {
  const mod = (await import("../../core/__tests__/helpers/fake-lwc")).fakeLightweightCharts();
  return { ...mod, createSeriesMarkers: () => ({ detach: () => undefined, setMarkers: () => undefined }) };
});

import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
import { WIDGET_REGISTRATIONS } from "../index";
import { cell, lanesSvg, rrgSvg } from "../views";

interface Query {
  readonly dataset: string;
  readonly key: string;
  readonly params: Readonly<Record<string, string>>;
}

const FIGI = "BBG000TEST01";
const OTHER = "BBG000OTHER1";
const NOW_MS = Date.UTC(2026, 11, 10, 15, 0, 0);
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
const security = { canonicalFigi: FIGI, symbolDisplay: "TEST4 B3" };
const withOther = (modifier = "OTHR3 B3"): Partial<WidgetMountContext> =>
  ({ ...security, modifier, resolveIdentity: vi.fn(() => Promise.resolve({ figi: OTHER, symbolDisplay: "OTHR3 B3" })) }) as unknown as Partial<WidgetMountContext>;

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

describe("registrations", () => {
  it("registers the eleven batch Q codes", () => {
    const codes = WIDGET_REGISTRATIONS.flatMap((r) => r.codes).sort();
    expect(codes).toEqual(["BENCH", "FAMA", "FCTR", "HYPO", "NEFIN", "OBT", "PAIR", "REGM", "RMAP", "RRG", "TSCR"]);
    expect(WIDGET_REGISTRATIONS.every((r) => r.freshnessMode === "eod")).toBe(true);
    expect(WIDGET_REGISTRATIONS.find((r) => r.codes.includes("OBT"))?.supportedAssetClasses).toEqual(["EQ", "ETF"]);
  });
});

describe("drawing helpers", () => {
  it("formats host fractions and p-values without maths beyond display", () => {
    expect(cell(0.1234, "pct")).toBe("12%");
    expect(cell(0.00001, "p")).toBe("<0.0001");
    expect(cell(null, "num")).toBe("—");
    expect(cell("", "text")).toBe("—");
  });

  it("lays regime lanes out one row per listing, one block per run", () => {
    const rows = [
      { key: FIGI, from: "2026-01-02", to: "2026-03-31", state: 0, label: "Bull" },
      { key: FIGI, from: "2026-04-01", to: "2026-06-30", state: 1, label: "Bear" },
      { key: OTHER, from: "2026-01-02", to: "2026-06-30", state: 0, label: "Bull" },
    ];
    const svg = lanesSvg(rows, new Map([[FIGI, "TEST4 B3"]]));
    expect(svg.querySelectorAll("rect").length).toBe(3);
    expect(svg.querySelectorAll(".qq-state--bear").length).toBe(1);
    expect(svg.textContent).toContain("TEST4 B3");
  });

  it("draws each rotation tail ending in a labelled dot", () => {
    const rows = [
      { key: FIGI, seq: 0, date: "2026-11-27", ratio: 99, mom: 101 },
      { key: FIGI, seq: 1, date: "2026-12-04", ratio: 101, mom: 102 },
      { key: OTHER, seq: 0, date: "2026-12-04", ratio: 98, mom: 97 },
    ];
    const svg = rrgSvg(rows, new Map());
    expect(svg.querySelectorAll(".qq-rrg__tail").length).toBe(2);
    expect(svg.querySelectorAll(".qq-rrg__dot").length).toBe(2);
    expect(svg.textContent).toContain("Leading");
  });
});

describe("panels", () => {
  it("REGM reads the path, states and spells of the panel's security", async () => {
    const hub = hubOf((q) => {
      if (q.dataset === "regm.path") return encodeTable([utf8("date", dates), f64("close", [30, 31, 29]), i32("state", [0, 0, 1]), utf8("label", ["Bull", "Bull", "Bear"]), f64("prob", [0.9, 0.8, 0.7])], meta({ current_label: "Bear", since: "2026-12-09", periods: 1, seg_ret: -0.06, ll: 1234.5, aic: -2400, bic: -2350, iterations: 40, converged: true, n: 750 }));
      if (q.dataset === "regm.states") return encodeTable([i32("state", [0, 1]), utf8("label", ["Bull", "Bear"]), f64("mu_ann", [0.3, -0.4]), f64("sigma_ann", [0.12, 0.4]), f64("share", [0.6, 0.4]), f64("prob_now", [0.3, 0.7])], meta({}));
      return encodeTable([utf8("from", ["2026-12-09"]), utf8("to", ["2026-12-09"]), utf8("label", ["Bear"]), i32("periods", [1]), f64("ret", [-0.06])], meta({}));
    });
    const p = mount(ctxOf(hub, "REGM", security));
    await settle();
    expect([...new Set(hub.queries.map((q) => q.dataset))].sort()).toEqual(["regm.path", "regm.segments", "regm.states"]);
    expect(hub.queries[0]?.key).toBe(FIGI);
    expect(hub.queries[0]?.params["k"]).toBe("3");
    expect(text()).toContain("Current regime");
    expect(text()).toContain("Bear");
    expect(text()).toContain("+30.0%");
    p.unmount();
  });

  it("PAIR asks for a second listing, then reads the spread against the modifier", async () => {
    const empty = hubOf(() => new ArrayBuffer(0));
    const p0 = mount(ctxOf(empty, "PAIR", security));
    await settle();
    expect(text()).toContain("Pairs needs two listings.");
    p0.unmount();
    host.replaceChildren();
    const hub = hubOf((q) =>
      q.dataset === "pair.series"
        ? encodeTable([utf8("date", dates), f64("a", [100, 101, 99]), f64("b", [100, 100, 100]), f64("spread", [0, 0.01, -0.01]), f64("z", [0, 1.2, -2.3]), f64("equity", [1, 1, 1.01]), i32("position", [0, 0, 1])], meta({ alpha: 0.3, beta: 1.02, r2: 0.95, tau: -4.1, eg_p: 0.002, half_life: 6.4, z_now: -2.3, signal: "LONG spread", split_date: "2025-06-02", ins: { total: 0.12, sharpe: 1.1 }, oos: { total: 0.04, sharpe: 0.6 } }))
        : encodeTable([utf8("entry", ["2026-10-01"]), utf8("exit", ["2026-10-09"]), i32("side", [1]), i32("days", [6]), f64("ret", [0.021]), utf8("sample", ["OOS"])], meta({})),
    );
    const p = mount(ctxOf(hub, "PAIR", withOther()));
    await settle();
    const q = hub.queries.find((x) => x.dataset === "pair.series");
    expect(q?.key).toBe(FIGI);
    expect(q?.params["other"]).toBe(OTHER);
    expect(q?.params["entry"]).toBe("2");
    expect(text()).toContain("Engle–Granger τ (p)");
    expect(text()).toContain("LONG spread");
    expect(text()).toContain("6.4 sessions");
    p.unmount();
  });

  it("TSCR screens the typed list with the default presets", async () => {
    const hub = hubOf(() =>
      encodeTable(
        [utf8("key", [FIGI, OTHER]), i32("signal", [1, 0]), utf8("event", ["2026-12-09", null]), f64("close", [30, 60]), i32("c0", [1, 0]), utf8("flags", ["", "stale"])],
        meta({ session: "2026-12-09", matched: 1, missing: [], conds: [{ id: "VOLX", rule: "Volume ≥ 2× its 20-bar average within 1 bar" }] }),
      ),
    );
    const p = mount(ctxOf(hub, "TSCR", withOther()));
    await settle();
    const q = hub.queries.filter((x) => x.dataset === "tscr.scan").at(-1);
    expect(q?.key).toBe("*");
    expect(q?.params["members"]).toBe(`${FIGI},${OTHER}`);
    expect(q?.params["conds"]).toBe("MA200;BRK52;RSI;VOLX");
    expect(text()).toContain("1 of 2 match");
    expect(text()).toContain("✓");
    p.unmount();
  });

  it("HYPO reads the horizons and equity of the panel's security", async () => {
    const hub = hubOf((q) =>
      q.dataset === "hypo.horizons"
        ? encodeTable([i32("h", [1, 5]), i32("n", [40, 40]), f64("mean", [0.4, 1.2]), f64("hit", [0.6, 0.65]), f64("welch_p", [0.01, 0.002])], meta({ conds: ["RSI(14) < 30"], signals: 40, evaluable: 700, active_now: false, horizon: 1, trades: 40, win_rate: 0.6, total: 0.2, bh_total: 0.1, caveats: ["Few events"] }))
        : encodeTable([utf8("date", dates), f64("equity", [1, 1.01, 1.02]), f64("hold", [1, 1, 1.01])], meta({})),
    );
    const p = mount(ctxOf(hub, "HYPO", security));
    await settle();
    const q = hub.queries.find((x) => x.dataset === "hypo.horizons");
    expect(q?.key).toBe(FIGI);
    expect(q?.params["conds"]).toBe("rsi:14:<:30");
    expect(q?.params["horizons"]).toBe("1,5,21");
    expect(text()).toContain("RSI(14) < 30");
    expect(text()).toContain("40 / 700");
    expect(text()).toContain("Few events");
    p.unmount();
  });

  it("OBT back-tests a covered call in model mode", async () => {
    const hub = hubOf((q) =>
      q.dataset === "obt.nav"
        ? encodeTable([utf8("date", dates), f64("nav", [100, 101, 102]), f64("hold", [100, 102, 103]), f64("cash", [100, 100.01, 100.02])], meta({ rolls: 12, itm_share: 0.25, avg_prem_pct: 0.012, stats: { strategy: { total: 0.02 }, hold: { total: 0.03 }, cash: { total: 0.0002 } } }))
        : encodeTable([utf8("start", ["2026-11-20"]), utf8("expiry", ["2026-12-18"]), f64("strike", [31.5]), f64("ret", [0.01]), i32("itm", [0])], meta({})),
    );
    const p = mount(ctxOf(hub, "OBT", security));
    await settle();
    const q = hub.queries.find((x) => x.dataset === "obt.nav");
    expect(q?.params["strategy"]).toBe("CC");
    expect(q?.params["otm"]).toBe("5");
    expect(text()).toContain("Covered call");
    expect(text()).toContain("12 / 25%");
    expect(text()).toContain("Model mode");
    p.unmount();
  });

  it("BENCH and FCTR state what they need before reading", async () => {
    const hub = hubOf(() => new ArrayBuffer(0));
    const p = mount(ctxOf(hub, "BENCH", withOther()));
    await settle();
    expect(text()).toContain("at least 5 names");
    p.unmount();
    host.replaceChildren();
    const f = mount(ctxOf(hub, "FCTR"));
    await settle();
    expect(text()).toContain("Factors need a benchmark");
    expect(hub.queries.length).toBe(0);
    f.unmount();
  });

  it("RMAP reads the assets and lanes of the typed list", async () => {
    const hub = hubOf((q) =>
      q.dataset === "rmap.assets"
        ? encodeTable([utf8("key", [FIGI, OTHER]), utf8("regime", ["Bull", "Bear"]), f64("prob", [0.9, 0.7]), utf8("vol_state", ["Calm", "Stress"])], meta({ since: "2025-12-09", missing: [], short: [] }))
        : encodeTable([utf8("key", [FIGI]), utf8("from", ["2025-12-09"]), utf8("to", ["2026-12-09"]), i32("state", [0]), utf8("label", ["Bull"])], meta({})),
    );
    const p = mount(ctxOf(hub, "RMAP", withOther()));
    await settle();
    const q = hub.queries.filter((x) => x.dataset === "rmap.assets").at(-1);
    expect(q?.params["members"]).toBe(`${FIGI},${OTHER}`);
    expect(q?.params["span"]).toBe("12M");
    expect(text()).toContain("Stress");
    expect(host.querySelector(".qq-lanes rect")).not.toBeNull();
    p.unmount();
  });
});

describe("boards", () => {
  const live = (source: string, notes: Record<string, string>, tables: string[], table: string): Record<string, string> =>
    meta({ state: "live", reason: null, source, personal_use: false, known_at_ms: NOW_MS, refreshing: false, notes, tables, table });

  it("NEFIN reads board.nefin with the default window and shows the attribution", async () => {
    const hub = hubOf((q) => {
      expect(q.dataset).toBe("board.nefin");
      return encodeTable(
        [utf8("factor", ["MKT", "RF"]), f64("n", [1250, 1250]), f64("ann_mean", [0.05, 0.1]), f64("sharpe", [0.3, null])],
        live("nefin_usp", { attribution: "Fonte: NEFIN-USP", from: "2021-12-09", to: "2026-12-09", days: "1250" }, ["stats", "growth", "corr", "years", "trailing", "rolling"], "stats"),
      );
    });
    const p = mount(ctxOf(hub, "NEFIN"));
    await settle();
    const q = hub.queries[0];
    expect(q?.key).toBe("*");
    expect(q?.params["window"]).toBe("5Y");
    expect(text()).toContain("Fonte: NEFIN-USP");
    expect(text()).toContain("MKT");
    p.unmount();
  });

  it("FAMA reads board.fama for the US five-factor daily file by default", async () => {
    const hub = hubOf(() =>
      encodeTable([utf8("date", ["2026-12-09"]), f64("time_ms", [NOW_MS]), f64("mkt", [0.004]), f64("rf", [0.0002])], live("french_library", { file: "F-F_Research_Data_5_Factors_2x3_daily", freq: "D", model: "5F", region: "US" }, ["factors", "growth", "stats"], "factors")),
    );
    const p = mount(ctxOf(hub, "FAMA"));
    await settle();
    const q = hub.queries[0];
    expect(q?.dataset).toBe("board.fama");
    expect(q?.params["region"]).toBe("US");
    expect(q?.params["model"]).toBe("5F");
    expect(text()).toContain("F-F_Research_Data_5_Factors_2x3_daily");
    p.unmount();
  });
});
