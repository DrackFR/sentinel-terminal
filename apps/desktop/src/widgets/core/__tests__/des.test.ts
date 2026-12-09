// @vitest-environment jsdom
// DES widget (SPEC-0008 §4.3, §7 "DES (vitest + jsdom, DEMO hub)"): regions, Snapshot rows,
// badge, See more, C3 chips, BYOK "—", GBp Market Cap, demo labelling, lifecycle and leaks.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());

import { CHART_COLOR_RE, lwc } from "./helpers/fake-lwc";
import type { ArrowQueryRequest, DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { registerPanelHost } from "../../../ui";
import type { ExportFormat, ExportResult, PanelHost } from "../../../ui";
import { encodeRows } from "../data/arrow";
import { DATASET_PROFILE, DATASET_SCHEMAS } from "../data/datasets";
import { ADJUSTMENT_UNAVAILABLE_LEAD, ADJUSTMENT_UNAVAILABLE_REST } from "../chart/widget";
import { PROFILE_UNAVAILABLE_TIP, SNAPSHOT_UNAVAILABLE_TIP } from "../des/derive";
import { DEMO_SECURITIES, demoSecurityBySymbol } from "../data/demo-securities";
import type { DemoSecurity } from "../data/demo-securities";
import { DEMO_TICK_MS } from "../data/demo-hub";
import { demoProfileRow } from "../data/fixtures";
import {
  DES_REGIONS,
  FIGI_FROM_PANEL,
  KEY_FUNCTIONS,
  LINKED_FUNCTIONS_TOOLTIP,
  NO_PARENT_BADGE,
  NO_SECURITY_LEAD,
  NO_SECURITY_REST,
  QUOTE_SILENCE_MS,
  SNAPSHOT_GROUPS,
  mountDes,
} from "../des";
import type { DesHandle } from "../des";

const BYOK = "Requires EODHD Fundamentals (BYOK)";

function sec(symbol: string): DemoSecurity {
  const s = demoSecurityBySymbol(symbol);
  if (s === undefined) throw new Error(`demo security ${symbol} missing`);
  return s;
}
const NVDA = sec("NVDA");
const SHEL = sec("SHEL");

// ------------------------------------------------------------------------------------------ fakes

const TOKENS: Record<string, string> = {
  bg: "#000000",
  surface: "#0a0a0b",
  line: "rgba(237, 237, 238, 0.12)",
  text: "#ededee",
  "text-muted": "rgba(237, 237, 238, 0.62)",
  accent: "#78aaff",
  up: "#4cc38a",
  down: "#e5484d",
  "up-fill": "rgba(76, 195, 138, 0.16)",
  "down-fill": "rgba(229, 72, 77, 0.16)",
  "series-1": "#78aaff",
  "series-2": "#ededee",
  "series-3": "#e3c07b",
  "series-4": "#7fd1b9",
  "series-5": "#e58fa0",
  "series-6": "#b59cff",
  "series-7": "#f0a36b",
  "series-8": "#93a7bb",
};

function setTokens(): void {
  for (const [k, v] of Object.entries(TOKENS)) document.documentElement.style.setProperty(`--${k}`, v);
  document.documentElement.style.setProperty("--font-ui", "Inter, sans-serif");
  document.documentElement.style.setProperty("--fs-micro", "10px");
}

interface FakeHub {
  readonly hub: DataHubClient;
  readonly queries: ArrowQueryRequest[];
  active(): number;
  subscribed(): number;
}

interface HubOptions {
  /** Datasets that reject with a plain error (dataset error state). */
  readonly fail?: readonly string[];
  /** C2: reject '1m' with the interval rejection (A3.5). */
  readonly rejectIntraday?: boolean;
  /** Real (non-empty) buffers served for a dataset. */
  readonly serve?: Readonly<Record<string, ArrayBuffer>>;
  /** Custom query handler for perf ("cached fixtures"). */
  readonly query?: (r: ArrowQueryRequest) => ArrayBuffer;
  /** Reject every non-Raw OHLCV mode with `{ kind: 'adjustment_unavailable' }` (the main-branch hub). */
  readonly rejectAdjusted?: boolean;
  /** The quote subscription rejects with a plain error (no live price). */
  readonly noQuotes?: boolean;
}

/** The mock DataHub: zero-length query results and "mock" quote frames, so the DEMO adapter serves. */
function mockHub(o: HubOptions = {}): FakeHub {
  const queries: ArrowQueryRequest[] = [];
  let active = 0;
  let subscribed = 0;
  const hub: DataHubClient = {
    async subscribeTopic(_topic, cb) {
      if (o.noQuotes === true) throw new Error("quote feed down");
      active++;
      subscribed++;
      queueMicrotask(() => cb(new ArrayBuffer(0), { code: "A", sourceProvider: "mock", updatedAtUtc: "2026-12-07T15:45:01Z" }));
      return async () => {
        active--;
      };
    },
    async queryArrowBatch(r) {
      queries.push(r);
      if (o.query !== undefined) return o.query(r);
      if (r.kind === "dataset" && o.fail?.includes(r.dataset) === true) throw new Error("storage failure");
      if (r.kind === "dataset" && o.serve?.[r.dataset] !== undefined) return o.serve[r.dataset] as ArrayBuffer;
      if (r.kind === "ohlcv" && r.mode !== "Raw" && o.rejectAdjusted === true) throw { kind: "adjustment_unavailable", detail: { mode: r.mode } };
      if (r.kind === "ohlcv" && r.interval === "1m" && o.rejectIntraday === true) {
        throw { kind: "not_ready", detail: { component: "fetch_ohlcv_arrow.interval" } };
      }
      return new ArrayBuffer(0);
    },
    async executeControlCommand<T>(): Promise<T> {
      throw new Error("not supported");
    },
  };
  return { hub, queries, active: () => active, subscribed: () => subscribed };
}

interface FakeHost {
  readonly host: PanelHost;
  readonly setDemoData: ReturnType<typeof vi.fn>;
  readonly setExportHandler: ReturnType<typeof vi.fn>;
  readonly setHelp: ReturnType<typeof vi.fn>;
  readonly setBusy: ReturnType<typeof vi.fn>;
  exportHandler(): ((f: ExportFormat) => Promise<ExportResult>) | undefined;
}

function fakeHost(container: HTMLElement): FakeHost {
  let handler: ((f: ExportFormat) => Promise<ExportResult>) | undefined;
  const setExportHandler = vi.fn((h: ((f: ExportFormat) => Promise<ExportResult>) | undefined) => {
    handler = h;
  });
  const setDemoData = vi.fn();
  const setHelp = vi.fn();
  const setBusy = vi.fn();
  const host: PanelHost = {
    panelId: "p1",
    initialFunctionTab: undefined,
    setFunctionTabs: vi.fn(),
    setActiveFunctionTab: vi.fn(),
    clearFunctionTabs: vi.fn(),
    setExportHandler,
    setSettingsRenderer: vi.fn(),
    setHelp,
    setTitleSuffix: vi.fn(),
    setDemoData,
    setBusy,
    setRefreshHandler: vi.fn(),
  };
  registerPanelHost(container, host);
  return { host, setDemoData, setExportHandler, setHelp, setBusy, exportHandler: () => handler };
}

function makeCtx(hub: DataHubClient, over: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return {
    panelId: "p1",
    commandCode: "DES",
    invokedCode: "DES",
    tickerGroup: "None",
    dataHub: hub,
    onFreshnessChange: vi.fn(),
    onNavigateSymbol: vi.fn(),
    canonicalFigi: NVDA.figi,
    symbolDisplay: NVDA.symbol,
    ...over,
  };
}

// rAF queue under test control.
let rafQueue = new Map<number, FrameRequestCallback>();
let rafCalls = 0;
let rafId = 0;
function runFrames(): void {
  const cbs = [...rafQueue.values()];
  rafQueue.clear();
  for (const cb of cbs) cb(performance.now());
}

let container: HTMLElement;
const handles: DesHandle[] = [];

function mount(ctx: WidgetMountContext, target: HTMLElement = container): DesHandle {
  const handle = mountDes(target, ctx);
  handles.push(handle);
  return handle;
}

const tick = (): Promise<void> => new Promise((r) => setTimeout(r, 0));

async function settle(handle: DesHandle): Promise<void> {
  await handle.ready;
  await tick();
  runFrames();
}

function freeze(on: boolean): void {
  window.history.replaceState(null, "", on ? "/?freeze=1" : "/");
}

beforeEach(() => {
  setTokens();
  freeze(true);
  lwc.reset();
  rafQueue = new Map();
  rafCalls = 0;
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    rafCalls++;
    rafId++;
    rafQueue.set(rafId, cb);
    return rafId;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => {
    rafQueue.delete(id);
  });
  container = document.createElement("div");
  document.body.append(container);
});

afterEach(() => {
  for (const h of handles.splice(0)) h.unmount();
  container.remove();
  vi.unstubAllGlobals();
  vi.useRealTimers();
  vi.restoreAllMocks();
  freeze(false);
});

// ------------------------------------------------------------------------------------------ helpers

const q = <T extends Element = HTMLElement>(sel: string, root: ParentNode = container): T => {
  const el = root.querySelector<T>(sel);
  if (el === null) throw new Error(`missing ${sel}`);
  return el;
};

function railValue(rowId: string): HTMLElement {
  return q(`[data-region="rail"] [data-row="${rowId}"]`);
}

function statsValue(label: string): HTMLElement {
  const keys = [...container.querySelectorAll<HTMLElement>('[data-region="stats"] .ui-kv__key')];
  const dt = keys.find((k) => k.textContent === label);
  const dd = dt?.nextElementSibling;
  const v = dd?.querySelector<HTMLElement>(".des-v");
  if (v === undefined || v === null) throw new Error(`stats row ${label} missing`);
  return v;
}

function key(k: string, init: KeyboardEventInit = {}): KeyboardEvent {
  const ev = new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...init });
  container.dispatchEvent(ev);
  return ev;
}

// ------------------------------------------------------------------------------------------ tests

describe("DES regions and Snapshot rail (§4.3)", () => {
  it("renders every region in the exact order of DES_REGIONS", async () => {
    const { hub } = mockHub();
    const h = mount(makeCtx(hub));
    await settle(h);
    const ids = [...container.querySelectorAll<HTMLElement>("[data-region]")].map((e) => e.dataset["region"]);
    expect(ids).toEqual(DES_REGIONS.map((r) => r.id));
    expect(DES_REGIONS.map((r) => r.label)).toEqual([
      "Quote strip",
      "Identity block",
      "Description",
      "Price chart card",
      "Stats card",
      "EPS estimates",
      "Analyst ratings",
      "Snapshot rail",
    ]);
    const titles = [...container.querySelectorAll(".des-card__title")].map((e) => e.textContent);
    expect(titles).toEqual(["PRICE CHART", "STATS", "EPS ESTIMATES", "ANALYST RATINGS"]);
    expect(q(".des-rail__title").textContent).toBe("SNAPSHOT");
    // Card contents: segmented ranges, stats rows, EPS rows, ratings columns.
    expect([...container.querySelectorAll('[data-region="price"] .ui-seg__item')].map((e) => e.textContent)).toEqual(["1 Year", "Intraday"]);
    expect([...container.querySelectorAll('[data-region="stats"] .ui-kv__key')].map((e) => e.textContent)).toEqual(["Price", "Shares Out", "Market Cap"]);
    expect([...container.querySelectorAll('[data-region="eps"] .ui-table__row')].map((r) => r.firstElementChild?.textContent)).toEqual(["Date", "EPS"]);
    expect([...container.querySelectorAll('[data-region="eps"] .ui-table__th')].map((e) => e.textContent)).toEqual(["", "Q4", "FY27", "FY28"]);
    expect(q('[data-region="eps"] .des-card__note').textContent).toBe("(FY ends January)");
    expect([...container.querySelectorAll('[data-region="ratings"] .ui-table__th')].map((e) => e.textContent)).toEqual(["Firm", "Analyst", "Rating", "Target", "Date"]);
    expect(container.querySelectorAll('[data-region="ratings"] .ui-table__row')).toHaveLength(5);
    expect(q('[data-region="ratings"] .des-showall').textContent).toBe("Show all");
    expect(q('[data-region="identity"] .des-id__name').textContent).toBe("NVIDIA Corp.");
    expect(q('[data-region="identity"] .ui-chip--code').textContent).toBe("EQ");
    expect(q('[data-region="identity"] .des-id__ceo').textContent).toBe("CEO: CEO name withheld in demo");
    expect(q('[data-region="strip"] .des-strip__sym').textContent).toBe("NVDA");
    expect(q('[data-region="strip"] .des-strip__exch').textContent).toBe("XNAS");
  });

  it("renders every Snapshot group title and row label in the exact spec order", async () => {
    const { hub } = mockHub();
    const h = mount(makeCtx(hub));
    await settle(h);
    // The constants themselves are the §4.3 text.
    expect(SNAPSHOT_GROUPS.map((g) => [g.title, g.rows.map((r) => r.label)])).toEqual([
      ["Market info", ["Exchange", "Currency", "Float"]],
      ["Company stats", ["Employees", "Insiders", "Institutions"]],
      ["Valuation ratios", ["P/Sales", "P/Book", "EV/EBITDA", "EV/R", "EV", "Trl P/E", "Fwd P/E"]],
      ["Dividend & yield", ["Trl Yld", "Fwd Yld", "5Y Avg Yld", "Payout R", "Ex Div Date", "Div Date"]],
      ["Risk & sentiment", ["Beta", "Short", "Short R"]],
      ["Identifiers", ["FIGI", "ISIN", "LEI", "CIK/CNPJ", "OpenData ID", "MIC"]],
    ]);
    const groups = [...container.querySelectorAll<HTMLElement>('[data-region="rail"] .des-grp')];
    expect(groups.map((g) => g.querySelector(".ui-kv__title")?.textContent)).toEqual(SNAPSHOT_GROUPS.map((g) => g.title));
    const labels = [...container.querySelectorAll('[data-region="rail"] .ui-kv__key')].map((e) => e.textContent);
    expect(labels).toEqual(SNAPSHOT_GROUPS.flatMap((g) => g.rows.map((r) => r.label)));
  });

  it("collapses Identifiers by default and shows the non-independence badge when no parent is reported", async () => {
    const noParent = DEMO_SECURITIES.find((s) => !s.leiParentReported);
    const withParent = DEMO_SECURITIES.find((s) => s.leiParentReported);
    if (noParent === undefined || withParent === undefined) throw new Error("fixture needs both LEI cases");
    const { hub } = mockHub();
    const h = mount(makeCtx(hub, { canonicalFigi: noParent.figi, symbolDisplay: noParent.symbol }));
    await settle(h);
    const ids = q('[data-group="identifiers"]');
    const body = q(".des-grp__b", ids);
    expect(body.hidden).toBe(true);
    const badge = q(".des-badge", ids);
    expect(badge.textContent).toBe(NO_PARENT_BADGE);
    expect(badge.hidden).toBe(false);
    q<HTMLButtonElement>(".des-grp__toggle", ids).click();
    expect(body.hidden).toBe(false);
    expect(q(".des-grp__toggle", ids).getAttribute("aria-expanded")).toBe("true");
    expect(railValue("lei").textContent).toMatch(/^9DEM00/);
    expect(railValue("figi").textContent).toBe(noParent.figi);
    h.unmount();

    const other = document.createElement("div");
    document.body.append(other);
    const h2 = mount(makeCtx(mockHub().hub, { canonicalFigi: withParent.figi, symbolDisplay: withParent.symbol }), other);
    await settle(h2);
    expect(q(".des-badge", other).hidden).toBe(true);
    h2.unmount();
    other.remove();
  });

  it("toggles See more / See less by click and by the S key", async () => {
    const { hub } = mockHub();
    const h = mount(makeCtx(hub));
    await settle(h);
    const desc = q('[data-region="description"]');
    const toggle = q<HTMLButtonElement>(".des-desc__toggle", desc);
    expect(toggle.textContent).toBe("See more");
    expect(desc.classList.contains("is-expanded")).toBe(false);
    toggle.click();
    expect(desc.classList.contains("is-expanded")).toBe(true);
    expect(q(".des-desc__toggle", desc).textContent).toBe("See less");
    const ev = key("s");
    expect(ev.defaultPrevented).toBe(true);
    expect(desc.classList.contains("is-expanded")).toBe(false);
    expect(q(".des-desc__toggle", desc).textContent).toBe("See more");
  });

  it("missing BYOK values render — with the snapshot row's source as provenance tooltip", async () => {
    const { hub } = mockHub();
    const h = mount(makeCtx(hub));
    await settle(h);
    for (const id of ["float", "insiders", "institutions", "short", "short_r"]) {
      const v = railValue(id);
      expect(v.textContent, id).toBe("—");
      expect(v.dataset["provenance"], id).toBe(BYOK);
      expect(v.classList.contains("is-missing")).toBe(true);
    }
    const fwd = railValue("fwd_pe");
    expect(fwd.textContent).toBe("—");
    expect(fwd.dataset["provenance"]).toContain(BYOK);
    // Present values carry formula / source / known_at.
    const beta = railValue("beta");
    expect(beta.textContent).toMatch(/^\d+\.\d\d$/);
    expect(beta.dataset["provenance"]).toContain("formula");
    expect(beta.dataset["provenance"]).toContain("known at 2026-11-20T21:00:00Z");
    expect(railValue("p_sales").dataset["provenance"]).toContain("P/Sales = Market Cap ÷ Revenue TTM");
    expect(railValue("employees").textContent).toBe("36,000");
    expect(railValue("currency").textContent).toBe("USD");
    expect(railValue("exchange").textContent).toBe("XNAS");
  });
});

describe("DES minor currency units (§4.3, §4.4.1, §7 Chart core)", () => {
  it("shows Market Cap 23,450,000 GBP for the GBp fixture (displayed 23.45M GBP) with the exact value and the conversion in its tooltip", async () => {
    const { hub } = mockHub();
    const h = mount(makeCtx(hub, { canonicalFigi: SHEL.figi, symbolDisplay: SHEL.symbol }));
    await settle(h);
    const mcap = statsValue("Market Cap");
    expect(mcap.textContent).toBe("23.45M GBP");
    expect(mcap.dataset["provenance"]).toContain("Market Cap 23,450,000 GBP");
    expect(mcap.dataset["provenance"]).toContain("Price 2,345 GBp = 23.45 GBP");
    expect(statsValue("Price").textContent).toBe("2,345.00 GBp");
    expect(statsValue("Shares Out").textContent).toBe("1.0M");
    expect(railValue("currency").textContent).toBe("GBp");
    expect(railValue("ev").textContent).toMatch(/ GBP$/);
    expect(railValue("trl_yld").dataset["provenance"]).toContain("Price 2,345 GBp = 23.45 GBP");
  });

  it("renders the price-mixed rows — with 'Quote currency unknown' when the profile has no currency", async () => {
    const row = { ...demoProfileRow(NVDA.figi), currency: null };
    const serve = { [DATASET_PROFILE]: encodeRows(DATASET_SCHEMAS[DATASET_PROFILE], [row]) };
    const h = mount(makeCtx(mockHub({ serve }).hub));
    await settle(h);
    for (const id of ["ev", "p_sales", "p_book", "ev_ebitda", "ev_r", "trl_pe", "fwd_pe", "trl_yld", "fwd_yld"]) {
      expect(railValue(id).textContent, id).toBe("—");
      expect(railValue(id).dataset["provenance"], id).toBe("Quote currency unknown");
    }
    expect(statsValue("Market Cap").dataset["provenance"]).toBe("Quote currency unknown");
  });
});

describe("DES shortcuts and keyboard (C3)", () => {
  const CHIPS = ["G", "N", "NASK", "FA", "EM", "ANR"];

  it("chips, Show all and G N A F E call C3 with the code and the security target", async () => {
    const openFunction = vi.fn();
    const { hub } = mockHub();
    const h = mount(makeCtx(hub, { openFunction }));
    await settle(h);
    const target = { figi: NVDA.figi, symbolDisplay: NVDA.symbol };
    for (const code of CHIPS) {
      const chip = q(`.des-go[data-code="${code}"]`);
      expect(chip.textContent).toBe(`${code} ›`);
      chip.click();
      expect(openFunction).toHaveBeenLastCalledWith(code, target);
    }
    q<HTMLButtonElement>('.des-showall [data-code="ANR"]').click();
    expect(openFunction).toHaveBeenLastCalledWith("ANR", target);
    openFunction.mockClear();
    for (const [k, code] of Object.entries(KEY_FUNCTIONS)) {
      const ev = key(k.toLowerCase());
      expect(ev.defaultPrevented, k).toBe(true);
      expect(openFunction).toHaveBeenLastCalledWith(code, target);
    }
    expect(openFunction).toHaveBeenCalledTimes(5);
  });

  it("without C3 the chips render disabled with the tooltip and the letter keys propagate", async () => {
    const { hub } = mockHub();
    const h = mount(makeCtx(hub));
    await settle(h);
    for (const code of CHIPS) {
      const chip = q(`.des-go[data-code="${code}"]`);
      expect(chip.classList.contains("is-disabled")).toBe(true);
      expect(chip.getAttribute("aria-disabled")).toBe("true");
      expect(chip.dataset["tip"]).toBe(LINKED_FUNCTIONS_TOOLTIP);
    }
    const showAll = q('.des-showall [data-code="ANR"]');
    expect(showAll.getAttribute("aria-disabled")).toBe("true");
    expect(showAll.dataset["tip"]).toBe(LINKED_FUNCTIONS_TOOLTIP);
    for (const k of ["g", "n", "a", "f", "e"]) expect(key(k).defaultPrevented, k).toBe(false);
  });

  it("consumes only S and ↑/↓; shell keys and inputs propagate", async () => {
    const openFunction = vi.fn();
    const { hub } = mockHub();
    const h = mount(makeCtx(hub, { openFunction }));
    await settle(h);
    const outer = vi.fn();
    document.addEventListener("keydown", outer);
    try {
      expect(key("ArrowDown").defaultPrevented).toBe(true);
      expect(key("ArrowUp").defaultPrevented).toBe(true);
      expect(outer).not.toHaveBeenCalled();
      const passes: [string, KeyboardEventInit][] = [
        ["k", { ctrlKey: true }],
        ["`", {}],
        ["§", {}],
        ["F1", {}],
        ["Tab", {}],
        ["ArrowUp", { shiftKey: true }],
        ["ArrowLeft", { altKey: true }],
        ["ArrowUp", { ctrlKey: true, altKey: true }],
        ["t", { ctrlKey: true }],
        ["w", { ctrlKey: true }],
        ["s", { ctrlKey: true }],
        ["g", { altKey: true }],
        ["Escape", {}],
        ["z", { ctrlKey: true }],
        ["x", {}],
      ];
      for (const [k, init] of passes) expect(key(k, init).defaultPrevented, `${k} ${JSON.stringify(init)}`).toBe(false);
      expect(outer).toHaveBeenCalledTimes(passes.length);
      // Keys typed in a text field belong to the field.
      const input = document.createElement("input");
      q('[data-region="identity"]').append(input);
      const ev = new KeyboardEvent("keydown", { key: "g", bubbles: true, cancelable: true });
      input.dispatchEvent(ev);
      expect(ev.defaultPrevented).toBe(false);
      expect(openFunction).not.toHaveBeenCalled();
    } finally {
      document.removeEventListener("keydown", outer);
    }
  });

  it("opens the website through C5 (https only), else shows copyable text", async () => {
    const openExternalUrl = vi.fn();
    const h = mount(makeCtx(mockHub().hub, { openExternalUrl }));
    await settle(h);
    const link = q<HTMLButtonElement>("button.des-id__web");
    expect(link.textContent).toBe("example.com/demo/nvda");
    link.click();
    expect(openExternalUrl).toHaveBeenCalledWith("https://example.com/demo/nvda");
    h.unmount();
    const other = document.createElement("div");
    document.body.append(other);
    const h2 = mount(makeCtx(mockHub().hub), other);
    await settle(h2);
    const copy = q(".des-id__web.is-copy", other);
    expect(copy.tagName).toBe("SPAN");
    expect(copy.textContent).toBe("https://example.com/demo/nvda");
    h2.unmount();
    other.remove();
  });
});

describe("DES layout", () => {
  it("moves the rail below the main column under 760 px (ResizeObserver) and disconnects on unmount", async () => {
    const observers: { cb: ResizeObserverCallback; disconnected: boolean }[] = [];
    class FakeResizeObserver {
      private readonly rec: { cb: ResizeObserverCallback; disconnected: boolean };
      constructor(cb: ResizeObserverCallback) {
        this.rec = { cb, disconnected: false };
        observers.push(this.rec);
      }
      observe(): void {}
      unobserve(): void {}
      disconnect(): void {
        this.rec.disconnected = true;
      }
    }
    vi.stubGlobal("ResizeObserver", FakeResizeObserver);
    const h = mount(makeCtx(mockHub().hub));
    await settle(h);
    const root = q(".des");
    const rec = observers[0];
    if (rec === undefined) throw new Error("no ResizeObserver");
    const fire = (width: number): void => rec.cb([{ contentRect: { width } } as unknown as ResizeObserverEntry], {} as ResizeObserver);
    fire(700);
    expect(root.classList.contains("is-narrow")).toBe(true);
    fire(1200);
    expect(root.classList.contains("is-narrow")).toBe(false);
    expect(q(".des-rail").parentElement).toBe(root);
    h.unmount();
    expect(rec.disconnected).toBe(true);
  });
});

describe("DES states, demo labelling and panel host", () => {
  it("no security -> EmptyState statement", () => {
    const h = mount(makeCtx(mockHub().hub, { canonicalFigi: undefined as unknown as string }));
    void h;
    const st = q(".ui-empty .ui-statement");
    expect(q(".ui-statement__lead", st).textContent).toBe(NO_SECURITY_LEAD);
    expect(st.textContent).toBe(`${NO_SECURITY_LEAD} ${NO_SECURITY_REST}`);
    expect(lwc.charts).toHaveLength(0);
  });

  it("demo-served inputs call setDemoData(true) on a host and report demo freshness", async () => {
    const host = fakeHost(container);
    const onFreshnessChange = vi.fn();
    const h = mount(makeCtx(mockHub().hub, { onFreshnessChange }));
    await settle(h);
    expect(host.setDemoData).toHaveBeenCalledWith(true);
    expect(container.querySelector(".ui-demo-badge")).toBeNull();
    const last = onFreshnessChange.mock.calls.at(-1)?.[0] as { code: string; sourceProvider: string };
    expect(last.code).toBe("*");
    expect(last.sourceProvider).toBe("demo");
    expect(host.setHelp).toHaveBeenCalled();
    expect(host.setExportHandler).toHaveBeenCalledWith(expect.any(Function), ["csv", "png"]);
  });

  it("renders the kit DemoBadge in the body without a host", async () => {
    const h = mount(makeCtx(mockHub().hub));
    await settle(h);
    expect(q(".des .ui-demo-badge").textContent).toBe("Demo data");
  });

  it("exports the Snapshot rail as label,value CSV and the price card as PNG", async () => {
    const host = fakeHost(container);
    const h = mount(makeCtx(mockHub().hub));
    await settle(h);
    const handler = host.exportHandler();
    if (handler === undefined) throw new Error("no export handler");
    const csv = await handler("csv");
    expect(csv.mime).toBe("text/csv");
    const lines = String(csv.data).trimEnd().split("\n");
    expect(lines[0]).toBe("label,value");
    expect(lines.slice(1).map((l) => l.split(",")[0])).toEqual(SNAPSHOT_GROUPS.flatMap((g) => g.rows.map((r) => r.label)));
    expect(lines).toContain("Float,");
    expect(lines).toContain("Currency,USD");
    const png = await handler("png");
    expect(png.mime).toBe("image/png");
    expect(png.data).toBeInstanceOf(Blob);
    expect((png.data as Blob).size).toBeGreaterThan(0);
  });

  it("a dataset error shows a card-level statement, never a blank panel", async () => {
    const h = mount(makeCtx(mockHub({ fail: ["est.eps", "est.ratings", "ref.snapshot"] }).hub));
    await settle(h);
    expect(q('[data-region="eps"] .ui-statement__lead').textContent).toBe("Estimates unavailable.");
    expect(q('[data-region="ratings"] .ui-statement__lead').textContent).toBe("Analyst ratings unavailable.");
    expect(q('[data-region="rail"] .ui-statement__lead').textContent).toBe("Snapshot unavailable.");
    expect(q('[data-region="identity"] .des-id__name').textContent).toBe("NVIDIA Corp.");
  });

  it("a non-equity asset class collapses the equity-only cards with a statement", async () => {
    const row = { ...demoProfileRow(NVDA.figi), asset_class: "ETF" };
    const serve = { [DATASET_PROFILE]: encodeRows(DATASET_SCHEMAS[DATASET_PROFILE], [row]) };
    const h = mount(makeCtx(mockHub({ serve }).hub));
    await settle(h);
    expect(q('[data-region="eps"]').hidden).toBe(true);
    expect(q('[data-region="ratings"]').hidden).toBe(true);
    expect(q('[data-group="company"]').hidden).toBe(true);
    expect(q(".des__equity").hidden).toBe(false);
    expect(q(".des__equity .ui-statement__lead").textContent).toBe("Equity-only data hidden.");
    expect(q('[data-region="stats"]').hidden).toBe(false);
  });

  it("analyst ratings: 5 most recent, Target '$prev → $new' with a token fill class when raised or cut", async () => {
    const h = mount(makeCtx(mockHub().hub));
    await settle(h);
    const targets = [...container.querySelectorAll<HTMLElement>('[data-region="ratings"] .des-tgt')];
    expect(targets).toHaveLength(5);
    for (const t of targets) {
      expect(t.textContent).toMatch(/^\$[\d,]+(\.\d\d)? → \$[\d,]+(\.\d\d)?$/);
      const [prev, next] = (t.textContent ?? "").split(" → ").map((s) => Number(s.replace(/[$,]/g, "")));
      if (prev === undefined || next === undefined) throw new Error("bad target");
      expect(t.classList.contains("is-up")).toBe(next > prev);
      expect(t.classList.contains("is-down")).toBe(next < prev);
    }
    const dates = [...container.querySelectorAll('[data-region="ratings"] .ui-table__row')].map((r) => r.lastElementChild?.textContent ?? "");
    for (const d of dates) expect(d).toMatch(/^\d\d\/\d\d\/\d\d \d\d:\d\d$/);
  });
});

describe("DES price chart card (Lightweight Charts, §4.4.5)", () => {
  it("draws candles + a volume pane with token colours, dotted last-price line and tags, no attribution logo", async () => {
    const h = mount(makeCtx(mockHub().hub));
    await settle(h);
    expect(lwc.liveCharts()).toHaveLength(1);
    const chart = lwc.liveCharts()[0];
    if (chart === undefined) throw new Error("no chart");
    expect((chart.opts["layout"] as Record<string, unknown>)["attributionLogo"]).toBe(false);
    expect((chart.opts["timeScale"] as Record<string, unknown>)["lockVisibleTimeRangeOnResize"]).toBe(true);
    const [candles, volume] = chart.series;
    expect(candles?.type).toBe("Candlestick");
    expect(candles?.paneIndex).toBe(0);
    expect(volume?.type).toBe("Histogram");
    expect(volume?.paneIndex).toBe(1);
    expect(candles?.opts["priceLineStyle"]).toBe(1); // Dotted
    expect(candles?.opts["lastValueVisible"]).toBe(true);
    expect(candles?.opts["priceLineVisible"]).toBe(true);
    expect(volume?.opts["lastValueVisible"]).toBe(true);
    expect([TOKENS.up, TOKENS.down]).toContain(candles?.opts["priceLineColor"]);
    expect((candles?.data.length ?? 0) > 200).toBe(true);
    const colors = lwc.colorsPassed();
    expect(colors.length).toBeGreaterThan(0);
    for (const c of colors) expect(c).toMatch(CHART_COLOR_RE);
    const fmt = (chart.opts["timeScale"] as Record<string, unknown>)["tickMarkFormatter"] as (t: number, type: number) => string;
    expect(fmt(Date.UTC(2026, 1, 1) / 1000, 1)).toBe("Feb");
    expect(fmt(Date.UTC(2026, 0, 1) / 1000, 0)).toBe("2026");
  });

  it("Intraday asks for '1m'; the C2 interval rejection shows the demo history labelled Demo data", async () => {
    const host = fakeHost(container);
    const fake = mockHub({ rejectIntraday: true });
    const h = mount(makeCtx(fake.hub));
    await settle(h);
    host.setDemoData.mockClear();
    const intraday = [...container.querySelectorAll<HTMLButtonElement>('[data-region="price"] .ui-seg__item')].find((b) => b.textContent === "Intraday");
    intraday?.click();
    await tick();
    await tick();
    const asked = fake.queries.filter((r) => r.kind === "ohlcv").map((r) => (r.kind === "ohlcv" ? r.interval : undefined));
    expect(asked).toContain("1m");
    expect(q('[data-region="price"] .des-card__demo .ui-demo-badge').textContent).toBe("Demo data");
    const candles = lwc.liveCharts()[0]?.series[0];
    expect((candles?.data.length ?? 0) > 0).toBe(true);
    expect(host.setBusy).toHaveBeenCalledWith(true);
    expect(host.setBusy).toHaveBeenLastCalledWith(false);
  });

  it("repaints within one rAF on a theme change, not while hidden, and never after unmount", async () => {
    const h = mount(makeCtx(mockHub().hub));
    await settle(h);
    const chart = lwc.liveCharts()[0];
    if (chart === undefined) throw new Error("no chart");
    const applied = (): number => lwc.calls.filter((c) => c.target === chart.id && c.method === "applyOptions").length;
    const before = applied();
    document.documentElement.style.setProperty("--up", "#00ff00");
    document.documentElement.classList.add("theme-x");
    await tick();
    runFrames();
    expect(applied()).toBe(before + 1);
    const candles = chart.series[0];
    expect(candles?.opts["upColor"]).toBe("#00ff00");

    h.setVisible(false);
    document.documentElement.classList.remove("theme-x");
    await tick();
    runFrames();
    expect(applied()).toBe(before + 1);
    h.setVisible(true);
    runFrames();
    expect(applied()).toBe(before + 2);

    h.unmount();
    const calls = lwc.calls.length;
    document.documentElement.classList.add("theme-y");
    document.dispatchEvent(new Event("sentinel:themechange"));
    await tick();
    runFrames();
    expect(lwc.calls.length).toBe(calls);
    document.documentElement.classList.remove("theme-y");
  });
});

describe("DES price card adjustment fallback (D3)", () => {
  const ohlcvModes = (queries: readonly ArrowQueryRequest[]): string[] => queries.flatMap((r) => (r.kind === "ohlcv" ? [`${r.interval}:${r.mode}`] : []));

  it("a hub rejecting non-Raw modes is asked again for Raw, keeps Raw for the mount and says so", async () => {
    const fake = mockHub({ rejectAdjusted: true, rejectIntraday: true, noQuotes: true });
    const h = mount(makeCtx(fake.hub));
    await settle(h);
    expect(ohlcvModes(fake.queries)).toEqual(["1d:SplitAdjusted", "1d:Raw"]);
    const price = q('[data-region="price"]');
    expect(price.querySelector(".des-chart__overlay")?.hasAttribute("hidden")).toBe(true);
    expect(q(".des-chart__adj .ui-statement__lead", price).textContent).toBe(ADJUSTMENT_UNAVAILABLE_LEAD);
    expect(q(".des-chart__adj .ui-statement", price).textContent).toBe(`${ADJUSTMENT_UNAVAILABLE_LEAD} ${ADJUSTMENT_UNAVAILABLE_REST}`);
    expect(q(".des-chart__adj", price).hidden).toBe(false);
    expect(q(".des-chart", price).dataset["mode"]).toBe("Raw");
    expect((lwc.liveCharts()[0]?.series[0]?.data.length ?? 0) > 200).toBe(true);
    // onLastClose fired: the Stats price is the last Raw close with its bar time as known_at.
    const px = statsValue("Price");
    expect(px.classList.contains("is-missing")).toBe(false);
    expect(px.dataset["provenance"]).toMatch(/\(last close, Raw, source demo, known at \d{4}-\d\d-\d\dT00:00:00\.000Z\)/);
    expect(statsValue("Market Cap").classList.contains("is-missing")).toBe(false);
    // Later loads of this mount ask for Raw directly (intraday falls back to Raw demo history).
    const intraday = [...price.querySelectorAll<HTMLButtonElement>(".ui-seg__item")].find((b) => b.textContent === "Intraday");
    intraday?.click();
    await tick();
    await tick();
    expect(ohlcvModes(fake.queries)).toEqual(["1d:SplitAdjusted", "1d:Raw", "1m:Raw"]);
    expect(q(".des-card__demo .ui-demo-badge", price).textContent).toBe("Demo data");
    expect((lwc.liveCharts()[0]?.series[0]?.data.length ?? 0) > 0).toBe(true);
  });

  it("a hub serving SplitAdjusted shows no adjustment note", async () => {
    const fake = mockHub();
    const h = mount(makeCtx(fake.hub));
    await settle(h);
    expect(ohlcvModes(fake.queries)).toEqual(["1d:SplitAdjusted"]);
    expect(q('[data-region="price"] .des-chart__adj').hidden).toBe(true);
    expect(q('[data-region="price"] .des-chart').dataset["mode"]).toBe("SplitAdjusted");
  });

  it("the live price's tooltip carries the quote's known_at (D5)", async () => {
    const h = mount(makeCtx(mockHub().hub));
    await settle(h);
    expect(statsValue("Price").dataset["provenance"]).toContain("(live quote, source demo, known at 2026-12-07T15:45:01Z)");
    expect(statsValue("Market Cap").dataset["provenance"]).toContain("known at 2026-12-07T15:45:01Z");
  });
});

describe("DES dataset failures keep provenance on every rail row", () => {
  const PROFILE_ROWS = ["exchange", "currency", "employees", "isin", "lei", "cik_cnpj", "opendata", "mic"];
  const SERVED = ["float", "insiders", "institutions", "yld_5y", "payout", "ex_div", "div_date", "beta", "short", "short_r"];

  for (const how of ["reject", "no row"] as const) {
    it(`ref.profile ${how}: profile rows say so and FIGI comes from the panel`, async () => {
      const opts: HubOptions =
        how === "reject" ? { fail: [DATASET_PROFILE] } : { serve: { [DATASET_PROFILE]: encodeRows(DATASET_SCHEMAS[DATASET_PROFILE], []) } };
      const h = mount(makeCtx(mockHub(opts).hub));
      await settle(h);
      for (const id of PROFILE_ROWS) {
        const v = railValue(id);
        expect(v.textContent, id).toBe("—");
        expect(v.classList.contains("is-missing"), id).toBe(true);
        expect(v.dataset["provenance"], id).toBe(PROFILE_UNAVAILABLE_TIP);
      }
      const f = railValue("figi");
      expect(f.textContent).toBe(NVDA.figi);
      expect(f.classList.contains("is-missing")).toBe(false);
      expect(f.dataset["provenance"]).toBe(FIGI_FROM_PANEL);
      expect(q('[data-region="identity"] .ui-statement__lead').textContent).toBe("Profile unavailable.");
    });
  }

  it("ref.snapshot reject: served rows and Shares Out say so; derived tooltips name the snapshot as unavailable", async () => {
    const h = mount(makeCtx(mockHub({ fail: ["ref.snapshot"] }).hub));
    await settle(h);
    for (const id of SERVED) {
      const v = railValue(id);
      expect(v.textContent, id).toBe("—");
      expect(v.dataset["provenance"], id).toBe(SNAPSHOT_UNAVAILABLE_TIP);
    }
    const shares = statsValue("Shares Out");
    expect(shares.textContent).toBe("—");
    expect(shares.dataset["provenance"]).toBe(SNAPSHOT_UNAVAILABLE_TIP);
    for (const id of ["p_sales", "p_book", "ev_ebitda", "ev_r", "ev", "trl_pe", "fwd_pe", "trl_yld", "fwd_yld"]) {
      const tip = railValue(id).dataset["provenance"] ?? "";
      expect(railValue(id).textContent, id).toBe("—");
      expect(tip, id).toContain("missing: Snapshot unavailable");
      expect(tip, id).not.toContain("Not reported by the source");
    }
    expect(statsValue("Market Cap").dataset["provenance"]).toContain("Shares Out missing: Snapshot unavailable");
    expect(railValue("exchange").textContent).toBe("XNAS");
  });
});

describe("DES live quote strip", () => {
  it("updates the strip once per rAF from market:quote:<FIGI> (DOM text nodes)", async () => {
    freeze(false);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(new Date("2026-12-07T15:45:01Z"));
    const onFreshnessChange = vi.fn();
    const fake = mockHub();
    const h = mount(makeCtx(fake.hub, { onFreshnessChange }));
    await vi.advanceTimersByTimeAsync(0);
    await h.ready;
    await vi.advanceTimersByTimeAsync(0);
    runFrames();
    const last = q(".des-strip__last");
    expect(last.textContent).toMatch(/^\d{3}\.\d\d$/);
    expect(q(".des-strip__at .des-strip__v").textContent).toMatch(/^\d\d:\d\d:\d\d$/);
    expect(q(".des-strip__vol .des-strip__v").textContent).toMatch(/[KMB]$/);
    expect(q(".des-strip__chg").textContent).toMatch(/^[+\u2212]?\d/);
    // Several demo ticks between two frames -> exactly one rAF request.
    rafCalls = 0;
    await vi.advanceTimersByTimeAsync(DEMO_TICK_MS * 3);
    expect(rafCalls).toBe(1);
    runFrames();
    expect(fake.subscribed()).toBe(1);
    h.unmount();
  });

  it("marks the strip silent when no quote arrives for QUOTE_SILENCE_MS, yet reports * (EOD), never S/STALE", async () => {
    freeze(false);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(new Date("2026-12-07T15:45:01Z"));
    const onFreshnessChange = vi.fn();
    // A real hub that accepts the subscription and never sends a frame.
    const silentHub: DataHubClient = {
      subscribeTopic: async () => async () => undefined,
      queryArrowBatch: async () => new ArrayBuffer(0),
      executeControlCommand: async <T>(): Promise<T> => {
        throw new Error("no");
      },
    };
    const h = mount(makeCtx(silentHub, { onFreshnessChange }));
    await vi.advanceTimersByTimeAsync(0);
    await h.ready;
    expect(q(".des-strip").classList.contains("is-silent")).toBe(false);
    await vi.advanceTimersByTimeAsync(QUOTE_SILENCE_MS + 5_000);
    expect(q(".des-strip").classList.contains("is-silent")).toBe(true);
    // Owner polish (slice 3): without a live quote DES is an end-of-day / filings panel, so its
    // badge is `*` from the last close, never S or STALE.
    const codes = onFreshnessChange.mock.calls.map((c) => (c[0] as { code: string }).code);
    expect(codes).not.toContain("S");
    expect(codes).not.toContain("STALE");
    expect(codes.at(-1)).toBe("*");
  });

  it("a live quote that goes silent still reports S (a stale live quote is not end-of-day)", async () => {
    freeze(false);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(new Date("2026-12-07T15:45:01Z"));
    const onFreshnessChange = vi.fn();
    let send: ((b: ArrayBuffer, m: { code: "A"; sourceProvider: string; updatedAtUtc: string }) => void) | null = null;
    const liveHub: DataHubClient = {
      subscribeTopic: async (_t, cb) => {
        send = cb;
        return async () => undefined;
      },
      queryArrowBatch: async () => new ArrayBuffer(0),
      executeControlCommand: async <T>(): Promise<T> => {
        throw new Error("no");
      },
    };
    const h = mount(makeCtx(liveHub, { onFreshnessChange }));
    await vi.advanceTimersByTimeAsync(0);
    await h.ready;
    const { encodeQuotes } = await import("../data/arrow");
    send!(encodeQuotes([{ figi: NVDA.figi, tsNs: Date.now() * 1e6, bid: 1, ask: 1.1, last: 1.05, bidSize: 1, askSize: 1, volume: 10 }]), { code: "A", sourceProvider: "live", updatedAtUtc: new Date().toISOString() });
    runFrames();
    await vi.advanceTimersByTimeAsync(QUOTE_SILENCE_MS + 5_000);
    const codes = onFreshnessChange.mock.calls.map((c) => (c[0] as { code: string }).code);
    expect(codes).toContain("S");
  });
});

describe("DES lifecycle (§4.2)", () => {
  it("setVisible(false) stops rAF, demo ticks and timers until setVisible(true)", async () => {
    freeze(false);
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
    vi.setSystemTime(new Date("2026-12-07T15:45:01Z"));
    const h = mount(makeCtx(mockHub().hub));
    await vi.advanceTimersByTimeAsync(0);
    await h.ready;
    await vi.advanceTimersByTimeAsync(0);
    runFrames();
    // Visible: demo ticks (2 Hz) drive one rAF per frame.
    rafCalls = 0;
    await vi.advanceTimersByTimeAsync(DEMO_TICK_MS);
    expect(rafCalls).toBe(1);
    runFrames();
    const shown = q(".des-strip__at .des-strip__v").textContent;

    h.setVisible(false);
    expect(vi.getTimerCount()).toBe(0); // demo tick timer and silence check stopped
    rafCalls = 0;
    await vi.advanceTimersByTimeAsync(DEMO_TICK_MS * 20);
    expect(rafCalls).toBe(0);
    expect(rafQueue.size).toBe(0);
    expect(q(".des-strip__at .des-strip__v").textContent).toBe(shown);

    h.setVisible(true);
    expect(vi.getTimerCount()).toBeGreaterThan(0);
    await vi.advanceTimersByTimeAsync(DEMO_TICK_MS);
    expect(rafCalls).toBe(1);
    runFrames();
    expect(q(".des-strip__at .des-strip__v").textContent).not.toBe(shown);
  });

  it("20 mount/unmount cycles leave no DOM nodes, listeners, live charts or subscriptions", async () => {
    freeze(false);
    const host = fakeHost(container);
    void host;
    const counts = { winAdd: 0, winRemove: 0, docAdd: 0, docRemove: 0 };
    const wa = window.addEventListener.bind(window);
    const wr = window.removeEventListener.bind(window);
    const da = document.addEventListener.bind(document);
    const dr = document.removeEventListener.bind(document);
    vi.spyOn(window, "addEventListener").mockImplementation((...a: Parameters<typeof window.addEventListener>) => {
      counts.winAdd++;
      wa(...a);
    });
    vi.spyOn(window, "removeEventListener").mockImplementation((...a: Parameters<typeof window.removeEventListener>) => {
      counts.winRemove++;
      wr(...a);
    });
    vi.spyOn(document, "addEventListener").mockImplementation((...a: Parameters<typeof document.addEventListener>) => {
      counts.docAdd++;
      da(...a);
    });
    vi.spyOn(document, "removeEventListener").mockImplementation((...a: Parameters<typeof document.removeEventListener>) => {
      counts.docRemove++;
      dr(...a);
    });
    const nodesBefore = document.body.getElementsByTagName("*").length;
    const fake = mockHub();
    for (let i = 0; i < 20; i++) {
      const s = DEMO_SECURITIES[i % DEMO_SECURITIES.length] as DemoSecurity;
      const h = mountDes(container, makeCtx(fake.hub, { canonicalFigi: s.figi, symbolDisplay: s.symbol, openFunction: vi.fn() }));
      if (i % 2 === 0) await h.ready; // half the cycles unmount while loads are still in flight
      await tick();
      runFrames();
      h.unmount();
    }
    await tick();
    await tick();
    expect(container.childNodes).toHaveLength(0);
    expect(document.body.getElementsByTagName("*").length).toBe(nodesBefore);
    expect(counts.winAdd).toBe(counts.winRemove);
    expect(counts.docAdd).toBe(counts.docRemove);
    expect(counts.docAdd).toBeGreaterThan(0); // the theme watcher listened and stopped
    expect(lwc.charts).toHaveLength(20);
    expect(lwc.liveCharts()).toHaveLength(0);
    expect(fake.subscribed()).toBe(20);
    expect(fake.active()).toBe(0);
    expect(rafQueue.size).toBe(0);
  });
});

describe("DES performance (§5)", () => {
  it("first meaningful render from cached fixtures < 50 ms and a quote-strip update < 0.5 ms", { retry: 1 }, async () => {
    // Cached fixtures: every buffer is built once, before timing.
    const { demoDataset, demoOhlcv, demoQuote } = await import("../data/fixtures");
    const { encodeQuotes } = await import("../data/arrow");
    const cache = new Map<string, ArrayBuffer>();
    const cached = (r: ArrowQueryRequest): ArrayBuffer => {
      const k = r.kind === "dataset" ? `${r.dataset}|${r.key}` : r.kind === "ohlcv" ? `ohlcv|${r.interval ?? "1d"}` : r.kind;
      let b = cache.get(k);
      if (b === undefined) {
        b =
          r.kind === "dataset"
            ? (demoDataset(r.dataset, r.key, r.params, r.asOfUtc) ?? new ArrayBuffer(0))
            : r.kind === "ohlcv"
              ? demoOhlcv(r.figi, r.interval ?? "1d", { startNs: r.startNs, endNs: r.endNs })
              : new ArrayBuffer(0);
        cache.set(k, b);
      }
      return b;
    };
    const hub = mockHub({ query: cached }).hub;
    const samples: number[] = [];
    for (let i = 0; i < 12; i++) {
      const el = document.createElement("div");
      document.body.append(el);
      const t0 = performance.now();
      const h = mountDes(el, makeCtx(hub));
      await h.ready;
      samples.push(performance.now() - t0);
      h.unmount();
      el.remove();
    }
    const warm = samples.slice(2).sort((a, b) => a - b);
    const median = warm[Math.floor(warm.length / 2)] ?? Number.POSITIVE_INFINITY;
    // Quote strip: decode + apply of one Arrow quote batch, as in the rAF flush.
    const { createQuoteStrip } = await import("../des/quote-strip");
    const { decodeLatestQuote } = await import("../data/arrow");
    const strip = createQuoteStrip();
    document.body.append(strip.el);
    strip.setTimeZone("America/New_York");
    strip.setPrevClose(200);
    const frames = Array.from({ length: 64 }, (_, i) => encodeQuotes([demoQuote(NVDA.figi, Date.UTC(2026, 11, 7, 15, 45, i), { last: 208 + i * 0.01 })]));
    for (let i = 0; i < 200; i++) strip.apply(decodeLatestQuote(frames[i % 64] as ArrayBuffer) as NonNullable<ReturnType<typeof decodeLatestQuote>>);
    const upd: number[] = [];
    for (let i = 0; i < 400; i++) {
      const t0 = performance.now();
      const row = decodeLatestQuote(frames[i % 64] as ArrayBuffer);
      if (row !== null) strip.apply(row);
      upd.push(performance.now() - t0);
    }
    upd.sort((a, b) => a - b);
    const updMedian = upd[Math.floor(upd.length / 2)] ?? Number.POSITIVE_INFINITY;
    const applyOnly: number[] = [];
    const rows = frames.map((f) => decodeLatestQuote(f)).filter((r): r is NonNullable<typeof r> => r !== null);
    for (let i = 0; i < 400; i++) {
      const t0 = performance.now();
      strip.apply(rows[i % rows.length] as (typeof rows)[number]);
      applyOnly.push(performance.now() - t0);
    }
    applyOnly.sort((a, b) => a - b);
    strip.destroy();
    (globalThis as unknown as { process?: { stdout: { write(s: string): void } } }).process?.stdout.write(
      `DES perf: first render median ${median.toFixed(2)} ms (samples ${warm.map((s) => s.toFixed(1)).join(", ")}); ` +
        `strip decode+apply median ${updMedian.toFixed(4)} ms p95 ${(upd[Math.floor(upd.length * 0.95)] ?? 0).toFixed(4)} ms; ` +
        `apply-only median ${(applyOnly[200] ?? 0).toFixed(4)} ms\n`,
    );
    expect(median).toBeLessThan(50);
    expect(updMedian).toBeLessThan(0.5);
  });
});
