// @vitest-environment jsdom
// SPEC-0021 A3 widgets mounted through their registrations: DEMO fixtures behind the mock hub (badged
// "Demo data"), host answers labelled "Personal use", honest empty states (no source, host down), the
// C1 query shape (dataset, key, params, asOfUtc) and a clean unmount.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ArrowQueryRequest, DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable } from "../data/arrow";
import { STATUS_KEY } from "../data/datasets";
import { GLCO_CONTRACTS } from "../data/universes/glco";
import { GLCO_OFF_LEAD } from "../glco";
import { GRID_OFF_LEAD } from "../grid";
import { IMAP_HOST_LEAD, IMAP_OFF_LEAD } from "../heatmap";
import { WIDGET_REGISTRATIONS } from "../index";

type Serve = (request: ArrowQueryRequest & { kind: "dataset" }) => Promise<ArrayBuffer>;

interface Hub extends DataHubClient {
  readonly queries: (ArrowQueryRequest & { kind: "dataset" })[];
}

function hubOf(serve: Serve): Hub {
  const queries: Hub["queries"] = [];
  return {
    queries,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: () => Promise.reject(new Error("no")),
    queryArrowBatch: (request) => {
      if (request.kind !== "dataset") return Promise.reject(new Error("kind"));
      queries.push(request);
      return serve(request);
    },
  };
}

const mockHub = (): Hub => hubOf(() => Promise.resolve(new ArrayBuffer(0)));

interface Ctx extends WidgetMountContext {
  readonly freshness: ReturnType<typeof vi.fn>;
}

function ctxOf(hub: DataHubClient, code: string): Ctx {
  const freshness = vi.fn();
  return {
    freshness,
    panelId: "p1",
    commandCode: code,
    invokedCode: code,
    tickerGroup: "none",
    dataHub: hub,
    onFreshnessChange: (meta) => {
      freshness(meta);
    },
    onNavigateSymbol: vi.fn(),
  };
}

async function settle(): Promise<void> {
  for (let i = 0; i < 12; i++) await Promise.resolve();
  await new Promise((r) => setTimeout(r, 0));
  for (let i = 0; i < 12; i++) await Promise.resolve();
}

function mount(code: string, hub: DataHubClient): { ctx: Ctx; w: { unmount(): void; setVisible(v: boolean): void } } {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes(code));
  if (reg === undefined) throw new Error(`no registration for ${code}`);
  const ctx = ctxOf(hub, code);
  return { ctx, w: reg.mount(host, ctx) };
}

let host: HTMLElement;
let painted: string[];

beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
  painted = [];
  // A recording 2D context: the canvases paint text through fillText.
  const g = new Proxy(
    {},
    {
      get: (_t, prop) => {
        if (prop === "fillText") return (s: string) => painted.push(s);
        if (prop === "measureText") return (s: string) => ({ width: s.length * 6 });
        if (prop === "createLinearGradient") return () => ({ addColorStop: () => undefined });
        return () => undefined;
      },
      set: () => true,
    },
  );
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(g as never);
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, get: () => 800 });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 500 });
});

afterEach(() => {
  host.remove();
  vi.restoreAllMocks();
  delete (HTMLElement.prototype as { clientWidth?: number }).clientWidth;
  delete (HTMLElement.prototype as { clientHeight?: number }).clientHeight;
});

const text = (): string => host.textContent ?? "";

describe("GLCO", () => {
  it("serves the DEMO fixture behind the mock hub, grouped, badged Demo data", async () => {
    const hub = mockHub();
    const { ctx, w } = mount("CO", hub);
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "mkt.index_snapshot", key: "GLCO.DEFAULT", params: {} });
    expect(Number.isFinite(Date.parse(hub.queries[0]?.asOfUtc ?? ""))).toBe(true);
    for (const g of ["Energy", "Metals", "Agriculture", "Livestock"]) expect(text()).toContain(g);
    expect(text()).toContain("WTI crude");
    expect(text()).toContain("Demo data");
    expect(ctx.freshness).toHaveBeenCalledWith(expect.objectContaining({ code: "*", sourceProvider: "demo" }));
    w.unmount();
    expect(host.childElementCount).toBe(0);
  });

  it("labels personal-use rows and says so when no source is on", async () => {
    const ids = GLCO_CONTRACTS.map((c) => c.id);
    const personal = (on: boolean): ArrayBuffer =>
      encodeTable([
        { name: "instrument", type: "utf8", values: ids },
        { name: "source", type: "utf8", values: ids.map(() => (on ? "yahoo" : null)) },
        { name: "use_class", type: "utf8", values: ids.map(() => (on ? "personal_use" : "official")) },
        { name: "state", type: "utf8", values: ids.map(() => (on ? "live" : "unavailable")) },
        { name: "reason", type: "utf8", values: ids.map(() => (on ? null : "NO_SOURCE")) },
        { name: "last", type: "f64", values: ids.map(() => (on ? 70 : null)) },
        { name: "prev_close", type: "f64", values: ids.map(() => (on ? 69 : null)) },
        { name: "known_at_ns", type: "ts_ns", values: ids.map(() => (on ? Date.parse("2026-12-08T18:00:00Z") : null)) },
        { name: "refreshing", type: "bool", values: ids.map(() => false) },
      ]);
    const on = mount("GLCO", hubOf(() => Promise.resolve(personal(true))));
    await settle();
    expect(text()).toContain("Personal use · delayed *");
    expect(text()).not.toContain("Demo data");
    expect(on.ctx.freshness).toHaveBeenCalledWith(expect.objectContaining({ sourceProvider: "personal use" }));
    on.w.unmount();
    const off = mount("GLCO", hubOf(() => Promise.resolve(personal(false))));
    await settle();
    expect(text()).toContain(GLCO_OFF_LEAD);
    off.w.unmount();
  });
});

describe("MOST", () => {
  it("asks for the market and window and lists ranked DEMO movers", async () => {
    const hub = mockHub();
    const { w } = mount("MOV", hub);
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "mkt.movers", key: "MOST.DEFAULT", params: { market: "US", window: "1D", n: "20" } });
    expect(text()).toContain("Gainers");
    expect(text()).toContain("DEMO");
    expect(text()).toContain("Demo data");
    // Switching the window re-asks the host.
    const fiveDay = [...host.querySelectorAll<HTMLButtonElement>(".ui-seg__item")].find((b) => b.textContent === "5D");
    fiveDay?.click();
    await settle();
    expect(hub.queries.at(-1)?.params).toMatchObject({ window: "5D" });
    // FX has no source: an honest empty state.
    [...host.querySelectorAll<HTMLButtonElement>(".ui-seg__item")].find((b) => b.textContent === "FX")?.click();
    expect(text()).toContain("No source for FX movers yet.");
    w.unmount();
  });
});

describe("IMAP", () => {
  it("paints the DEMO treemap with sector frames and the index move", async () => {
    const hub = mockHub();
    const { w } = mount("HMAP", hub);
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "mkt.heatmap", key: "IDX.SP500" });
    expect(painted).toContain("TECHNOLOGY");
    expect(painted.some((s) => s.startsWith("DEMO"))).toBe(true);
    expect(text()).toMatch(/S&P 500 [+−]?\d/);
    w.unmount();
  });

  it("repaints on a theme change (sentinel:themechange) and stops after unmount", async () => {
    const { w } = mount("IMAP", mockHub());
    await settle();
    const before = painted.length;
    expect(before).toBeGreaterThan(0);
    document.dispatchEvent(new Event("sentinel:themechange"));
    await new Promise((r) => setTimeout(r, 40));
    expect(painted.length).toBeGreaterThan(before);
    w.unmount();
    const after = painted.length;
    document.dispatchEvent(new Event("sentinel:themechange"));
    await new Promise((r) => setTimeout(r, 40));
    expect(painted.length).toBe(after);
  });

  it("states personal use is needed, and the host-down case", async () => {
    const off = encodeTable([{ name: "instrument", type: "utf8", values: [] }], {
      [STATUS_KEY]: JSON.stringify({ state: "unavailable", reason: "NO_SOURCE", source: null, personal_use: false, known_at: null, delay_minutes: null, index: "SPX", refreshing: false, index_chg_pct: null }),
    });
    const a = mount("IMAP", hubOf(() => Promise.resolve(off)));
    await settle();
    expect(text()).toContain(IMAP_OFF_LEAD);
    a.w.unmount();
    const b = mount("IMAP", hubOf(() => Promise.reject({ kind: "host", detail: { code: "UPSTREAM" } })));
    await settle();
    expect(text()).toContain(IMAP_HOST_LEAD);
    b.w.unmount();
  });
});

describe("GRID", () => {
  it("asks for the universe ids and range and paints one cell per instrument", async () => {
    const hub = mockHub();
    const { w } = mount("GRID", hub);
    await settle();
    const q = hub.queries[0];
    expect(q).toMatchObject({ dataset: "mkt.grid_bars", key: "GRID.WEI", params: { range: "1D" } });
    expect(q?.params["ids"]?.split(",")).toHaveLength(21);
    expect(painted).toContain("SPX");
    expect(painted).toContain("NKY");
    expect(text()).toContain("Demo data");
    w.unmount();
  });

  it("states personal use is needed when every series has no source", async () => {
    const off = encodeTable([{ name: "instrument", type: "utf8", values: [] }], {
      [STATUS_KEY]: JSON.stringify({
        range: "1D",
        refreshing: false,
        series: [{ instrument: "idx:SPX", state: "unavailable", reason: "NO_SOURCE", source: null, personal_use: false, known_at: null, delay_minutes: null, interval: null, last: null, base_close: null, bars: 0 }],
      }),
    });
    const { w } = mount("GRID", hubOf(() => Promise.resolve(off)));
    await settle();
    expect(text()).toContain(GRID_OFF_LEAD);
    w.unmount();
  });
});
