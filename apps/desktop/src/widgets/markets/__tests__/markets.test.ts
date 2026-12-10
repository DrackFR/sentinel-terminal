// @vitest-environment jsdom
// Markets batch D (SPEC-0021 A6): HP, BETA, GC and WIRP models and widgets. Synthetic buffers only.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ArrowQueryRequest, DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeOhlcvArrow } from "../../core/chart/arrow_ohlcv_adapter";
import { allocBars, type Bars } from "../../core/chart/core/types";
import { encodeTable } from "../../monitors/data/arrow";
import { WIDGET_REGISTRATIONS } from "../index";
import { MIN_OBSERVATIONS, curveRows, decodeRates, defaultBenchmark, hpRows, regressBeta, wirpRows } from "../model";

const DAY = 86_400;
const T0 = Date.UTC(2026, 0, 5) / 1000;

function barsOf(closes: readonly number[], start = T0): Bars {
  const b = allocBars(closes.length);
  closes.forEach((c, i) => {
    b.time[i] = start + i * DAY;
    b.open[i] = c;
    b.high[i] = c + 1;
    b.low[i] = c - 1;
    b.close[i] = c;
    b.volume[i] = 1000 + i;
  });
  return b;
}

/** A benchmark path and a security that moves `k` times as much each day (plus `a`). */
function pair(n: number, k: number, a = 0): { sec: Bars; bench: Bars } {
  const bench = [100];
  const sec = [50];
  for (let i = 1; i < n; i++) {
    const r = Math.sin(i * 1.7) / 100;
    bench.push((bench[i - 1] as number) * (1 + r));
    sec.push((sec[i - 1] as number) * (1 + k * r + a));
  }
  return { sec: barsOf(sec), bench: barsOf(bench) };
}

interface Curve {
  id: string;
  label: string;
  date?: string;
  state?: string;
  reason?: string | null;
  personal?: boolean;
  points: [label: string, years: number, value: number | null, date?: string, bp?: number | null][];
  /** WIRP.BR path columns by point label. */
  path?: Record<string, { move?: number; prem?: number; note?: string; premNote?: string; s25?: [number, number, number]; s50?: [number, number, number] }>;
  hypotheses?: string[];
  spreadBp?: number;
}

function ratesBuffer(key: string, curves: Curve[], policy: { rate?: number; label?: string } = {}, personal = false): ArrayBuffer {
  const rows = curves.flatMap((c) => c.points.map((p) => ({ c, p })));
  const status = {
    key,
    refreshing: false,
    policy_rate: policy.rate ?? null,
    policy_label: policy.label ?? null,
    policy_source: null,
    curves: curves.map((c) => ({
      id: c.id,
      label: c.label,
      date: c.date ?? null,
      state: c.state ?? "live",
      reason: c.reason ?? null,
      source: c.personal === true ? "tradingview" : "fred",
      personal_use: c.personal === true,
      known_at: "2026-12-08T18:00:00Z",
      delay_minutes: null,
      ...(c.hypotheses !== undefined ? { hypotheses: c.hypotheses } : {}),
      ...(c.spreadBp !== undefined ? { spread_bp: c.spreadBp } : {}),
    })),
  };
  const extra = (r: { c: Curve; p: Curve["points"][number] }) => r.c.path?.[r.p[0]];
  const stepCols = (["s25", "s50"] as const).flatMap((k) =>
    (["lo_bp", "p_lo", "p_hi"] as const).map((name, i) => ({
      name: `step${k.slice(1)}_${name}`,
      type: "f64" as const,
      values: rows.map((r) => extra(r)?.[k]?.[i] ?? null),
    })),
  );
  return encodeTable(
    [
      { name: "curve_id", type: "utf8", values: rows.map((r) => r.c.id) },
      { name: "label", type: "utf8", values: rows.map((r) => r.p[0]) },
      { name: "years", type: "f64", values: rows.map((r) => r.p[1]) },
      { name: "value", type: "f64", values: rows.map((r) => r.p[2]) },
      { name: "date", type: "utf8", values: rows.map((r) => r.p[3] ?? null) },
      { name: "change_bp", type: "f64", values: rows.map((r) => r.p[4] ?? null) },
      { name: "move_bp", type: "f64", values: rows.map((r) => extra(r)?.move ?? null) },
      { name: "prem_bp", type: "f64", values: rows.map((r) => extra(r)?.prem ?? null) },
      { name: "note", type: "utf8", values: rows.map((r) => extra(r)?.note ?? null) },
      { name: "prem_note", type: "utf8", values: rows.map((r) => extra(r)?.premNote ?? null) },
      ...stepCols,
    ],
    { "sentinel.status": JSON.stringify(status), ...(personal ? { "sentinel.use_class": "personal_use" } : {}) },
  );
}

function hubOf(serve: (q: ArrowQueryRequest) => ArrayBuffer | Promise<ArrayBuffer>): DataHubClient & { queries: ArrowQueryRequest[]; commands: string[] } {
  const queries: ArrowQueryRequest[] = [];
  const commands: string[] = [];
  return {
    queries,
    commands,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: (name: string) => {
      commands.push(name);
      return Promise.resolve({ state: "fresh" } as never);
    },
    queryArrowBatch: async (q) => {
      queries.push(q);
      return serve(q);
    },
  };
}

function ctxOf(hub: DataHubClient, code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return { panelId: "p1", commandCode: code, invokedCode: code, tickerGroup: "none", dataHub: hub, onFreshnessChange: vi.fn(), onNavigateSymbol: vi.fn(), ...extra };
}

async function settle(): Promise<void> {
  for (let r = 0; r < 4; r++) {
    for (let i = 0; i < 20; i++) await Promise.resolve();
    await new Promise((res) => setTimeout(res, 0));
  }
}

let host: HTMLElement;
const handles: { unmount(): void }[] = [];
function mount(ctx: WidgetMountContext): void {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes(ctx.commandCode));
  if (reg === undefined) throw new Error(`no registration for ${ctx.commandCode}`);
  handles.push(reg.mount(host, ctx));
}
const cells = (): string[][] =>
  [...host.querySelectorAll<HTMLElement>(".ui-table__rows [role=row]")].map((r) => [...r.querySelectorAll<HTMLElement>("[role=cell]")].map((c) => c.textContent ?? ""));
const text = (): string => host.textContent ?? "";

beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
});
afterEach(() => {
  for (const h of handles.splice(0)) h.unmount();
  host.remove();
});

describe("models", () => {
  it("hpRows: newest first, change against the previous close, null for the oldest", () => {
    const rows = hpRows(barsOf([10, 11, 9.9]));
    expect(rows.map((r) => r.close)).toEqual([9.9, 11, 10]);
    expect(rows[0]?.chgPct).toBeCloseTo(-10, 10);
    expect(rows[1]?.chgPct).toBeCloseTo(10, 10);
    expect(rows[2]?.chgPct).toBeNull();
  });

  it("regressBeta recovers beta and alpha; R² is 1 on an exact fit; too few sessions is null", () => {
    const { sec, bench } = pair(120, 1.5, 0.0002);
    const r = regressBeta(sec, bench, "1Y");
    expect(r).not.toBeNull();
    expect(r?.beta).toBeCloseTo(1.5, 9);
    expect(r?.alpha).toBeCloseTo(0.0002, 9);
    expect(r?.r2).toBeCloseTo(1, 9);
    expect(r?.n).toBe(119);
    const short = pair(MIN_OBSERVATIONS, 1);
    expect(regressBeta(short.sec, short.bench, "1Y")).toBeNull();
    // Only common sessions count: a benchmark starting later shortens the sample.
    const late = barsOf([...Array(60).keys()].map((i) => 100 + Math.sin(i)), T0 + 60 * DAY);
    expect(regressBeta(sec, late, "1Y")?.n).toBe(59);
    expect(defaultBenchmark("B3")).toEqual({ symbol: "BOVA11", exchange: "B3" });
    expect(defaultBenchmark("BVMF")).toEqual({ symbol: "BOVA11", exchange: "B3" });
    expect(defaultBenchmark("US").symbol).toBe("SPY");
  });

  it("decodeRates, curveRows and wirpRows keep nulls and join by label", () => {
    const r = decodeRates(
      ratesBuffer("GC.US", [
        { id: "latest", label: "Latest", date: "2026-12-07", points: [["10Y", 10, 4.1], ["2Y", 2, 3.5]] },
        { id: "1M", label: "1 month ago", date: "2026-11-07", points: [["2Y", 2, 3.6], ["10Y", 10, null]] },
      ]),
    );
    const rows = curveRows(r);
    expect(rows.map((x) => x.label)).toEqual(["2Y", "10Y"]);
    expect(rows[0]?.compares["1M"]).toEqual({ value: 3.6, changeBp: -10 });
    expect(rows[1]?.compares["1M"]).toEqual({ value: null, changeBp: null });
    const w = wirpRows(
      decodeRates(
        ratesBuffer("WIRP.BR", [
          { id: "market", label: "Market-implied (DI1)", points: [["R8/2026", 0.03, 14.25, "2026-12-09", 0]] },
          { id: "survey", label: "BCB Focus survey (median)", points: [["R8/2026", 0.03, 14.25, "2026-12-09", 0], ["R1/2027", 0.12, 13.75, "2027-01-27", -50]] },
        ]),
      ),
    );
    expect(w.map((x) => [x.meeting, x.implied, x.survey, x.surveyBp])).toEqual([
      ["R8/2026", 14.25, 14.25, 0],
      ["R1/2027", null, 13.75, -50],
    ]);
  });
});

describe("GC", () => {
  it("draws the Treasury curve with the compare column in bp and asks rates.curves GC.US", async () => {
    const hub = hubOf(() =>
      ratesBuffer("GC.US", [
        { id: "latest", label: "Latest", date: "2026-12-07", points: [["2Y", 2, 3.5], ["10Y", 10, 4.1], ["30Y", 30, 4.4]] },
        { id: "1M", label: "1 month ago", date: "2026-11-07", points: [["2Y", 2, 3.6], ["10Y", 10, 4.0], ["30Y", 30, 4.403]] },
      ]),
    );
    mount(ctxOf(hub, "GC"));
    await settle();
    expect(hub.queries[0]).toMatchObject({ kind: "dataset", dataset: "rates.curves", key: "GC.US" });
    expect(cells()).toEqual([
      ["2Y", "3.500", "3.600", "−10"],
      ["10Y", "4.100", "4.000", "+10"],
      // −0.3 bp rounds to "0", never "−0".
      ["30Y", "4.400", "4.403", "0"],
    ]);
    expect(host.querySelector(".mkt-curve")?.getAttribute("data-points")).toBe("3,3");
    expect(text()).not.toContain("Personal use");
  });

  it("BR without personal-use sources says so; no rows are invented", async () => {
    const hub = hubOf(() => ratesBuffer("GC.BR", [{ id: "latest", label: "Latest", state: "unavailable", reason: "NO_SOURCE", points: [] }]));
    mount(ctxOf(hub, "GC", { modifier: "BR" }));
    await settle();
    expect(hub.queries[0]).toMatchObject({ key: "GC.BR" });
    expect(text()).toContain("No Brazil curve.");
    expect(text()).toContain("needs personal-use sources");
    expect(cells()).toEqual([]);
  });

  it("BR adds the B3 swap pré / real / breakeven curves of board.swap CURVE (batch S)", async () => {
    const swap = encodeTable(
      [
        { name: "dc", type: "f64", values: [30, 360] },
        { name: "du", type: "f64", values: [21, 250] },
        { name: "years", type: "f64", values: [21 / 252, 250 / 252] },
        { name: "pre", type: "f64", values: [14, 13.5] },
        { name: "real", type: "f64", values: [null, 7] },
        { name: "bei", type: "f64", values: [null, 6.074766] },
      ],
      {
        "sentinel.status": JSON.stringify({ state: "live", reason: null, source: "b3_swap", personal_use: false, known_at_ms: Date.UTC(2026, 11, 10, 15), refreshing: false, notes: { session: "2026-12-10" }, tables: ["curve"], table: "curve" }),
      },
    );
    const hub = hubOf((q) =>
      q.kind === "dataset" && q.dataset === "board.swap" ? swap : ratesBuffer("GC.BR", [{ id: "latest", label: "Latest", state: "unavailable", reason: "NO_SOURCE", points: [] }]),
    );
    mount(ctxOf(hub, "GC", { modifier: "BR" }));
    await settle();
    expect(hub.queries[0]).toMatchObject({ key: "GC.BR" });
    expect(hub.queries.some((q) => q.kind === "dataset" && q.dataset === "board.swap" && q.key === "CURVE" && q.params["table"] === "curve")).toBe(true);
    expect(text()).toContain("B3 swap curves (2026-12-10)");
    expect(text()).toContain("13.500");
    expect(text()).toContain("6.075");
    expect(host.querySelector("[data-role='b3-swap'] .mkt-curve")?.getAttribute("data-points")).toBe("2,1,1");
  });

  it("a withheld first answer (NOT_KNOWN_AS_OF) re-asks with a fresh cutoff", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    let n = 0;
    const hub = hubOf(() =>
      n++ === 0
        ? ratesBuffer("GC.US", [{ id: "latest", label: "Latest", state: "unavailable", reason: "NOT_KNOWN_AS_OF", points: [] }])
        : ratesBuffer("GC.US", [{ id: "latest", label: "Latest", points: [["10Y", 10, 4.1]] }]),
    );
    mount(ctxOf(hub, "GC"));
    for (let i = 0; i < 40; i++) await Promise.resolve();
    expect(text()).toContain("Loading…");
    await vi.advanceTimersByTimeAsync(3_100);
    expect(hub.queries.length).toBe(2);
    expect(cells()[0]?.[0]).toBe("10Y");
    vi.useRealTimers();
  });

  it("a host failure shows the unavailable statement", async () => {
    const hub = hubOf(() => Promise.reject({ kind: "host", detail: { code: "HOST_UNAVAILABLE" } }));
    mount(ctxOf(hub, "GC"));
    await settle();
    expect(text()).toContain("Rates are unavailable.");
  });
});

describe("WIRP", () => {
  it("BR: market-implied DI1 path and the Focus median per Copom meeting, personal-use labelled", async () => {
    const hub = hubOf(() =>
      ratesBuffer(
        "WIRP.BR",
        [
          { id: "market", label: "Market-implied (DI1)", personal: true, points: [["R8/2026", 0.03, 14.25, "2026-12-09", 0]] },
          { id: "survey", label: "BCB Focus survey (median)", points: [["R8/2026", 0.03, 14.25, "2026-12-09", 0], ["R1/2027", 0.12, 13.75, "2027-01-27", -50]] },
        ],
        { rate: 14.25, label: "Selic target" },
        true,
      ),
    );
    mount(ctxOf(hub, "WIRP"));
    await settle();
    expect(hub.queries[0]).toMatchObject({ key: "WIRP.BR" });
    expect(text()).toContain("Selic target: 14.25%");
    expect(text()).toContain("Market-implied (%)");
    expect(cells()).toEqual([
      ["R8/2026", "2026-12-09", "14.25", "0", "—", "—", "14.25", "0"],
      ["R1/2027", "2027-01-27", "—", "—", "—", "—", "13.75", "−50"],
    ]);
    expect(text()).toContain("Personal use");
  });

  const pathCurves = (): Curve[] => [
    {
      id: "market",
      label: "Market-implied Selic (DI1 bootstrap)",
      personal: true,
      points: [
        ["R8/2026", 0.03, 14.25, "2026-12-09", 0],
        ["R1/2027", 0.12, 14.0, "2027-01-27", -25],
        ["R2/2027", 0.25, 13.6, "2027-03-17", -65],
        ["R3/2027", 0.4, null, "2027-04-28", null],
      ],
      path: {
        "R8/2026": { move: 0, prem: 0, s25: [0, 1, 0], s50: [0, 1, 0] },
        "R1/2027": { move: -25, prem: 25, s25: [-25, 1, 0], s50: [-50, 0.5, 0.5] },
        "R2/2027": { move: -40, premNote: "STALE_SURVEY", s25: [-50, 0.4, 0.6], s50: [-50, 0.8, 0.2] },
        "R3/2027": { note: "NO_VERTEX_AFTER_MEETING", premNote: "TARGET_INDETERMINATE" },
      },
      hypotheses: ["H1: Expectations hypothesis", "H2: Constant CDI − Selic target spread", "H9: The Focus median is a point expectation"],
      spreadBp: -10,
    },
    { id: "survey", label: "BCB Focus survey (median)", points: [["R8/2026", 0.03, 14.25, "2026-12-09", 0], ["R1/2027", 0.12, 13.75, "2027-01-27", -50]] },
  ];

  it("BR: the Copom-implied path with moves, step odds on a 25 / 50 bp grid and the hypotheses", async () => {
    const hub = hubOf(() => ratesBuffer("WIRP.BR", pathCurves(), { rate: 14.25, label: "Selic target" }, true));
    mount(ctxOf(hub, "WIRP"));
    await settle();
    expect(cells()).toEqual([
      ["R8/2026", "2026-12-09", "14.25", "0", "0", "0 100%", "14.25", "0"],
      ["R1/2027", "2027-01-27", "14.00", "−25", "−25", "−25 100%", "13.75", "−50"],
      ["R2/2027", "2027-03-17", "13.60", "−65", "−40", "−50 40% · −25 60%", "—", "—"],
      ["R3/2027", "2027-04-28", "—", "—", "—", "no DI1 contract after this meeting", "—", "—"],
    ]);
    expect(text()).toContain("Odds (25 bp steps)");
    expect(text()).toContain("CDI − target −10 bp");
    const hyp = document.querySelector('[data-role="hypotheses"]');
    expect(hyp?.textContent).toContain("H2: Constant CDI");
    expect(hyp?.textContent).not.toContain("H9");
    expect(text()).not.toContain("Premium vs Focus");
    // The 50 bp grid.
    const btn = Array.from(document.querySelectorAll('[data-role="step-grid"] button')).find((b) => b.textContent === "50 bp") as HTMLButtonElement;
    btn.click();
    await settle();
    expect(cells().map((r) => r[5])).toEqual(["0 100%", "−50 50% · 0 50%", "−50 80% · 0 20%", "no DI1 contract after this meeting"]);
  });

  it("WIRP PREM: the premium of the implied target over the Focus median, with its reasons", async () => {
    const hub = hubOf(() => ratesBuffer("WIRP.BR", pathCurves(), { rate: 14.25, label: "Selic target" }, true));
    mount(ctxOf(hub, "WIRP", { modifier: "PREM" }));
    await settle();
    expect(hub.queries[0]).toMatchObject({ key: "WIRP.BR" });
    expect(text()).toContain("Premium vs Focus (bp)");
    expect(cells().map((r) => r[8])).toEqual(["0", "+25", "stale survey", "—"]);
    expect(document.querySelector('[data-role="hypotheses"]')?.textContent).toContain("H9");
  });

  it("US: fed funds futures path without a survey column", async () => {
    const hub = hubOf(() =>
      ratesBuffer("WIRP.US", [{ id: "market", label: "Market-implied (fed funds futures)", personal: true, points: [["Dec 09", 0.01, 3.08, "2026-12-09", -25]] }], {
        rate: 3.375,
        label: "Fed funds target 3.25–3.50",
      }),
    );
    mount(ctxOf(hub, "WIRP", { modifier: "US" }));
    await settle();
    expect(cells()).toEqual([["Dec 09", "2026-12-09", "3.08", "−25"]]);
    expect(text()).toContain("Fed funds target 3.25–3.50");
  });
});

describe("HP and BETA", () => {
  const FIGI = "BBG000BNSZP1";
  const BENCH = "BBG000BZGZG1";

  it("HP lists stored daily bars newest first with % change; an empty store asks the host to sync", async () => {
    let synced = false;
    const bars = barsOf([10, 11, 9.9], Math.floor(Date.now() / 1000 / DAY) * DAY - 3 * DAY);
    const hub = hubOf((q) => (q.kind === "ohlcv" && synced ? encodeOhlcvArrow(bars) : encodeOhlcvArrow(allocBars(0))));
    const exec = hub.executeControlCommand;
    hub.executeControlCommand = (name: string, payload: unknown) => {
      synced = true;
      return exec(name, payload);
    };
    mount(ctxOf(hub, "HP", { canonicalFigi: FIGI, symbolDisplay: "PETR4 B3" }));
    await settle();
    expect(hub.commands).toEqual(["request_ohlcv_sync"]);
    const rows = cells();
    expect(rows.map((r) => r[4])).toEqual(["9.90", "11.00", "10.00"]);
    expect(rows[0]?.[6]).toBe("−10.00");
    expect(rows[2]?.[6]).toBe("—");
    expect(text()).toContain("3 sessions");
  });

  it("HP with an empty store says why the sync could not fill it", async () => {
    const hub = hubOf(() => encodeOhlcvArrow(allocBars(0)));
    hub.executeControlCommand = (name: string) => {
      hub.commands.push(name);
      return Promise.reject({ kind: "vault_locked" });
    };
    mount(ctxOf(hub, "HP", { canonicalFigi: FIGI, symbolDisplay: "PETR4 B3" }));
    await settle();
    expect(hub.commands).toEqual(["request_ohlcv_sync"]);
    expect(text()).toContain("Vault locked.");
    expect(text()).toContain("Unlock it in KEYS to fetch history.");
    expect(cells()).toEqual([]);
  });

  it("HP without a security asks for one", async () => {
    mount(ctxOf(hubOf(() => new ArrayBuffer(0)), "HP"));
    await settle();
    expect(text()).toContain("Load a security first.");
  });

  it("BETA regresses the security on the resolved benchmark and shows window, R² and observations", async () => {
    const { sec, bench } = pair(80, 2);
    const hub = hubOf((q) => (q.kind === "ohlcv" ? encodeOhlcvArrow(q.figi === BENCH ? bench : sec) : new ArrayBuffer(0)));
    const resolveIdentity = vi.fn(async () => ({ figi: BENCH, symbolDisplay: "BOVA11 B3", resolution: "deterministic_verified" as const }));
    mount(ctxOf(hub, "BETA", { canonicalFigi: FIGI, symbolDisplay: "PETR4 B3", resolveIdentity }));
    await settle();
    expect(resolveIdentity).toHaveBeenCalledWith({ symbol: "BOVA11", exchange: "B3" });
    expect(Number(host.querySelector<HTMLElement>("[data-beta]")?.dataset["beta"])).toBeCloseTo(2, 6);
    expect(text()).toContain("Observations79");
    expect(text()).toContain("R²1.000");
    expect(host.querySelector(".mkt-scatter")?.getAttribute("data-points")).toBe("79");
  });

  it("BETA without a resolvable benchmark says so", async () => {
    mount(ctxOf(hubOf(() => new ArrayBuffer(0)), "BETA", { canonicalFigi: FIGI, symbolDisplay: "AAPL US" }));
    await settle();
    expect(text()).toContain("The benchmark could not be resolved.");
  });
});
