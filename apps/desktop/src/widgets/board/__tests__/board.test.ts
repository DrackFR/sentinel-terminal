// @vitest-environment jsdom
// Batch K board pack (PersonalBB parity): registrations, the `board.<board>` requests each panel sends, host
// values and notes on screen, honest statements for unavailable sources, drill-down, unmount. Synthetic buffers
// only (made-up contracts and numbers; no vendor payloads).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
import { decodeBoard, pivotLong } from "../data";
import { WIDGET_REGISTRATIONS } from "../index";
import { cellText } from "../panel";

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
const live = (source: string, personal: boolean, notes: Record<string, string>, tables: string[], table: string): Record<string, string> =>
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

describe("decoders and helpers", () => {
  it("registers the batch-K codes", () => {
    expect(WIDGET_REGISTRATIONS.flatMap((r) => r.codes)).toEqual(["COMM", "CT", "CFVL", "FUTOPT", "OPTA", "OPOS", "VXC", "DSET", "DEFI", "COT", "FG"]);
  });

  it("decodes rows, notes and table names; nulls stay null", () => {
    const a = decodeBoard(
      buf(
        [
          { name: "symbol", type: "utf8", values: ["TSTF27", "TSTH27"] },
          { name: "value", type: "f64", values: [101, null] },
        ],
        live("brapi", false, { root: "TST" }, ["contracts"], "contracts"),
      ),
    );
    expect(a.state).toBe("live");
    expect(a.notes["root"]).toBe("TST");
    expect(a.tables).toEqual(["contracts"]);
    expect(a.rows[1]?.["value"]).toBeNull();
    expect(a.columns).toEqual(["symbol", "value"]);
    expect(decodeBoard(new ArrayBuffer(0)).state).toBe("unavailable");
  });

  it("pivots long-form series and flags projections", () => {
    const p = pivotLong([
      { series: "A", label: "Alpha", period: "2026-11", value: 1, forecast: 0 },
      { series: "A", label: "Alpha", period: "2027-01", value: 3, forecast: 1 },
      { series: "B", label: "Beta", period: "2026-11", value: null, forecast: 0 },
    ]);
    expect(p.periods).toEqual(["2026-11", "2027-01"]);
    expect(p.forecast.has("2027-01")).toBe(true);
    expect(p.rows).toHaveLength(2);
    expect(p.rows[0]?.["p:2027-01"]).toBe(3);
    expect(p.rows[1]?.["p:2026-11"]).toBeNull();
  });

  it("formats cells by kind", () => {
    expect(cellText(null)).toBe("—");
    expect(cellText(1.5, "signedPct")).toBe("+1.50%");
    expect(cellText(Date.UTC(2026, 11, 9), "date")).toBe("2026-12-09");
    expect(cellText("x", "num")).toBe("x");
  });
});

describe("panels", () => {
  it("CT asks for its root and shows contracts and notes", async () => {
    const hub = hubOf((q) => {
      expect(q.dataset).toBe("board.ct");
      return buf(
        [
          { name: "symbol", type: "utf8", values: ["TSTF27", "TSTH27"] },
          { name: "month", type: "utf8", values: ["2027-01", "2027-03"] },
          { name: "value", type: "f64", values: [101.25, 103.5] },
          { name: "expiry", type: "utf8", values: ["2027-01-04", "2027-03-01"] },
        ],
        live("brapi", false, { root: "TST", name: "Test future", slope: "contango 2.2%" }, ["contracts"], "contracts"),
      );
    });
    const p = mount(ctxOf(hub, "CT"));
    await settle();
    expect(hub.queries[0]?.key).toBe("CL");
    expect(hub.queries[0]?.params["table"]).toBe("contracts");
    expect(text()).toContain("TSTF27");
    expect(text()).toContain("101.2500");
    expect(text()).toContain("contango 2.2%");
    p.unmount();
    expect(host.children).toHaveLength(0);
  });

  it("COMM without personal use says so instead of showing values", async () => {
    const hub = hubOf(() => buf([], meta({ state: "unavailable", reason: "NO_SOURCE", source: "yahoo", personal_use: true, refreshing: false, notes: {}, tables: [] })));
    const p = mount(ctxOf(hub, "COMM"));
    await settle();
    expect(text()).toContain("Turn on personal-use sources");
    p.unmount();
  });

  it("COT screen rows drill into the contract history", async () => {
    const hub = hubOf((q) =>
      q.key === "*"
        ? buf(
            [
              { name: "code", type: "utf8", values: ["000001"] },
              { name: "name", type: "utf8", values: ["TEST CONTRACT"] },
              { name: "net", type: "f64", values: [3200] },
            ],
            live("cftc", false, { class: "SPEC" }, ["screen"], "screen"),
          )
        : buf(
            [
              { name: "as_of", type: "utf8", values: ["2026-11-24", "2026-12-01"] },
              { name: "net", type: "f64", values: [3000, 3200] },
            ],
            live("cftc", false, { name: "TEST CONTRACT", net: "3200" }, ["history"], "history"),
          ),
    );
    const p = mount(ctxOf(hub, "COT"));
    await settle();
    expect(hub.queries[0]?.params).toMatchObject({ table: "screen", class: "SPEC", window: "3Y" });
    const row = host.querySelector<HTMLElement>("[data-key='0']") ?? host.querySelector<HTMLElement>(".ui-table__row");
    expect(row).not.toBeNull();
    row?.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    row?.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect(hub.queries.some((q) => q.key === "000001" && q.params["table"] === "history")).toBe(true);
    p.unmount();
  });

  it("DSET pivots a dataset into series × period", async () => {
    const hub = hubOf((q) =>
      q.key === "*"
        ? buf([{ name: "id", type: "utf8", values: ["OILPX"] }], live("dbnomics", false, {}, ["catalog"], "catalog"))
        : buf(
            [
              { name: "series", type: "utf8", values: ["S1", "S1"] },
              { name: "label", type: "utf8", values: ["Test spot price", "Test spot price"] },
              { name: "period", type: "utf8", values: ["2026-11", "2027-01"] },
              { name: "value", type: "f64", values: [61.5, 63] },
              { name: "forecast", type: "f64", values: [0, 1] },
            ],
            live("dbnomics", false, { title: "Test dataset" }, ["pivot"], "pivot"),
          ),
    );
    const p = mount(ctxOf(hub, "DSET"));
    await settle();
    expect(text()).toContain("OILPX");
    p.unmount();
  });

  it("OPTA takes the panel's B3 security as its underlying", async () => {
    const hub = hubOf(() =>
      buf(
        [
          { name: "strike", type: "f64", values: [38, 40] },
          { name: "net_gex", type: "f64", values: [-5, 7] },
        ],
        live("brapi", false, { pcr_oi: "1.600", max_pain: "38.00" }, ["strikes", "expiries"], "strikes"),
      ),
    );
    const p = mount(ctxOf(hub, "OPTA", { symbolDisplay: "TEST4 B3" }));
    await settle();
    expect(hub.queries[0]?.key).toBe("TEST4");
    expect(text()).toContain("1.600");
    p.unmount();
  });

  it("OPOS shows the regime, flip and walls for the panel's security, with the strike band", async () => {
    const hub = hubOf(() =>
      buf(
        [
          { name: "strike", type: "f64", values: [38, 40] },
          { name: "dist_pct", type: "f64", values: [-5, 0] },
          { name: "net_gex", type: "f64", values: [-5_000, 7_000] },
          { name: "cum_gex", type: "f64", values: [-5_000, 2_000] },
          { name: "net_dex", type: "f64", values: [null, 3_000] },
        ],
        live("brapi", false, { regime: "Positive gamma: dealer hedging dampens moves", gamma_flip: "39.42", oi_call_wall: "40.00", snapshot: "2026-12-10T17:00:00Z" }, ["strikes", "walls", "expiries"], "strikes"),
      ),
    );
    const p = mount(ctxOf(hub, "OPOS", { symbolDisplay: "TEST4 B3" }));
    await settle();
    expect(hub.queries[0]?.dataset).toBe("board.opos");
    expect(hub.queries[0]?.key).toBe("TEST4");
    expect(hub.queries[0]?.params["band"]).toBe("20");
    expect(text()).toContain("Positive gamma");
    expect(text()).toContain("39.42");
    expect(text()).toContain("Cum. GEX");
    expect(text()).toContain("chain captured 2026-12-10 17:00 UTC");
    p.unmount();
  });
});
