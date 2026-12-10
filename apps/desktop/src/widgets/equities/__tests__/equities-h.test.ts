// @vitest-environment jsdom
// Equities batch H widgets: EM (earnings model matrix), EVT (source events + stored filings), GICS (screener
// sector tree, labelled not GICS), and the storage-backed CF, RA, KPI and STAT panels (requests, honest
// states, personal-use tag on price-based values). Synthetic buffers only.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
import { decodeEvents, decodeModel, decodeSectors, STATUS_KEY } from "../data";
import { WIDGET_REGISTRATIONS } from "../index";
import { decodeFilings, decodeStats, formatMetric, splitText } from "../stored-model";
import { MODEL_LINES, modelHeader, visibleGroups } from "../views-h";

interface Query {
  readonly dataset: string;
  readonly key: string;
  readonly params: Readonly<Record<string, string>>;
}

function hubOf(serve: (q: Query) => Promise<ArrayBuffer>): DataHubClient & { queries: Query[]; commands: string[] } {
  const queries: Query[] = [];
  const commands: string[] = [];
  return {
    queries,
    commands,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: (command: string) => {
      commands.push(command);
      return Promise.resolve({ state: "fresh" } as never);
    },
    queryArrowBatch: (request) => {
      if (request.kind !== "dataset") return Promise.reject(new Error("kind"));
      const q = { dataset: request.dataset, key: request.key, params: request.params ?? {} };
      queries.push(q);
      return serve(q);
    },
  };
}

function ctxOf(hub: DataHubClient, code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return {
    panelId: `p-${code}`,
    commandCode: code,
    invokedCode: code,
    tickerGroup: "A",
    dataHub: hub,
    onFreshnessChange: vi.fn(),
    onNavigateSymbol: vi.fn(),
    ...extra,
  };
}

async function settle(): Promise<void> {
  for (let r = 0; r < 4; r++) {
    for (let i = 0; i < 20; i++) await Promise.resolve();
    await new Promise((res) => setTimeout(res, 0));
  }
}

const mount = (ctx: WidgetMountContext, el: HTMLElement): { unmount(): void; setVisible(v: boolean): void } => {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes(ctx.commandCode));
  if (reg === undefined) throw new Error("no registration");
  return reg.mount(el, ctx);
};

const status = (o: Record<string, unknown>): Record<string, string> => ({
  [STATUS_KEY]: JSON.stringify({ state: "live", reason: null, source: "yahoo", personal_use: true, known_at: "2026-12-09T12:00:00Z", refreshing: false, name: "Synth Inc", symbol: "SYNA", currency: "USD", ...o }),
});
const PERSONAL = { "sentinel.use_class": "personal_use" };
const SEC = { canonicalFigi: "BBG000SYNTH1", symbolDisplay: "SYNA US" };

const utf8 = (name: string, values: (string | null)[]): ColumnSpec => ({ name, type: "utf8", values });
const f64 = (name: string, values: (number | null)[]): ColumnSpec => ({ name, type: "f64", values });
const u32 = (name: string, values: (number | null)[]): ColumnSpec => ({ name, type: "u32", values });
const bool = (name: string, values: (boolean | null)[]): ColumnSpec => ({ name, type: "bool", values });

function modelBuffer(): ArrayBuffer {
  return encodeTable(
    [
      utf8("period", ["Q3 2026", "Q4 2026", "FY2025", "FY2027"]),
      utf8("kind", ["quarter", "quarter", "year", "year"]),
      utf8("status", ["reported", "estimate", "reported", "estimate"]),
      utf8("code", [null, "0q", null, "0y"]),
      utf8("end_date", ["2026-09-30", "2026-12-31", null, "2027-09-30"]),
      f64("eps_actual", [1.9, null, null, null]),
      f64("eps_estimate", [1.8, 2.2, null, 8]),
      f64("surprise_pct", [0.0556, null, null, null]),
      f64("revenue_actual", [110e9, null, 400e9, null]),
      f64("revenue_estimate", [null, 120e9, null, 440e9]),
      u32("analysts", [null, 30, null, 35]),
    ],
    status({}),
  );
}

let host: HTMLElement;
beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => {
  host.remove();
  vi.restoreAllMocks();
});

describe("decoders", () => {
  it("decode the model, events and sector tree with nulls kept", () => {
    const m = decodeModel(modelBuffer());
    expect(m.model.map(modelHeader)).toEqual(["Q3 2026", "Q4 2026E", "FY2025", "FY2027E"]);
    expect(m.model[2]?.epsActual).toBeNull();
    expect(MODEL_LINES.find((l) => l.id === "eps")?.get(m.model[0]!)).toBe(1.9);
    const e = decodeEvents(
      encodeTable([utf8("date", ["2027-01-29", ""]), utf8("kind", ["earnings", "filing"]), utf8("title", ["Earnings", "x"]), bool("estimated", [true, false])], status({ filings: 3 })),
    );
    expect(e.events).toHaveLength(1);
    expect(e.filings).toBe(3);
    const s = decodeSectors(
      encodeTable([utf8("sector", ["Finance", "Finance"]), utf8("industry", [null, "Banks"]), u32("members", [2, 2]), utf8("leaders", ["BANK4", "BANK4"])], status({ focus_sector: "Finance", focus_industry: "Banks" })),
    );
    expect(s.focusIndustry).toBe("Banks");
    expect(visibleGroups(s.groups, new Set())).toHaveLength(1);
    expect(visibleGroups(s.groups, new Set(["Finance"]))).toHaveLength(2);
  });

  it("format metric units and split-like ratios", () => {
    const cell = (value: number, unit: string | null) => ({ value, unit, form: null, vintageId: null, knownAtUtc: null, knownAtBasis: null, sourcePublishedUtc: null, formula: null, derived: true });
    expect(formatMetric(cell(24.04, "%"))).toBe("24.0%");
    expect(formatMetric(cell(32.9, "x"))).toBe("32.9x");
    expect(formatMetric(cell(200, "price"))).toBe("200.00");
    expect(formatMetric(cell(109e9, "USD"))).toBe("109,000.0");
    expect(splitText(0.5)).toBe("2:1");
    expect(splitText(4)).toBe("1:4");
  });
});

describe("EM", () => {
  it("asks for the linked listing and draws reported and estimate columns", async () => {
    const hub = hubOf(() => Promise.resolve(modelBuffer()));
    const w = mount(ctxOf(hub, "EM", SEC), host);
    await settle();
    expect(hub.queries[0]).toEqual({ dataset: "eq.model", key: "BBG000SYNTH1", params: { ticker: "SYNA", exchange: "US" } });
    expect(host.textContent).toContain("Q4 2026E");
    expect(host.textContent).toContain("+5.6%");
    expect(host.textContent).toContain("Personal use");
    w.unmount();
  });

  it("says personal-use sources are needed when they are off", async () => {
    const hub = hubOf(() => Promise.resolve(encodeTable([utf8("period", [])], status({ state: "unavailable", reason: "NO_SOURCE", personal_use: false }))));
    const w = mount(ctxOf(hub, "EM", SEC), host);
    await settle();
    expect(host.textContent).toContain("Earnings model needs personal-use sources.");
    w.unmount();
  });
});

describe("EVT", () => {
  it("shows stored filings even with personal-use sources off", async () => {
    const hub = hubOf(() =>
      Promise.resolve(
        encodeTable(
          [
            utf8("date", ["2025-01-15", "2024-11-01"]),
            utf8("kind", ["filing", "filing"]),
            utf8("title", ["10-K/A filed (FY2024)", "10-K filed (FY2024)"]),
            bool("estimated", [false, false]),
            utf8("source", ["sec_edgar", "sec_edgar"]),
            bool("personal_use", [false, false]),
            utf8("detail", ["Publication 0001", "Publication 0002"]),
          ],
          status({ state: "unavailable", reason: "NO_SOURCE", personal_use: false, filings: 2 }),
        ),
      ),
    );
    const w = mount(ctxOf(hub, "EVT", SEC), host);
    await settle();
    expect(hub.queries[0]?.dataset).toBe("eq.events");
    expect(host.textContent).toContain("10-K/A filed (FY2024)");
    expect(host.textContent).toContain("SEC EDGAR");
    expect(host.textContent).toContain("need personal-use sources");
    expect(host.textContent).toContain("Shareholder meetings are not available");
    w.unmount();
  });
});

describe("GICS", () => {
  it("asks for the market tree with the linked focus and labels the taxonomy as not GICS", async () => {
    const hub = hubOf(() =>
      Promise.resolve(
        encodeTable(
          [
            utf8("sector", ["Finance", "Finance", "Utilities"]),
            utf8("industry", [null, "Banks", null]),
            u32("members", [2, 2, 1]),
            f64("mcap_usd", [1.5e11, 1.5e11, 5e10]),
            f64("chg_pct", [-0.5, -0.5, 0.3]),
            f64("pe_median", [8, 8, null]),
            utf8("leaders", ["BANK4, SYNB3", "BANK4, SYNB3", "DIVCO"]),
          ],
          status({ source: "tradingview", focus_sector: "Finance", focus_industry: "Banks", taxonomy: "screener" }),
        ),
      ),
    );
    const w = mount(ctxOf(hub, "GICS", { canonicalFigi: "BBG000SYNB31", symbolDisplay: "BANK4 B3" }), host);
    await settle();
    expect(hub.queries[0]).toEqual({ dataset: "eq.sectors", key: "GICS.BR", params: { focus: "BANK4" } });
    expect(host.textContent).toContain("not GICS");
    // The focus sector opens on its industries.
    expect(host.textContent).toContain("Banks");
    expect(host.textContent).toContain("BANK4: Finance / Banks");
    w.unmount();
  });
});

function statementBuffer(lines: [string, string, string, number | null][], meta: Record<string, string> = {}): ArrayBuffer {
  const ids = [...new Set(lines.map((l) => l[0]))];
  const periods = [...new Set(lines.map((l) => l[2]))];
  return encodeTable(
    [
      utf8("line_id", lines.map((l) => l[0])),
      utf8("line_label", lines.map((l) => l[1])),
      u32("line_order", lines.map((l) => ids.indexOf(l[0]))),
      utf8("period_label", lines.map((l) => l[2])),
      u32("period_order", lines.map((l) => periods.indexOf(l[2]))),
      utf8("period_end", lines.map(() => "2024-09-28")),
      f64("value", lines.map((l) => l[3])),
      utf8("unit", lines.map((l) => (l[0].endsWith("margin") || l[0] === "roe" ? "%" : l[0] === "pe" ? "x" : "USD"))),
      utf8("known_at_utc", lines.map(() => "2025-01-15T22:00:00Z")),
      utf8("formula", lines.map(() => null)),
      bool("derived", lines.map(() => true)),
    ],
    meta,
  );
}

describe("CF", () => {
  it("lists stored filings, then the cash-flow view, and asks the host to sync filings", async () => {
    const hub = hubOf((q) =>
      Promise.resolve(
        q.dataset === "cf.filings"
          ? encodeTable([
              utf8("vintage_id", ["0001234567-25-000020"]),
              utf8("form", ["10-K/A"]),
              utf8("source", ["sec_edgar"]),
              utf8("period_end", ["2024-09-28"]),
              utf8("period_label", ["FY2024"]),
              utf8("known_at_utc", ["2025-01-15T22:00:00Z"]),
              u32("facts", [12]),
              bool("amendment", [true]),
            ])
          : statementBuffer([
              ["cfo", "Cash from operations", "FY2024", 118e9],
              ["fcf", "Free cash flow", "FY2024", 109e9],
              ["fcf_margin", "Free cash flow margin", "FY2024", 27.84],
            ]),
      ),
    );
    const w = mount(ctxOf(hub, "CF", SEC), host);
    await settle();
    expect(hub.queries[0]).toEqual({ dataset: "cf.filings", key: "BBG000SYNTH1", params: {} });
    expect(hub.commands).toContain("request_fundamentals_sync");
    expect(hub.commands).not.toContain("request_ohlcv_sync");
    expect(host.textContent).toContain("10-K/A ✱");
    expect(host.textContent).toContain("SEC EDGAR");
    (host.querySelector('[data-id="cash_flow"]') as HTMLElement).click();
    await settle();
    expect(hub.queries.at(-1)).toEqual({ dataset: "cf.view", key: "BBG000SYNTH1", params: { freq: "annual", periods: "10" } });
    expect(host.textContent).toContain("109,000.0");
    expect(host.textContent).toContain("27.8%");
    w.unmount();
  });

  it("dates a filing by the source's publication when it was captured later", () => {
    const filings = decodeFilings(
      encodeTable([
        utf8("vintage_id", ["2024-12-31.v1", "2025-03-31.v1"]),
        utf8("form", ["DFP", "ITR"]),
        utf8("source", ["cvm_dados_abertos", "cvm_dados_abertos"]),
        utf8("known_at_utc", ["2026-12-10T01:26:00Z", "2025-05-14T22:00:00Z"]),
        utf8("source_known_at_utc", ["2025-02-27T00:00:00Z", "2025-05-15T00:00:00Z"]),
        u32("facts", [10, 8]),
        bool("amendment", [false, false]),
      ]),
    );
    expect(filings.map((f) => f.publishedUtc)).toEqual(["2025-02-27T00:00:00Z", "2025-05-14T22:00:00Z"]);
  });

  it("says not synced yet when storage has no filings", async () => {
    const hub = hubOf(() => Promise.reject({ kind: "not_ready", detail: { component: "fundamentals" } }));
    const w = mount(ctxOf(hub, "CF", SEC), host);
    await settle();
    expect(host.textContent).toContain("Not synced yet.");
    w.unmount();
  });
});

describe("RA and KPI", () => {
  it("RA reads ratios, syncs filings and bars, and tags personal-use prices", async () => {
    const hub = hubOf(() =>
      Promise.resolve(
        statementBuffer(
          [
            ["roe", "Return on equity", "FY2024", 79.0],
            ["pe", "P/E", "FY2024", 32.9],
          ],
          PERSONAL,
        ),
      ),
    );
    const w = mount(ctxOf(hub, "RA", SEC), host);
    await settle();
    expect(hub.queries[0]).toEqual({ dataset: "ra.ratios", key: "BBG000SYNTH1", params: { freq: "annual", periods: "10" } });
    expect(hub.commands).toEqual(expect.arrayContaining(["request_fundamentals_sync", "request_ohlcv_sync"]));
    expect(host.textContent).toContain("79.0%");
    expect(host.textContent).toContain("32.9x");
    expect(host.textContent).toContain("Personal use");
    w.unmount();
  });

  it("KPI groups the metrics and explains a withheld value", async () => {
    const hub = hubOf(() =>
      Promise.resolve(
        encodeTable([
          utf8("group", ["valuation", "valuation", "profitability"]),
          utf8("metric_id", ["market_cap", "pe", "net_margin"]),
          utf8("label", ["Market value", "P/E (TTM)", "Net margin"]),
          f64("value", [null, null, 24.0]),
          utf8("unit", ["USD", "x", "%"]),
          utf8("basis", [null, null, "FY2024"]),
          utf8("known_at_utc", [null, null, "2025-01-15T22:00:00Z"]),
          utf8("note", ["no share count in CVM filings", null, null]),
        ]),
      ),
    );
    const w = mount(ctxOf(hub, "KPI", SEC), host);
    await settle();
    expect(hub.queries[0]?.dataset).toBe("kpi.summary");
    expect(host.textContent).toContain("Valuation");
    expect(host.textContent).toContain("Net margin (FY2024)");
    expect(host.textContent).toContain("24.0%");
    expect(host.textContent).toContain("Market value: no share count in CVM filings");
    w.unmount();
  });
});

describe("STAT", () => {
  const statBuffer = (): ArrayBuffer =>
    encodeTable(
      [
        utf8("kind", ["window", "window", "split_like"]),
        utf8("window", ["1M", "5Y", null]),
        utf8("label", ["1 month", "5 years", null]),
        bool("covered", [true, false, false]),
        utf8("start_date", ["2026-02-02", "2025-12-01", null]),
        utf8("end_date", ["2026-03-02", "2026-03-02", null]),
        u32("observations", [20, 59, 0]),
        f64("total_return", [1.23, -48.5, null]),
        f64("ann_vol", [14.2, 15.1, null]),
        f64("max_drawdown", [-2.1, -4.0, null]),
        u32("excluded", [0, 1, 0]),
        utf8("date", [null, null, "2026-01-15"]),
        f64("ratio", [null, null, 0.506]),
      ],
    );

  it("decodes windows and the split-like move", () => {
    const s = decodeStats(statBuffer());
    expect(s.windows.map((w) => w.id)).toEqual(["1M", "5Y"]);
    expect(s.splits).toEqual([{ date: "2026-01-15", ratio: 0.506 }]);
  });

  it("asks only for a bars sync and shows the windows and left-out moves", async () => {
    const hub = hubOf(() => Promise.resolve(statBuffer()));
    const w = mount(ctxOf(hub, "STAT", SEC), host);
    await settle();
    expect(hub.queries[0]).toEqual({ dataset: "stat.returns", key: "BBG000SYNTH1", params: {} });
    expect(hub.commands).toEqual(["request_ohlcv_sync"]);
    expect(host.textContent).toContain("+1.2%");
    expect(host.textContent).toContain("5Y*");
    expect(host.textContent).toContain("Split-like moves left out");
    expect(host.textContent).toContain("(1.98:1)");
    w.unmount();
  });

  it("says no bars are stored before the first sync", async () => {
    const hub = hubOf(() => Promise.reject({ kind: "not_ready", detail: { component: "ohlcv" } }));
    const w = mount(ctxOf(hub, "STAT", SEC), host);
    await settle();
    expect(host.textContent).toMatch(/Not synced yet\.|Fetching data for statistics\./);
    w.unmount();
  });
});
