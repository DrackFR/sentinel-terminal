// @vitest-environment jsdom
// QNT pack (batch X): registration, the dataset reads of the back-test and optimiser modes and their draws. Synthetic
// Arrow buffers shaped like `apps/desktop/src-tauri/src/commands/qnt.rs` (made-up numbers; no vendor payloads).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => {
  const mod = (await import("../../core/__tests__/helpers/fake-lwc")).fakeLightweightCharts();
  return { ...mod, createSeriesMarkers: () => ({ detach: () => undefined, setMarkers: () => undefined }) };
});

import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
import { WIDGET_REGISTRATIONS } from "../index";

interface Query {
  readonly dataset: string;
  readonly key: string;
  readonly params: Readonly<Record<string, string>>;
}

const FIGI = "BBG000TEST01";
const meta = (s: Record<string, unknown>): Record<string, string> => ({ "sentinel.status": JSON.stringify({ splits: [], ...s }) });

function hubOf(serve: (q: Query) => ArrayBuffer): DataHubClient & { queries: Query[] } {
  const queries: Query[] = [];
  return {
    queries,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: <T>() => Promise.resolve({ state: "fresh" } as T),
    queryArrowBatch: (request) => {
      if (request.kind !== "dataset") return Promise.reject(new Error("kind"));
      const q = { dataset: request.dataset, key: request.key, params: request.params };
      queries.push(q);
      return Promise.resolve(serve(q));
    },
  } as DataHubClient & { queries: Query[] };
}

const ctxOf = (hub: DataHubClient, extra: Partial<WidgetMountContext> = {}): WidgetMountContext => ({
  panelId: "p1",
  commandCode: "QNT",
  invokedCode: "QNT",
  tickerGroup: "none",
  dataHub: hub,
  onFreshnessChange: vi.fn(),
  onNavigateSymbol: vi.fn(),
  openFunction: vi.fn(),
  canonicalFigi: FIGI,
  symbolDisplay: "TEST4 B3",
  ...extra,
});

async function settle(): Promise<void> {
  for (let r = 0; r < 6; r++) {
    for (let i = 0; i < 20; i++) await Promise.resolve();
    await new Promise((res) => setTimeout(res, 0));
  }
}

let host: HTMLElement;
const text = (): string => host.textContent ?? "";
const mount = (ctx: WidgetMountContext) => WIDGET_REGISTRATIONS[0]!.mount(host, ctx);

beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(null);
});
afterEach(() => {
  host.remove();
  vi.restoreAllMocks();
});

const dates = ["2026-12-07", "2026-12-08", "2026-12-09"];
const f64 = (name: string, values: (number | null)[]): ColumnSpec => ({ name, type: "f64", values });
const utf8 = (name: string, values: (string | null)[]): ColumnSpec => ({ name, type: "utf8", values });

describe("QNT", () => {
  it("registers QNT", () => {
    expect(WIDGET_REGISTRATIONS.flatMap((r) => r.codes)).toEqual(["QNT"]);
  });

  it("back-tests the typed rules and lists the trades", async () => {
    const hub = hubOf((q) =>
      q.dataset === "qnt.equity"
        ? encodeTable(
            [utf8("date", dates), f64("close", [10, 11, 12]), f64("equity", [1, 1.05, 1.1]), f64("hold", [1, 1.1, 1.2]), f64("drawdown", [0, 0, -0.01])],
            meta({ trades: 4, win_rate: 0.5, stats: { strategy: { total: 0.1, sharpe: 1.2 }, hold: { total: 0.2 } }, caveats: ["In-sample results overfit."] }),
          )
        : encodeTable([utf8("side", ["LONG"]), utf8("entry", ["2026-12-07"]), f64("ret", [0.05]), utf8("reason", ["signal"])], meta({})),
    );
    const p = mount(ctxOf(hub, { modifier: "rsi:14,30,70" }));
    await settle();
    const q = hub.queries.find((x) => x.dataset === "qnt.equity");
    expect(q?.key).toBe(FIGI);
    expect(q?.params["rules"]).toBe("rsi:14,30,70");
    expect(q?.params["side"]).toBe("LONG");
    expect(hub.queries.some((x) => x.dataset === "qnt.trades")).toBe(true);
    expect(text()).toContain("4 / 50%");
    expect(text()).toContain("Sharpe 1.20");
    expect(text()).toContain("overfit");
    p.unmount();
  });

  it("optimises over a grid with an out-of-sample column", async () => {
    const hub = hubOf((q) =>
      q.dataset === "qnt.opt"
        ? encodeTable([utf8("rule", ["sma_cross:20,100"]), f64("is_obj", [1.1]), f64("oos_obj", [0.4]), f64("total", [0.3])], meta({ trials: 1, asked: 2, split_date: "2024-01-02" }))
        : encodeTable([utf8("date", dates), f64("equity", [1, 1, 1])], meta({})),
    );
    const p = mount(ctxOf(hub));
    await settle();
    const tab = Array.from(host.querySelectorAll("button")).find((b) => b.textContent === "Optimise");
    tab?.click();
    await settle();
    const q = hub.queries.find((x) => x.dataset === "qnt.opt");
    expect(q?.params["objective"]).toBe("sharpe");
    expect(q?.params["split"]).toBe("70");
    expect(q?.params["grid"]).toContain("fast=");
    expect(text()).toContain("1 of 2 grid points");
    expect(text()).toContain("OOS Sharpe");
    p.unmount();
  });
});
