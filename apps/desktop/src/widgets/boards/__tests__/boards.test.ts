// @vitest-environment jsdom
// Batch S board pack (PersonalBB parity, Brazil rates and credit): registrations, the `board.<board>` requests each
// panel sends, host values and notes on screen, honest statements for missing keys, drill-down, unmount. Synthetic
// buffers only (made-up titles, issuers and numbers; no vendor payloads).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
import { WIDGET_REGISTRATIONS } from "../index";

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
const live = (source: string, notes: Record<string, string>, tables: string[], table: string): Record<string, string> =>
  meta({ state: "live", reason: null, source, personal_use: false, known_at_ms: NOW_MS, refreshing: false, notes, tables, table });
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
const activateFirstRow = (): void => {
  const row = host.querySelector<HTMLElement>("[data-key='0']") ?? host.querySelector<HTMLElement>(".ui-table__row");
  row?.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
  row?.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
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

describe("batch S pack", () => {
  it("registers the batch-S codes", () => {
    expect(WIDGET_REGISTRATIONS.flatMap((r) => r.codes)).toEqual(["SWAP", "BOND", "TD", "DEB", "AUCT", "CRED", "CRPR", "TERMP", "TRACE"]);
    expect(WIDGET_REGISTRATIONS.every((r) => r.freshnessMode === "eod")).toBe(true);
  });

  it("SWAP shows the host's tenors, changes and breakeven", async () => {
    const hub = hubOf(() =>
      buf(
        [
          { name: "tenor", type: "utf8", values: ["1Y", "2Y"] },
          { name: "pre", type: "f64", values: [13.5, 13.0] },
          { name: "d1d", type: "f64", values: [-1, 2] },
          { name: "real", type: "f64", values: [7.0, 7.2] },
          { name: "bei", type: "f64", values: [6.074766, 5.41] },
        ],
        live("b3_swap", { session: "2026-12-10", compare_1d: "2026-12-09" }, ["tenors"], "tenors"),
      ),
    );
    const p = mount(ctxOf(hub, "SWAP"));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "board.swap", key: "*" });
    expect(hub.queries[0]?.params["table"]).toBe("tenors");
    expect(text()).toContain("13.500");
    expect(text()).toContain("6.075");
    expect(text()).toContain("2026-12-09");
    p.unmount();
    expect(host.children).toHaveLength(0);
  });

  it("BOND sends the pricing params and shows the engine's PU and flows", async () => {
    const hub = hubOf(() =>
      buf(
        [
          { name: "date", type: "utf8", values: ["2029-01-01"] },
          { name: "du", type: "f64", values: [517] },
          { name: "cf", type: "f64", values: [1000] },
          { name: "pv", type: "f64", values: [763.439] },
        ],
        live("engine", { kind: "LTN", pu: "763.439999", macaulay: "2.0516" }, ["flows", "scenarios"], "flows"),
      ),
    );
    const p = mount(ctxOf(hub, "BOND"));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "board.bond", key: "LTN" });
    expect(text()).toContain("763.439999");
    expect(text()).toContain("2029-01-01");
    p.unmount();
  });

  it("TD without the brapi key says so, then lists titles and drills into history", async () => {
    let keyed = false;
    const hub = hubOf((q) => {
      if (!keyed) return buf([], meta({ state: "unavailable", reason: "MISSING_CREDENTIAL", source: "brapi", personal_use: false, refreshing: false, notes: {}, tables: [] }));
      return q.key === "*"
        ? buf(
            [
              { name: "symbol", type: "utf8", values: ["tesouro-prefixado-2029"] },
              { name: "name", type: "utf8", values: ["Tesouro Prefixado"] },
              { name: "buy_rate", type: "f64", values: [14.12] },
              { name: "diff_buy", type: "f64", values: [0.0099] },
            ],
            live("brapi", { engine_check: "1/1 within the cent", base_date: "2026-12-08" }, ["titles"], "titles"),
          )
        : buf(
            [
              { name: "date", type: "utf8", values: ["2026-12-08"] },
              { name: "buy_rate", type: "f64", values: [14.12] },
            ],
            live("brapi", { symbol: "tesouro-prefixado-2029" }, ["history"], "history"),
          );
    });
    const first = mount(ctxOf(hub, "TD"));
    await settle();
    expect(text().toLowerCase()).toContain("key");
    first.unmount();
    keyed = true;
    const p = mount(ctxOf(hub, "TD"));
    await settle();
    expect(text()).toContain("1/1 within the cent");
    activateFirstRow();
    await settle();
    expect(hub.queries.some((q) => q.key === "tesouro-prefixado-2029" && q.params["table"] === "history")).toBe(true);
    p.unmount();
  });

  it("DEB sends its filters and drills into a code", async () => {
    const hub = hubOf((q) =>
      q.key === "*"
        ? buf(
            [
              { name: "code", type: "utf8", values: ["ZZAL11"] },
              { name: "issuer", type: "utf8", values: ["ALFA SINTETICA S.A."] },
              { name: "anbima_rate", type: "f64", values: [0.9] },
            ],
            live("snd+anbima", { found: "1", anbima_date: "2026-12-10" }, ["debentures"], "debentures"),
          )
        : buf([{ name: "date", type: "utf8", values: ["2026-12-10"] }], live("snd+anbima", { issuer: "ALFA SINTETICA S.A.", coupon: "DI + 1.60%" }, ["anbima"], "anbima")),
    );
    const p = mount(ctxOf(hub, "DEB"));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "board.deb", key: "*" });
    expect(text()).toContain("ALFA SINTETICA S.A.");
    activateFirstRow();
    await settle();
    expect(hub.queries.some((q) => q.key === "ZZAL11")).toBe(true);
    expect(text()).toContain("DI + 1.60%");
    p.unmount();
  });

  it("AUCT, CRED, TERMP default to the US and send their windows", async () => {
    const hub = hubOf((q) =>
      buf(
        [
          { name: "label", type: "utf8", values: ["US high yield OAS"] },
          { name: "last_bp", type: "f64", values: [350] },
        ],
        live(q.dataset === "board.auct" ? "fiscal_data" : "fred_alfred", { avg_bid_to_cover: "2.50", years: "5" }, ["results", "spreads", "premia"], q.params["table"] ?? "results"),
      ),
    );
    for (const [code, params] of [
      ["AUCT", { table: "results", years: "1" }],
      ["CRED", { table: "spreads", years: "5" }],
      ["TERMP", { table: "premia", years: "5" }],
    ] as const) {
      const p = mount(ctxOf(hub, code));
      await settle();
      const q = hub.queries.find((x) => x.dataset === `board.${code.toLowerCase()}`);
      expect(q?.key).toBe("US");
      expect(q?.params).toMatchObject(params);
      p.unmount();
    }
    expect(hub.queries.length).toBeGreaterThanOrEqual(3);
  });

  it("CRED without the FRED key says so", async () => {
    const hub = hubOf(() => buf([], meta({ state: "unavailable", reason: "MISSING_CREDENTIAL", source: "fred_alfred", personal_use: false, refreshing: false, notes: {}, tables: [] })));
    const p = mount(ctxOf(hub, "CRED"));
    await settle();
    expect(text().toLowerCase()).toContain("key");
    p.unmount();
  });

  it("CRPR lists countries and drills into one", async () => {
    const hub = hubOf((q) =>
      q.key === "*"
        ? buf(
            [
              { name: "country", type: "utf8", values: ["Country00"] },
              { name: "sp", type: "utf8", values: ["BB"] },
              { name: "avg_notch", type: "f64", values: [10.3] },
            ],
            live("wikipedia", { countries: "1", license: "Wikipedia, CC BY-SA 4.0" }, ["ratings"], "ratings"),
          )
        : buf([{ name: "agency", type: "utf8", values: ["Fitch"] }, { name: "rating", type: "utf8", values: ["BB"] }], live("wikipedia", { country: "Country00" }, ["agencies"], "agencies")),
    );
    const p = mount(ctxOf(hub, "CRPR"));
    await settle();
    expect(text()).toContain("CC BY-SA 4.0");
    activateFirstRow();
    await settle();
    expect(hub.queries.some((q) => q.key === "Country00")).toBe(true);
    p.unmount();
  });

  it("TRACE shows the month's activity", async () => {
    const hub = hubOf(() =>
      buf(
        [
          { name: "category", type: "utf8", values: ["Investment Grade"] },
          { name: "trades_total", type: "f64", values: [1100] },
          { name: "trades_mom_pct", type: "f64", values: [10] },
        ],
        live("finra_trace", { month: "2026-11" }, ["activity"], "activity"),
      ),
    );
    const p = mount(ctxOf(hub, "TRACE"));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "board.trace", key: "*" });
    expect(text()).toContain("2026-11");
    expect(text()).toContain("Investment Grade");
    p.unmount();
  });
});
