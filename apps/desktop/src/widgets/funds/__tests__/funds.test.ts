// @vitest-environment jsdom
// Funds and FII pack (batch L): registrations, the board lifecycle (first table, then the answer's other
// tables) and the formats. Synthetic Arrow buffers shaped like `apps/desktop/src-tauri/src/commands/funds.rs`.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
import { fmtOf, fmtValue, noteLines, parseParams, securityKey } from "../data";
import { WIDGET_REGISTRATIONS } from "../index";

interface Query {
  readonly dataset: string;
  readonly key: string;
  readonly params: Readonly<Record<string, string>>;
}

const f64 = (name: string, values: (number | null)[]): ColumnSpec => ({ name, type: "f64", values });
const utf8 = (name: string, values: (string | null)[]): ColumnSpec => ({ name, type: "utf8", values });
const meta = (s: Record<string, unknown>): Record<string, string> => ({ "sentinel.status": JSON.stringify(s) });

function hubOf(serve: (q: Query) => ArrayBuffer): DataHubClient & { queries: Query[] } {
  const queries: Query[] = [];
  return {
    queries,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: <T>() => Promise.resolve({} as T),
    queryArrowBatch: (request) => {
      if (request.kind !== "dataset") return Promise.reject(new Error("kind"));
      const q = { dataset: request.dataset, key: request.key, params: request.params };
      queries.push(q);
      return Promise.resolve(serve(q));
    },
  } as DataHubClient & { queries: Query[] };
}

function ctxOf(hub: DataHubClient, code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return { panelId: "p1", commandCode: code, invokedCode: code, tickerGroup: "none", dataHub: hub, onFreshnessChange: vi.fn(), onNavigateSymbol: vi.fn(), ...extra };
}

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
});
afterEach(() => {
  host.remove();
  vi.restoreAllMocks();
});

const live = (table: string, notes: Record<string, string> = {}): Record<string, unknown> => ({ state: "live", reason: null, source: "brapi", personal_use: false, known_at_ms: Date.UTC(2026, 11, 10), refreshing: false, tables: ["profile", "dividends"], table, notes });

describe("registrations", () => {
  it("registers the eleven batch L codes", () => {
    const codes = WIDGET_REGISTRATIONS.flatMap((r) => r.codes).sort();
    expect(codes).toEqual(["CROWD", "FCOMP", "FFLOW", "FII", "FIIM", "FIIS", "FSCR", "FUND", "FUNDS", "ICOMP", "MEMB"]);
  });
});

describe("board panel", () => {
  it("FII reads the first table, then the other tables, keyed by the linked listing", async () => {
    const hub = hubOf((q) =>
      q.params["table"] === "dividends"
        ? encodeTable([utf8("pay_date", ["2026-12-14"]), f64("rate", [1.17])], meta(live("dividends")))
        : encodeTable([utf8("symbol", ["HGLG11"]), f64("dy_12m", [0.0873]), f64("p_nav", [1.02])], meta(live("profile", { property_count: "36" }))),
    );
    const m = mount(ctxOf(hub, "FII", { symbolDisplay: "HGLG11 B3" }));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "funds.fii", key: "HGLG11" });
    expect(hub.queries[0]?.params["table"]).toBeUndefined();
    expect(hub.queries[1]?.params["table"]).toBe("dividends");
    expect(text()).toContain("8.73%");
    expect(text()).toContain("Distributions (1)");
    expect(text()).toContain("Property count: 36");
    m.unmount();
  });

  it("states a missing key without drawing tables", async () => {
    const hub = hubOf(() => encodeTable([], meta({ state: "unavailable", reason: "MISSING_CREDENTIAL", refreshing: false, tables: [] })));
    const m = mount(ctxOf(hub, "FSCR"));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "funds.fscr", key: "FII" });
    expect(text()).toContain("needs a market data key");
    m.unmount();
  });

  it("quick switches forward their param", async () => {
    const hub = hubOf(() => encodeTable([utf8("group", ["Equity"]), f64("net", [-1e9])], meta({ ...live("groups"), tables: ["groups"] })));
    const m = mount(ctxOf(hub, "FFLOW"));
    await settle();
    const b3 = [...host.querySelectorAll("button")].find((b) => b.textContent === "3M");
    b3?.click();
    await settle();
    expect(hub.queries.at(-1)?.params["window"]).toBe("3");
    expect(text()).toContain("−1.0B");
    m.unmount();
  });
});

describe("helpers", () => {
  it("formats by column name", () => {
    expect(fmtOf("weight")).toBe("pct");
    expect(fmtOf("return_12m")).toBe("spct");
    expect(fmtOf("net")).toBe("smoney");
    expect(fmtOf("equity_end")).toBe("money");
    expect(fmtOf("holders")).toBe("int");
    expect(fmtValue(0.0123, "pct")).toBe("1.23%");
    expect(fmtValue(null, "num")).toBe("\u2014");
  });
  it("parses filters and keys", () => {
    expect(parseParams("dy_min=10 pvp_max=1, table=x bad")).toEqual({ dy_min: "10", pvp_max: "1" });
    expect(securityKey("XPML11 B3")).toBe("XPML11");
    expect(securityKey(undefined)).toBeNull();
    expect(noteLines({ notes: { available_dates: "a,b,c,d,e,f,g,h" } })[0]).toBe("Available dates: a, b, c, d, e, f … (8)");
  });
});
