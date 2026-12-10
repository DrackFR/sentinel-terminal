// @vitest-environment jsdom
// BAS (SPEC-0021 A8): the DEMO broker model's invariants, the badged DEMO fallback on the mock hub, the honest
// licensed-data statement and the real B3 investor flow on the host, the NOT_B3 statement, unmount.
// Synthetic buffers only (made-up numbers; no vendor payloads).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable } from "../data/arrow";
import { LICENSED_STATEMENT, NOT_B3_STATEMENT } from "../bas/index";
import { BAS_DEMO_BROKERS, BAS_STEPS, demoBroker, demoMarket, demoSecurity, grossOf, netOf, topByGross, TOP_N } from "../bas/model";
import { WIDGET_REGISTRATIONS } from "../index";

const NOW_MS = Date.UTC(2026, 11, 10, 15, 0, 0);

interface Query {
  readonly dataset: string;
  readonly key: string;
  readonly params: Readonly<Record<string, string>>;
}

function hubOf(serve: (q: Query) => Promise<ArrayBuffer>): DataHubClient & { queries: Query[] } {
  const queries: Query[] = [];
  return {
    queries,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: () => Promise.reject(new Error("no")),
    queryArrowBatch: (request) => {
      if (request.kind !== "dataset") return Promise.reject(new Error("kind"));
      const q = { dataset: request.dataset, key: request.key, params: request.params ?? {} };
      queries.push(q);
      return serve(q);
    },
  };
}

const meta = (s: Record<string, unknown>): Record<string, string> => ({ "sentinel.status": JSON.stringify(s) });
const status = (notes: Record<string, string>, tables: string[], table: string): Record<string, string> =>
  meta({ state: "eod", reason: null, source: "b3", personal_use: false, known_at_ms: NOW_MS - 3_600_000, refreshing: false, notes, tables, table });

const NOTES = { brokers: "LICENSED_ONLY: …", bulletin: "2026-12-08", cutoff: "2026-12-08", foreign_mtd_net: "1200" };
const TABLES = ["brokers", "investors", "daily"];

function hostBuffer(q: Query): ArrayBuffer {
  if (q.params["table"] === "daily") {
    return encodeTable(
      [
        { name: "date", type: "f64", values: [Date.UTC(2026, 11, 5), Date.UTC(2026, 11, 8)] },
        { name: "foreign", type: "f64", values: [400, 800] },
        { name: "foreign_cum", type: "f64", values: [400, 1200] },
        { name: "individual", type: "f64", values: [-300, -500] },
        { name: "individual_cum", type: "f64", values: [-300, -800] },
      ],
      status(NOTES, TABLES, "daily"),
    );
  }
  return encodeTable(
    [
      { name: "investor", type: "utf8", values: ["foreign", "individual"] },
      { name: "buy", type: "f64", values: [5_000, 2_000] },
      { name: "sell", type: "f64", values: [3_800, 2_800] },
      { name: "gross", type: "f64", values: [8_800, 4_800] },
      { name: "net", type: "f64", values: [1_200, -800] },
      { name: "share", type: "f64", values: [64.7, 35.3] },
    ],
    status(NOTES, TABLES, "investors"),
  );
}

function ctxOf(hub: DataHubClient, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return { panelId: "p1", commandCode: "BAS", invokedCode: "BAS", tickerGroup: "none", dataHub: hub, onFreshnessChange: vi.fn(), onNavigateSymbol: vi.fn(), openFunction: vi.fn(), ...extra };
}

async function settle(): Promise<void> {
  for (let r = 0; r < 6; r++) {
    for (let i = 0; i < 20; i++) await Promise.resolve();
    await new Promise((res) => setTimeout(res, 0));
  }
}

let host: HTMLElement;
const mount = (ctx: WidgetMountContext): { unmount(): void; setVisible(v: boolean): void } => {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes("BAS"));
  if (reg === undefined) throw new Error("no registration");
  return reg.mount(host, ctx);
};
const text = (): string => host.textContent ?? "";
const tab = (label: string): void => {
  const b = [...host.querySelectorAll<HTMLElement>("[data-id]")].find((e) => e.textContent === label);
  if (b === undefined) throw new Error(`no tab ${label}`);
  b.click();
};

beforeEach(() => {
  vi.spyOn(Date, "now").mockReturnValue(NOW_MS);
  host = document.createElement("div");
  document.body.append(host);
});
afterEach(() => {
  host.remove();
  vi.restoreAllMocks();
});

describe("BAS model (DEMO fixture)", () => {
  it("is deterministic, zero-sum across brokers at every step, and net = buy − sell", () => {
    const a = demoSecurity("PETR4");
    const b = demoSecurity("PETR4");
    expect(a.rows).toEqual(b.rows);
    expect(a.rows).toHaveLength(BAS_DEMO_BROKERS.length);
    for (let t = 0; t < BAS_STEPS; t++) {
      const sum = BAS_DEMO_BROKERS.reduce((s, br) => s + (a.series.get(br)?.[t] ?? 0), 0);
      expect(sum).toBe(0);
    }
    for (const r of a.rows) {
      expect(netOf(r)).toBeCloseTo(a.series.get(r.broker)?.[BAS_STEPS - 1] ?? NaN, 6);
      expect(r.buy).toBeGreaterThanOrEqual(0);
      expect(r.sell).toBeGreaterThanOrEqual(0);
    }
    expect(demoSecurity("VALE3").rows).not.toEqual(a.rows);
  });

  it("picks the top brokers by gross volume", () => {
    const rows = demoSecurity("WDOZ6").rows;
    const top = topByGross(rows);
    expect(top).toHaveLength(TOP_N);
    const g = (b: string): number => grossOf(rows.find((r) => r.broker === b) ?? { buy: 0, sell: 0 });
    const cut = g(top[TOP_N - 1] ?? "");
    for (const r of rows) if (!top.includes(r.broker)) expect(grossOf(r)).toBeLessThanOrEqual(cut);
  });

  it("market and broker views aggregate the same fixture", () => {
    const m = demoMarket();
    expect(m).toHaveLength(BAS_DEMO_BROKERS.length);
    for (let i = 1; i < m.length; i++) expect((m[i - 1]?.grossValue ?? 0) >= (m[i]?.grossValue ?? 0)).toBe(true);
    const b = demoBroker(BAS_DEMO_BROKERS[0] ?? "");
    expect(b.every((r) => r.gross >= Math.abs(r.net))).toBe(true);
  });
});

describe("BAS widget", () => {
  it("registers BAS for B3 securities with an end-of-day badge", () => {
    const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes("BAS"));
    expect(reg?.freshnessMode).toBe("eod");
    expect(reg?.supportedAssetClasses).toEqual(["EQ", "ETF", "FUT"]);
  });

  it("on the mock hub runs the broker views on the badged DEMO fixture", async () => {
    const hub = hubOf(() => Promise.resolve(new ArrayBuffer(0)));
    const w = mount(ctxOf(hub, { symbolDisplay: "PETR4 BZ Equity" }));
    await settle();
    expect(hub.queries[0]?.dataset).toBe("board.bas");
    expect(hub.queries[0]?.key).toBe("PETR4");
    expect(text()).toContain("Demo data");
    expect(text()).toContain(`SELECTED tracking top ${TOP_N}`);
    expect(host.querySelectorAll(".bas-chart__line")).toHaveLength(TOP_N);
    tab("Market view");
    expect(text()).toContain("Gross value (BRL)");
    tab("Investor flow");
    expect(text()).toContain("Investor flow needs the Sentinel host.");
    expect(text()).not.toContain("Demo data");
    w.unmount();
    expect(host.childElementCount).toBe(0);
  });

  it("on the host opens on the real B3 investor flow and states that broker views need licensed data", async () => {
    const hub = hubOf((q) => Promise.resolve(hostBuffer(q)));
    const w = mount(ctxOf(hub));
    await settle();
    expect(hub.queries.map((q) => [q.dataset, q.key, q.params["table"]])).toEqual([
      ["board.bas", "*", "investors"],
      ["board.bas", "*", "daily"],
    ]);
    expect(text()).toContain("Foreign");
    expect(text()).toContain("Individual");
    expect(text()).toContain("+1,200");
    expect(text()).not.toContain("Demo data");
    expect(host.querySelectorAll(".bas-chart__line")).toHaveLength(2);
    tab("Security view");
    expect(text()).toContain(LICENSED_STATEMENT.lead);
    expect(text()).not.toContain("Demo data");
    w.unmount();
  });

  it("states that a non-B3 security is out of scope", async () => {
    const hub = hubOf(() =>
      Promise.resolve(encodeTable([], meta({ state: "eod", reason: null, source: "b3", personal_use: false, known_at_ms: NOW_MS, refreshing: false, notes: { brokers: "LICENSED_ONLY", why: "NOT_B3: broker activity covers B3-listed securities only" }, tables: [] }))),
    );
    const w = mount(ctxOf(hub, { symbolDisplay: "AAPL US Equity" }));
    await settle();
    expect(text()).toContain(NOT_B3_STATEMENT.lead);
    w.unmount();
  });
});
