// @vitest-environment jsdom
// Equities pack widgets (batch C): registrations, the security-scoped request, honest statements (no
// security, personal use off, not covered), the personal-use tag, and EQS filters and linking. Synthetic
// buffers only.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable } from "../../monitors/data/arrow";
import { STATUS_KEY } from "../data";
import { WIDGET_REGISTRATIONS } from "../index";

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

const mount = (ctx: WidgetMountContext, host: HTMLElement): { unmount(): void; setVisible(v: boolean): void } => {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes(ctx.commandCode));
  if (reg === undefined) throw new Error("no registration");
  return reg.mount(host, ctx);
};

const meta = (o: Record<string, unknown>): Record<string, string> => ({
  [STATUS_KEY]: JSON.stringify({ state: "live", reason: null, source: "yahoo", personal_use: true, known_at: "2026-12-09T12:00:00Z", refreshing: false, name: "Synth Inc", symbol: "SYNA", currency: "USD", ...o }),
});

const SEC = { canonicalFigi: "BBG000SYNTH1", symbolDisplay: "SYNA US" };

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

describe("registrations", () => {
  it("registers every batch-C and batch-H code with its catalog aliases", () => {
    const codes = WIDGET_REGISTRATIONS.flatMap((r) => r.codes);
    expect(codes).toEqual(["ANR", "EE", "EEG", "ERN", "DVD", "DIV", "HDS", "OWN", "SI", "EQS", "CF", "RA", "KPI", "STAT", "EM", "EVT", "GICS"]);
    expect(WIDGET_REGISTRATIONS.every((r) => r.freshnessMode === "eod")).toBe(true);
  });
});

describe("security panels", () => {
  it("say a security is needed and send nothing without one", async () => {
    const hub = hubOf(() => Promise.reject(new Error("unexpected")));
    const w = mount(ctxOf(hub, "ANR"), host);
    await settle();
    expect(host.textContent).toContain("Analyst recommendations needs a security.");
    expect(hub.queries).toHaveLength(0);
    w.unmount();
  });

  it("ANR asks for the linked listing and shows the targets with the personal-use tag", async () => {
    const hub = hubOf(() =>
      Promise.resolve(
        encodeTable(
          [
            { name: "kind", type: "utf8", values: ["target", "action"] },
            { name: "date", type: "utf8", values: [null, "2026-11-30"] },
            { name: "firm", type: "utf8", values: [null, "Synth Securities"] },
            { name: "price", type: "f64", values: [10, null] },
            { name: "target_mean", type: "f64", values: [12, null] },
            { name: "target_high", type: "f64", values: [null, null] },
            { name: "analysts", type: "u32", values: [5, null] },
          ],
          meta({}),
        ),
      ),
    );
    const ctx = ctxOf(hub, "ANR", SEC);
    const w = mount(ctx, host);
    await settle();
    expect(hub.queries[0]).toEqual({ dataset: "eq.analyst", key: "BBG000SYNTH1", params: { ticker: "SYNA", exchange: "US" } });
    expect(host.textContent).toContain("12.00");
    expect(host.textContent).toContain("+20.0%");
    expect(host.textContent).toContain("Synth Securities");
    expect(host.textContent).toContain("Personal use");
    expect(host.textContent).toContain("—");
    expect(ctx.onFreshnessChange).toHaveBeenCalledWith(expect.objectContaining({ sourceProvider: "personal use", updatedAtUtc: "2026-12-09T12:00:00.000Z" }));
    w.unmount();
    expect(host.childElementCount).toBe(0);
  });

  it("says personal-use sources are off", async () => {
    const hub = hubOf(() => Promise.resolve(encodeTable([{ name: "kind", type: "utf8", values: [] }], meta({ state: "unavailable", reason: "NO_SOURCE", personal_use: false, known_at: null }))));
    const w = mount(ctxOf(hub, "DVD", { canonicalFigi: "BBG000PETR4", symbolDisplay: "PETR4 B3" }), host);
    await settle();
    expect(hub.queries[0]?.params).toEqual({ ticker: "PETR4", exchange: "B3" });
    expect(host.textContent).toContain("Dividends needs personal-use sources.");
    expect(host.textContent).not.toContain("Personal use ·");
    w.unmount();
  });

  it("SI on B3 says it is not covered", async () => {
    const hub = hubOf(() => Promise.resolve(encodeTable([{ name: "shares_short", type: "f64", values: [] }], meta({ state: "unavailable", reason: "NOT_COVERED" }))));
    const w = mount(ctxOf(hub, "SI", { canonicalFigi: "BBG000PETR4", symbolDisplay: "PETR4 B3" }), host);
    await settle();
    expect(host.textContent).toContain("Short interest: not covered for PETR4 B3.");
    expect(host.textContent).toContain("US listings only");
    w.unmount();
  });

  it("ERN shows the next date and past surprises", async () => {
    const hub = hubOf(() =>
      Promise.resolve(
        encodeTable(
          [
            { name: "kind", type: "utf8", values: ["next", "report"] },
            { name: "date", type: "utf8", values: ["2027-01-28", null] },
            { name: "estimated", type: "bool", values: [false, null] },
            { name: "quarter_end", type: "utf8", values: [null, "2026-09-30"] },
            { name: "eps_actual", type: "f64", values: [null, 1.2] },
            { name: "eps_estimate", type: "f64", values: [null, 1.0] },
            { name: "surprise_pct", type: "f64", values: [null, 0.2] },
          ],
          meta({}),
        ),
      ),
    );
    const w = mount(ctxOf(hub, "ERN", SEC), host);
    await settle();
    expect(host.textContent).toContain("2027-01-28");
    expect(host.textContent).toContain("Confirmed");
    expect(host.textContent).toContain("+20.0%");
    w.unmount();
  });
});

describe("EQS", () => {
  const screen = (): ArrayBuffer =>
    encodeTable(
      [
        { name: "ticker", type: "utf8", values: ["SYNA", "SYNB"] },
        { name: "exchange", type: "utf8", values: ["US", "US"] },
        { name: "name", type: "utf8", values: ["Synth A", "Synth B"] },
        { name: "sector", type: "utf8", values: ["Finance", "Technology"] },
        { name: "last", type: "f64", values: [10, 20] },
        { name: "chg_pct", type: "f64", values: [1.5, -2] },
        { name: "mcap_usd", type: "f64", values: [3e9, 2e9] },
        { name: "pe", type: "f64", values: [null, 12] },
      ],
      meta({ source: "tradingview", total: 2, sectors: ["Finance", "Technology"] }),
    );

  it("queries the market scan, filters through params and links a selected row", async () => {
    const hub = hubOf(() => Promise.resolve(screen()));
    const resolveIdentity = vi.fn().mockResolvedValue({ figi: "BBG000SYNB1", symbolDisplay: "SYNB US", resolution: "deterministic_verified" });
    const ctx = ctxOf(hub, "EQS", { resolveIdentity });
    const w = mount(ctx, host);
    await settle();
    expect(hub.queries[0]).toEqual({ dataset: "eq.screen", key: "EQS.US", params: { sort: "mcap", desc: "1", limit: "300" } });
    expect(host.textContent).toContain("Synth A");
    expect(host.textContent).toContain("2 shown of 2 matches");

    const pe = host.querySelector<HTMLInputElement>('input[placeholder="P/E ≤"]') ?? host.querySelectorAll<HTMLInputElement>("input")[2];
    expect(pe).toBeDefined();
    if (pe !== undefined && pe !== null) {
      pe.value = "15";
      pe.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
      pe.dispatchEvent(new Event("change", { bubbles: true }));
      pe.dispatchEvent(new FocusEvent("blur"));
    }
    await settle();
    expect(hub.queries.some((q) => q.params["pe_max"] === "15")).toBe(true);

    const row = [...host.querySelectorAll<HTMLElement>(".ui-table__row, [role=row]")].find((r) => r.textContent?.includes("SYNB"));
    expect(row).toBeDefined();
    row?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    await settle();
    expect(resolveIdentity).toHaveBeenCalledWith({ symbol: "SYNB", exchange: "US", assetClass: "EQ" });
    expect(ctx.onNavigateSymbol).toHaveBeenCalledWith("BBG000SYNB1", "SYNB US");
    w.unmount();
  });

  it("opens on Brazil with the BR modifier and says when personal use is off", async () => {
    const hub = hubOf(() => Promise.resolve(encodeTable([{ name: "ticker", type: "utf8", values: [] }], meta({ state: "unavailable", reason: "NO_SOURCE", personal_use: false }))));
    const w = mount(ctxOf(hub, "EQS", { modifier: "BR", panelId: "p-eqs-br" }), host);
    await settle();
    expect(hub.queries[0]?.key).toBe("EQS.BR");
    expect(host.textContent).toContain("The equity screener needs personal-use sources.");
    w.unmount();
  });
});
