// @vitest-environment jsdom
// Batch N board pack (PersonalBB parity): registrations, the `board.<board>` requests each panel sends (key from the
// panel's security where scoped), host values and notes on screen, honest statements for missing keys, drill-down,
// unmount. Synthetic buffers only (made-up tickers, issuers and numbers; no vendor payloads).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
import { WIDGET_REGISTRATIONS } from "../index";
import { tickerOf } from "../specs";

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

beforeEach(() => {
  vi.spyOn(Date, "now").mockReturnValue(NOW_MS);
  host = document.createElement("div");
  document.body.append(host);
});
afterEach(() => {
  host.remove();
  vi.restoreAllMocks();
});

describe("batch N pack", () => {
  it("registers the batch-N codes", () => {
    expect(WIDGET_REGISTRATIONS.flatMap((r) => r.codes)).toEqual(["SETOR", "MNA", "RATG", "BANKS", "GOVC", "CO2", "ATTN"]);
    expect(WIDGET_REGISTRATIONS.every((r) => r.freshnessMode === "eod")).toBe(true);
  });

  it("reads the panel's security as a plain ticker", () => {
    expect(tickerOf(ctxOf(hubOf(() => new ArrayBuffer(0)), "RATG", { symbolDisplay: "TEST4 B3" }))).toBe("TEST4");
    expect(tickerOf(ctxOf(hubOf(() => new ArrayBuffer(0)), "RATG"))).toBeNull();
  });

  it("SETOR lists sectors, then drills into one with its multiples and fit", async () => {
    const hub = hubOf((q) => {
      expect(q.dataset).toBe("board.setor");
      return q.key === "*"
        ? buf(
            [
              { name: "id", type: "utf8", values: ["fin", "utl"] },
              { name: "sector", type: "utf8", values: ["Financeiro", "Utilidade Pública"] },
              { name: "sector_en", type: "utf8", values: ["Financials", "Utilities"] },
              { name: "count", type: "f64", values: [3, 1] },
            ],
            live("b3_index", { index: "IBRA", members: "4" }, ["sectors"], "sectors"),
          )
        : buf(
            [
              { name: "ticker", type: "utf8", values: ["AAAA4", "BBBB3"] },
              { name: "name", type: "utf8", values: ["Banco Alfa", "Banco Beta"] },
              { name: "pe", type: "f64", values: [5, 10] },
              { name: "score", type: "f64", values: [83.3, 50] },
              { name: "rank", type: "f64", values: [1, 2] },
            ],
            live("brapi", { sector: "Financeiro", sector_en: "Financials", fit_slope: "0.1250" }, ["members", "boxes"], "members"),
          );
    });
    const p = mount(ctxOf(hub, "SETOR"));
    await settle();
    expect(hub.queries[0]?.key).toBe("*");
    expect(hub.queries[0]?.params["table"]).toBe("sectors");
    expect(text()).toContain("Utilities");
    const row = host.querySelector<HTMLElement>("[data-key='0']") ?? host.querySelector<HTMLElement>(".ui-table__row");
    row?.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    row?.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect(hub.queries.some((q) => q.key === "FIN" || q.key === "fin")).toBe(true);
    expect(text()).toContain("Banco Alfa");
    expect(text()).toContain("0.1250");
    p.unmount();
    expect(host.children).toHaveLength(0);
  });

  it("RATG takes the panel's B3 security and shows the filings", async () => {
    const hub = hubOf(() =>
      buf(
        [
          { name: "filed", type: "utf8", values: ["2026-11-20"] },
          { name: "agency", type: "utf8", values: ["Fitch Ratings"] },
          { name: "grade", type: "utf8", values: [null] },
          { name: "subject", type: "utf8", values: ["Relatório Fitch Ratings"] },
        ],
        live("cvm_ipe", { name: "SINTETICA ALFA S.A.", reports: "1" }, ["reports"], "reports"),
      ),
    );
    const p = mount(ctxOf(hub, "RATG", { symbolDisplay: "TEST4 B3" }));
    await settle();
    expect(hub.queries[0]?.dataset).toBe("board.ratg");
    expect(hub.queries[0]?.key).toBe("TEST4");
    expect(hub.queries[0]?.params).toMatchObject({ table: "reports", years: "3" });
    expect(text()).toContain("Fitch Ratings");
    expect(text()).toContain("SINTETICA ALFA S.A.");
    p.unmount();
  });

  it("MNA sends its window and confidence and shows the deals", async () => {
    const hub = hubOf(() =>
      buf(
        [
          { name: "date", type: "utf8", values: ["2026-12-01"] },
          { name: "target", type: "utf8", values: ["SINTETICA ALFA S.A."] },
          { name: "type", type: "utf8", values: ["opa"] },
          { name: "conf", type: "utf8", values: ["high"] },
        ],
        live("cvm_ipe", { scan: "BR: 3 IPE filings", deals: "1" }, ["deals", "filings"], "deals"),
      ),
    );
    const p = mount(ctxOf(hub, "MNA"));
    await settle();
    expect(hub.queries[0]?.params).toMatchObject({ table: "deals", market: "ALL", days: "30", confidence: "MEDIUM" });
    expect(text()).toContain("BR: 3 IPE filings");
    expect(text()).toContain("opa");
    p.unmount();
  });

  it("SETOR without the brapi key says so", async () => {
    const hub = hubOf(() => buf([], meta({ state: "unavailable", reason: "MISSING_CREDENTIAL", source: "brapi", personal_use: false, refreshing: false, notes: {}, tables: [] })));
    const p = mount(ctxOf(hub, "SETOR", { symbolDisplay: "TEST4 B3" }));
    await settle();
    expect(hub.queries[0]?.key).toBe("TEST4");
    expect(text().toLowerCase()).toContain("key");
    p.unmount();
  });

  it("ATTN basket rows drill into a company's daily views", async () => {
    const hub = hubOf((q) =>
      q.key === "*"
        ? buf(
            [
              { name: "ticker", type: "utf8", values: ["TEST4"] },
              { name: "z_7d", type: "f64", values: [3.2] },
              { name: "spike", type: "utf8", values: ["SPIKE"] },
            ],
            live("wikimedia", { project: "en.wikipedia" }, ["rank"], "rank"),
          )
        : buf(
            [
              { name: "day", type: "utf8", values: ["2026-12-08", "2026-12-09"] },
              { name: "views", type: "f64", values: [100, 400] },
            ],
            live("wikimedia", { article: "Test_Company", spike: "YES" }, ["views"], "views"),
          ),
    );
    const p = mount(ctxOf(hub, "ATTN"));
    await settle();
    expect(hub.queries[0]?.params).toMatchObject({ table: "rank", project: "EN", days: "90" });
    const row = host.querySelector<HTMLElement>("[data-key='0']") ?? host.querySelector<HTMLElement>(".ui-table__row");
    row?.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    row?.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect(hub.queries.some((q) => q.key === "TEST4" && q.params["table"] === "views")).toBe(true);
    expect(text()).toContain("Test_Company");
    p.unmount();
  });

  it("BANKS, GOVC and CO2 ask their boards", async () => {
    for (const [code, board, table] of [
      ["BANKS", "board.banks", "banks"],
      ["GOVC", "board.govc", "contracts"],
      ["CO2", "board.co2", "assets"],
    ] as const) {
      const hub = hubOf(() => buf([{ name: "name", type: "utf8", values: ["Synthetic row"] }], live("x", {}, [table], table)));
      const p = mount(ctxOf(hub, code, { symbolDisplay: "TEST4 B3" }));
      await settle();
      expect(hub.queries[0]?.dataset).toBe(board);
      expect(hub.queries[0]?.params["table"]).toBe(table);
      p.unmount();
    }
  });
});
