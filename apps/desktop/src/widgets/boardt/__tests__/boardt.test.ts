// @vitest-environment jsdom
// Batch T board pack (PersonalBB parity, FX and global flows): registrations, the `board.<board>` requests each panel
// sends (FX pairs from the panel's security), host values and notes on screen, the personal-use tag, honest
// statements for missing keys, ALLQ's FX dispatch, unmount. Synthetic buffers only (made-up numbers; no vendor payloads).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { WIDGET_REGISTRATIONS as DERIVS } from "../../derivs/index";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
import { WIDGET_REGISTRATIONS } from "../index";
import { fxPairOf } from "../specs";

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
  const reg = [...WIDGET_REGISTRATIONS, ...DERIVS].find((r) => r.codes.includes(ctx.commandCode));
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

describe("batch T pack", () => {
  it("registers the batch-T codes", () => {
    expect(WIDGET_REGISTRATIONS.flatMap((r) => r.codes)).toEqual(["USD", "LIQ", "FLOW", "FRD", "FXFM", "FXFC", "BRMFX", "SDRV", "FEDS"]);
  });

  it("reads served FX pairs from typed or panel symbols", () => {
    expect(fxPairOf("EURUSD=X")).toBe("EURUSD");
    expect(fxPairOf("usd/brl")).toBe("USDBRL");
    expect(fxPairOf("EURUSD Curncy")).toBe("EURUSD");
    expect(fxPairOf("PETR4 B3")).toBeNull();
    expect(fxPairOf("USDUSD")).toBeNull();
    expect(fxPairOf("XAUUSD")).toBeNull();
  });

  it("FRD takes the panel's pair and shows the forward strip and its notes", async () => {
    const hub = hubOf(() =>
      buf(
        [
          { name: "tenor", type: "utf8", values: ["ON", "1M"] },
          { name: "days", type: "f64", values: [1, 30] },
          { name: "outright", type: "f64", values: [1.1001, 1.1032] },
          { name: "points", type: "f64", values: [0.1, 3.2] },
        ],
        live("fred+bcb", { pair: "EURUSD", spot: "1.100000", spot_source: "official", method: "covered parity, mid" }, ["forwards", "curves"], "forwards"),
      ),
    );
    const p = mount(ctxOf(hub, "FRD", { symbolDisplay: "EURUSD=X Curncy" }));
    await settle();
    expect(hub.queries[0]?.dataset).toBe("board.frd");
    expect(hub.queries[0]?.key).toBe("EURUSD");
    expect(hub.queries[0]?.params).toMatchObject({ table: "forwards", spot: "AUTO" });
    expect(text()).toContain("1M");
    expect(text()).toContain("covered parity, mid");
    p.unmount();
    expect(host.children).toHaveLength(0);
  });

  it("FEDS shows scored documents with the lexicon version", async () => {
    const hub = hubOf(() =>
      buf(
        [
          { name: "date", type: "f64", values: [Date.UTC(2026, 10, 18)] },
          { name: "kind", type: "utf8", values: ["statement"] },
          { name: "title", type: "utf8", values: ["Synthetic FOMC statement"] },
          { name: "score", type: "f64", values: [0.75] },
          { name: "hits", type: "f64", values: [4] },
        ],
        live("federalreserve", { lexicon: "fedtone-1", index: "0.40", documents: "1" }, ["documents", "index", "topics"], "documents"),
      ),
    );
    const p = mount(ctxOf(hub, "FEDS"));
    await settle();
    expect(hub.queries[0]?.dataset).toBe("board.feds");
    expect(hub.queries[0]?.params).toMatchObject({ table: "documents", window: "90", min_hits: "3" });
    expect(text()).toContain("Synthetic FOMC statement");
    expect(text()).toContain("fedtone-1");
    p.unmount();
  });

  it("BRMFX without the brapi key says so", async () => {
    const hub = hubOf(() => buf([], meta({ state: "unavailable", reason: "MISSING_CREDENTIAL", source: "brapi", personal_use: false, refreshing: false, notes: {}, tables: [] })));
    const p = mount(ctxOf(hub, "BRMFX"));
    await settle();
    expect(hub.queries[0]?.dataset).toBe("board.brmfx");
    expect(text().toLowerCase()).toContain("key");
    p.unmount();
  });

  it("USD, LIQ, FLOW, FXFM, FXFC and SDRV ask their boards", async () => {
    for (const [code, board, table] of [
      ["USD", "board.usd", "summary"],
      ["LIQ", "board.liq", "net"],
      ["FLOW", "board.flow", "b3_mtd"],
      ["FXFM", "board.fxfm", "ranges"],
      ["FXFC", "board.fxfc", "forecasts"],
      ["SDRV", "board.sdrv", "products"],
    ] as const) {
      const hub = hubOf(() => buf([{ name: "name", type: "utf8", values: ["Synthetic row"] }], live("x", {}, [table], table)));
      const p = mount(ctxOf(hub, code));
      await settle();
      expect(hub.queries[0]?.dataset).toBe(board);
      expect(hub.queries[0]?.params["table"]).toBe(table);
      p.unmount();
    }
  });

  it("ALLQ on a currency pair opens the FX contributors with the personal-use tag", async () => {
    const hub = hubOf(() =>
      buf(
        [
          { name: "source", type: "utf8", values: ["yahoo (personal use)", "ECB reference"] },
          { name: "kind", type: "utf8", values: ["market", "fixing"] },
          { name: "mid", type: "f64", values: [1.1002, 1.1] },
        ],
        live("yahoo+official", { pair: "EURUSD", composite: "1.100200" }, ["contributors"], "contributors", true),
      ),
    );
    const p = mount(ctxOf(hub, "ALLQ", { symbolDisplay: "EURUSD=X" }));
    await settle();
    expect(hub.queries[0]?.dataset).toBe("board.allqfx");
    expect(hub.queries[0]?.key).toBe("EURUSD");
    expect(text()).toContain("ECB reference");
    expect(text()).toContain("1.100200");
    expect(text().toLowerCase()).toContain("personal use");
    p.unmount();
  });
});
