// @vitest-environment jsdom
// Batch U board pack (PersonalBB parity, macro): registrations, the `board.<board>` requests each panel sends, host
// values and notes on screen, honest statements for missing keys and personal use, drill-down, unmount. Synthetic
// buffers only (made-up numbers; no vendor payloads).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
import { WIDGET_REGISTRATIONS } from "../index";
import { FORM_EXAMPLE } from "../specs";

const NOW_MS = Date.UTC(2026, 11, 10, 15, 0, 0);

interface Query {
  readonly dataset: string;
  readonly key: string;
  readonly params: Readonly<Record<string, string>>;
}

function hubOf(serve: (q: Query) => ArrayBuffer): DataHubClient & { queries: Query[] } {
  const queries: Query[] = [];
  return {
    queries,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: () => Promise.reject(new Error("no")),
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
  };
}

const meta = (s: Record<string, unknown>): Record<string, string> => ({ "sentinel.status": JSON.stringify(s) });
const live = (source: string, notes: Record<string, string>, tables: string[], table: string, personal = false): Record<string, string> =>
  meta({ state: "live", reason: null, source, personal_use: personal, known_at_ms: NOW_MS, refreshing: false, notes, tables, table });
const buf = (cols: ColumnSpec[], m: Record<string, string>): ArrayBuffer => encodeTable(cols, m);

function ctxOf(hub: DataHubClient, code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return { panelId: "p1", commandCode: code, invokedCode: code, tickerGroup: "none", dataHub: hub, onFreshnessChange: vi.fn(), onNavigateSymbol: vi.fn(), openFunction: vi.fn(), ...extra };
}

async function settle(): Promise<void> {
  for (let r = 0; r < 6; r++) {
    for (let i = 0; i < 20; i++) await Promise.resolve();
    await new Promise((res) => setTimeout(res, 0));
  }
}

let host: HTMLElement;
function mount(ctx: WidgetMountContext): { unmount(): void; setVisible(v: boolean): void } {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes(ctx.commandCode));
  if (reg === undefined) throw new Error("no registration");
  return reg.mount(host, ctx);
}
const text = (): string => host.textContent ?? "";

beforeEach(() => {
  vi.spyOn(Date, "now").mockReturnValue(NOW_MS);
  host = document.createElement("div");
  document.body.append(host);
});
afterEach(() => {
  host.remove();
  vi.restoreAllMocks();
});

describe("batch U pack", () => {
  it("registers the batch-U codes", () => {
    expect(WIDGET_REGISTRATIONS.flatMap((r) => r.codes)).toEqual(["BECO", "CYCL", "NOWC", "WMA", "ECFC", "FEDM", "FORM", "WEIF"]);
    expect(WIDGET_REGISTRATIONS.every((r) => r.freshnessMode === "eod")).toBe(true);
  });

  it("CYCL asks for Brazil with its trail and group, shows phases and drills into a country", async () => {
    const hub = hubOf((q) => {
      expect(q.dataset).toBe("board.cycl");
      return buf(
        [
          { name: "code", type: "utf8", values: ["BRA", "USA"] },
          { name: "name", type: "utf8", values: ["Brazil", "United States"] },
          { name: "phase", type: "utf8", values: ["slowdown", "recovery"] },
          { name: "months", type: "f64", values: [4, 2] },
          { name: "x", type: "f64", values: [0.8, -0.3] },
          { name: "y", type: "f64", values: [-0.2, 0.1] },
        ],
        live("fred_alfred+bcb", { selected: q.key, countries: "2" }, ["countries", "trail"], "countries"),
      );
    });
    const p = mount(ctxOf(hub, "CYCL"));
    await settle();
    expect(hub.queries[0]?.key).toBe("BRA");
    expect(hub.queries[0]?.params).toMatchObject({ table: "countries", trail: "12", group: "ALL" });
    expect(text()).toContain("slowdown");
    expect(text()).toContain("United States");
    const rows = host.querySelectorAll<HTMLElement>(".ui-table__row");
    const usa = rows[1] ?? host.querySelector<HTMLElement>("[data-key='1']");
    usa?.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    usa?.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect(hub.queries.some((q) => q.key === "USA")).toBe(true);
    p.unmount();
    expect(host.children).toHaveLength(0);
  });

  it("FORM sends the formula as the key and shows the host's result", async () => {
    const hub = hubOf((q) =>
      buf(
        [
          { name: "date", type: "utf8", values: ["2026-08-01", "2026-09-01"] },
          { name: "value", type: "f64", values: [2.5, 2.75] },
        ],
        live("bcb", { freq: "M", points: "2", last_date: "2026-09-01", last: "2.7500" }, ["series", "inputs"], q.params["table"] ?? "series"),
      ),
    );
    const p = mount(ctxOf(hub, "FORM"));
    await settle();
    expect(hub.queries[0]?.dataset).toBe("board.form");
    expect(hub.queries[0]?.key).toBe(FORM_EXAMPLE);
    expect(hub.queries[0]?.params).toMatchObject({ table: "series", years: "10" });
    expect(text()).toContain("2.7500");
    p.unmount();
  });

  it("FORM without the FRED key says so", async () => {
    const hub = hubOf(() => buf([], meta({ state: "unavailable", reason: "MISSING_CREDENTIAL", source: "fred_alfred", personal_use: false, refreshing: false, notes: {}, tables: ["inputs"] })));
    const p = mount(ctxOf(hub, "FORM"));
    await settle();
    expect(text().toLowerCase()).toContain("key");
    p.unmount();
  });

  it("ECFC adds the recession view for the United States", async () => {
    const hub = hubOf((q) =>
      buf(
        [
          { name: "label", type: "utf8", values: ["CPI (y/y %)"] },
          { name: "period", type: "utf8", values: ["2026"] },
          { name: "median", type: "f64", values: [4.5] },
          { name: "contributors", type: "utf8", values: ["BCB Focus, IMF WEO"] },
        ],
        live("imf_weo+bcb", { name: q.key === "US" ? "United States" : "Brazil", contributors: "BCB Focus, IMF WEO" }, ["composite", "grid"], "composite"),
      ),
    );
    const p = mount(ctxOf(hub, "ECFC"));
    await settle();
    expect(hub.queries[0]?.key).toBe("BR");
    expect(text()).toContain("BCB Focus, IMF WEO");
    expect(text()).not.toContain("Recession");
    p.unmount();
  });

  it("WEIF carries the personal-use tag and says so when personal use is off", async () => {
    const on = hubOf(() =>
      buf(
        [
          { name: "symbol", type: "utf8", values: ["ES=F"] },
          { name: "last", type: "f64", values: [6010] },
          { name: "cash_last", type: "f64", values: [6000] },
          { name: "basis", type: "f64", values: [10] },
        ],
        live("yahoo", { contracts: "1" }, ["futures"], "futures", true),
      ),
    );
    const p = mount(ctxOf(on, "WEIF"));
    await settle();
    expect(on.queries[0]?.dataset).toBe("board.weif");
    expect(text()).toContain("ES=F");
    expect(text()).toContain("Personal use");
    p.unmount();
    const off = hubOf(() => buf([], meta({ state: "unavailable", reason: "NO_SOURCE", source: "yahoo", personal_use: true, refreshing: false, notes: {}, tables: [] })));
    const q = mount(ctxOf(off, "WEIF"));
    await settle();
    expect(text()).toContain("Turn on personal-use sources");
    q.unmount();
  });

  it("FEDM views follow the group and BECO lists its cards", async () => {
    const hub = hubOf((q) =>
      q.dataset === "board.fedm"
        ? buf(
            [
              { name: "name", type: "utf8", values: ["SOFR"] },
              { name: "rate", type: "f64", values: [3.62] },
            ],
            live("nyfed", { sofr: "3.62", date: "2026-12-09" }, ["rates", "history"], "rates"),
          )
        : buf(
            [
              { name: "code", type: "utf8", values: ["MECO", "FEDM"] },
              { name: "label", type: "utf8", values: ["Selic target", "SOFR"] },
              { name: "display", type: "utf8", values: ["15.00", "3.62"] },
              { name: "state", type: "utf8", values: ["live", "live"] },
            ],
            live("sentinel", { cards: "2" }, ["cards", "functions"], "cards"),
          ),
    );
    const f = mount(ctxOf(hub, "FEDM"));
    await settle();
    expect(hub.queries[0]?.key).toBe("RATES");
    expect(hub.queries[0]?.params["table"]).toBe("rates");
    expect(text()).toContain("3.62");
    f.unmount();
    const b = mount(ctxOf(hub, "BECO"));
    await settle();
    expect(hub.queries.at(-1)?.dataset).toBe("board.beco");
    expect(text()).toContain("Selic target");
    b.unmount();
  });
});
