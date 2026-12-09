// @vitest-environment jsdom
// DES live regions (vertical slice 2, brief §1, §4 PR3, §7.2, §7.6): ref.profile and ref.snapshot
// served from stored filings fill the identity block, Stats and the Snapshot rail; rows without a
// source show "—" with the "Not reported" tooltip; EPS estimates and analyst ratings are hidden in
// live mode; the fundamentals sync runs on mount for US and B3 listings and DES re-reads on
// `completed`; the "Demo data" label is per region (the panel label only when every region is demo).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());

import { lwc } from "./helpers/fake-lwc";
import type { ArrowQueryRequest, DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { registerPanelHost } from "../../../ui";
import type { PanelHost } from "../../../ui";
import { encodeOhlcv, encodeQuotes, encodeRows } from "../data/arrow";
import type { CellValue, ColumnDef } from "../data/arrow";
import { DATASET_PROFILE, DATASET_SCHEMAS, DATASET_SNAPSHOT, snapshotByField } from "../data/datasets";
import type { SnapshotRow } from "../data/datasets";
import { demoQuote } from "../data/fixtures";
import type { FreshnessMeta } from "../data/types";
import { mountDes } from "../des";
import type { DesHandle } from "../des";
import { B3_SHARES_TIP, NOT_REPORTED, deriveRows } from "../des/derive";
import { NO_FILINGS_DESCRIPTION } from "../des/identity";
import { DAY, setTokens, weekdayBars } from "./helpers/chart-harness";

const AAPL = "BBG000B9XRY4";
const PETR4 = "BBG000BF4R45";

const PROFILE_COLUMNS: readonly ColumnDef[] = [
  ...DATASET_SCHEMAS[DATASET_PROFILE],
  { name: "sector", type: "utf8", nullable: true },
  { name: "sic", type: "utf8", nullable: true },
];

function profileRow(over: Record<string, CellValue> = {}): Record<string, CellValue> {
  return {
    figi: AAPL,
    name: "Apple Inc.",
    asset_class: "EQ",
    exchange_mic: "XNAS",
    currency: "USD",
    website: null,
    address: "One Apple Park Way, Cupertino, CA 95014",
    ceo: null,
    description: null,
    employees: null,
    fiscal_year_end_month: 9,
    isin: null,
    lei: null,
    lei_parent_reported: null,
    cik: "0000320193",
    cnpj: null,
    opendata_id: null,
    source: "sec_edgar",
    known_at_utc: "2026-12-09T12:00:00Z",
    sector: "Electronic Computers",
    sic: "3571",
    ...over,
  };
}

function snapRow(figi: string, field: string, value: number | null, unit: string | null, source: string, formula: string | null = null): Record<string, CellValue> {
  return { figi, field, value, text: null, unit, source, known_at_utc: value === null ? null : "2025-10-31T20:30:00Z", formula };
}

const AAPL_SNAPSHOT = [
  snapRow(AAPL, "shares_out", 14_840_390_000, "shares", "sec_edgar"),
  snapRow(AAPL, "revenue_ttm", 416_161e6, "USD", "sec_edgar", "TTM = Q1 FY2025 + Q2 FY2025 + Q3 FY2025 + Q4 FY2025"),
  snapRow(AAPL, "book_value", 73_733e6, "USD", "sec_edgar"),
  snapRow(AAPL, "net_debt", 35_000e6, "USD", "sec_edgar", "Debt, current + Debt, non-current − Cash & equivalents (Q4 FY2025)"),
  snapRow(AAPL, "eps_ttm", 7.46, "USD/shares", "sec_edgar", "TTM = Q1 FY2025 + Q2 FY2025 + Q3 FY2025 + Q4 FY2025"),
];

const PETR4_SNAPSHOT = [
  snapRow(PETR4, "shares_out", null, null, "cvm_dados_abertos"),
  snapRow(PETR4, "revenue_ttm", 490_829e6, "BRL", "cvm_dados_abertos"),
  snapRow(PETR4, "book_value", 380_000e6, "BRL", "cvm_dados_abertos"),
  snapRow(PETR4, "net_debt", 250_000e6, "BRL", "cvm_dados_abertos"),
  snapRow(PETR4, "eps_ttm", 2.81, "BRL/shares", "cvm_dados_abertos"),
];

const NOT_SYNCED = { kind: "not_ready", detail: { component: "fundamentals" } };
const NOT_SERVED = { kind: "not_ready", detail: { component: "fetch_dataset_arrow" } };

interface LiveHubOptions {
  readonly profile?: Record<string, CellValue>;
  readonly snapshot?: readonly Record<string, CellValue>[];
  /** ref.profile / ref.snapshot answer `not_ready { fundamentals }` until the sync completed. */
  readonly syncFirst?: boolean;
  readonly sync?: () => Promise<unknown>;
  /** Live quote frames (else the quote topic is rejected and the DEMO adapter ticks). */
  readonly liveQuotes?: boolean;
}

interface LiveHub {
  readonly hub: DataHubClient;
  readonly reads: Extract<ArrowQueryRequest, { kind: "dataset" }>[];
  readonly fundamentalsSyncs: unknown[];
}

function liveHub(o: LiveHubOptions = {}): LiveHub {
  const reads: Extract<ArrowQueryRequest, { kind: "dataset" }>[] = [];
  const fundamentalsSyncs: unknown[] = [];
  let synced = !(o.syncFirst ?? false);
  const bars = encodeOhlcv(weekdayBars(260, Math.floor(Date.now() / 1000) - 380 * DAY));
  const hub: DataHubClient = {
    async subscribeTopic(topic, cb) {
      if (o.liveQuotes !== true) throw { kind: "invalid_topic", detail: { topic } };
      const figi = topic.slice("market:quote:".length);
      queueMicrotask(() => {
        const t = Date.now();
        cb(encodeQuotes([demoQuote(figi, t, { last: 210 })]), { code: "A", sourceProvider: "tiingo", updatedAtUtc: new Date(t).toISOString() });
      });
      return async () => undefined;
    },
    async queryArrowBatch(r) {
      if (r.kind === "ohlcv") return bars.slice(0);
      if (r.kind !== "dataset") throw new Error("unexpected");
      reads.push(r);
      if (r.dataset === DATASET_PROFILE) {
        if (!synced) throw NOT_SYNCED;
        return encodeRows(PROFILE_COLUMNS, [o.profile ?? profileRow()]);
      }
      if (r.dataset === DATASET_SNAPSHOT) {
        if (!synced) throw NOT_SYNCED;
        return encodeRows(DATASET_SCHEMAS[DATASET_SNAPSHOT], o.snapshot ?? AAPL_SNAPSHOT);
      }
      throw NOT_SERVED;
    },
    executeControlCommand<T>(name: string, payload: unknown): Promise<T> {
      if (name === "request_ohlcv_sync") return Promise.resolve({ state: "fresh" } as T);
      if (name !== "request_fundamentals_sync") return Promise.reject(new Error("unexpected"));
      fundamentalsSyncs.push(payload);
      return (o.sync ?? (() => Promise.resolve({ state: "fresh" })))().then((v) => {
        synced = true;
        return v as T;
      });
    },
  };
  return { hub, reads, fundamentalsSyncs };
}

function ctxFor(hub: DataHubClient, figi = AAPL, symbolDisplay = "AAPL US"): WidgetMountContext {
  return {
    panelId: "p1",
    commandCode: "DES",
    invokedCode: "DES",
    tickerGroup: "None",
    dataHub: hub,
    onFreshnessChange: vi.fn(),
    onNavigateSymbol: vi.fn(),
    canonicalFigi: figi,
    symbolDisplay,
  };
}

function fakeHost(el: HTMLElement): PanelHost {
  const host: PanelHost = {
    panelId: "p1",
    initialFunctionTab: undefined,
    setFunctionTabs: vi.fn(),
    setActiveFunctionTab: vi.fn(),
    clearFunctionTabs: vi.fn(),
    setExportHandler: vi.fn(),
    setSettingsRenderer: vi.fn(),
    setHelp: vi.fn(),
    setTitleSuffix: vi.fn(),
    setDemoData: vi.fn(),
    setBusy: vi.fn(),
    setRefreshHandler: vi.fn(),
  };
  registerPanelHost(el, host);
  return host;
}

let container: HTMLElement;
let handle: DesHandle | null = null;
beforeEach(() => {
  window.history.replaceState(null, "", "/");
  setTokens();
  lwc.reset();
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => setTimeout(() => cb(performance.now()), 0));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));
  container = document.createElement("div");
  document.body.append(container);
});
afterEach(() => {
  handle?.unmount();
  handle = null;
  container.remove();
  vi.unstubAllGlobals();
});

const settle = async (): Promise<void> => {
  await handle?.ready;
  for (let i = 0; i < 40; i++) await new Promise((r) => setTimeout(r, 0));
};
const mount = (ctx: WidgetMountContext): DesHandle => {
  handle = mountDes(container, ctx);
  return handle;
};
const q = <T extends HTMLElement = HTMLElement>(sel: string, root: ParentNode = container): T => {
  const el = root.querySelector<T>(sel);
  if (el === null) throw new Error(`missing ${sel}`);
  return el;
};
const railValue = (id: string): HTMLElement => q(`[data-region="rail"] [data-row="${id}"]`);
function statsValue(label: string): HTMLElement {
  const keys = [...container.querySelectorAll<HTMLElement>('[data-region="stats"] .ui-kv__key')];
  const v = keys.find((k) => k.textContent === label)?.nextElementSibling?.querySelector<HTMLElement>(".des-v");
  if (v === undefined || v === null) throw new Error(`stats row ${label} missing`);
  return v;
}
const regionLabels = (): string[] => [...container.querySelectorAll<HTMLElement>(".des-region-demo")].map((b) => b.dataset["demoRegion"] ?? "");
const demoCalls = (host: PanelHost): boolean[] => (host.setDemoData as ReturnType<typeof vi.fn>).mock.calls.map((c) => c[0] as boolean);

describe("DES live regions (US, EDGAR)", () => {
  it("identity: legal name, address, SIC industry and fiscal year-end; no description, no See more, no CEO", async () => {
    mount(ctxFor(liveHub().hub));
    await settle();
    expect(q(".des-id__name").textContent).toBe("Apple Inc.");
    expect(q(".des-id__addr").textContent).toContain("One Apple Park Way, Cupertino, CA 95014");
    expect(q('[data-field="industry"]').textContent).toBe("SIC 3571 · Electronic Computers");
    expect(q('[data-field="fiscal_year_end"]').textContent).toBe("Fiscal year ends September");
    expect(container.querySelector(".des-id__ceo")).toBeNull();
    expect(container.querySelector(".des-id__web")).toBeNull();
    expect(q(".des-desc__note .ui-statement__lead").textContent).toBe(NO_FILINGS_DESCRIPTION);
    expect(q(".des-desc__text").hidden).toBe(true);
    const toggle = container.querySelector<HTMLElement>(".des-desc__toggle");
    expect(toggle === null || toggle.hidden).toBe(true);
  });

  it("stats and rail fill from ref.profile / ref.snapshot; rows without a source show — with Not reported", async () => {
    mount(ctxFor(liveHub().hub));
    await settle();
    expect(statsValue("Shares Out").textContent).toBe("14.8B");
    expect(statsValue("Shares Out").dataset["provenance"]).toContain("Source sec_edgar");
    expect(statsValue("Market Cap").classList.contains("is-missing")).toBe(false);
    expect(statsValue("Market Cap").textContent).toMatch(/USD$/);
    expect(railValue("exchange").textContent).toBe("XNAS");
    expect(railValue("currency").textContent).toBe("USD");
    expect(railValue("mic").textContent).toBe("XNAS");
    expect(railValue("cik_cnpj").textContent).toBe("0000320193");
    for (const id of ["p_sales", "p_book", "ev", "ev_r", "trl_pe"]) {
      expect(railValue(id).classList.contains("is-missing"), id).toBe(false);
    }
    // EPS TTM is per share (USD/shares): same currency as the USD price, so Trl P/E is computed.
    expect(railValue("trl_pe").dataset["provenance"]).toContain("EPS TTM 7.46 USD/shares");
    for (const id of ["float", "employees", "insiders", "institutions", "ev_ebitda", "fwd_pe", "trl_yld", "fwd_yld", "yld_5y", "payout", "ex_div", "div_date", "beta", "short", "short_r", "isin", "lei", "opendata"]) {
      const v = railValue(id);
      expect(v.textContent, id).toBe("—");
      expect(v.dataset["provenance"], id).toContain(NOT_REPORTED);
    }
  });

  it("hides EPS estimates and analyst ratings in live mode", async () => {
    mount(ctxFor(liveHub().hub));
    await settle();
    expect(q('[data-region="eps"]').hidden).toBe(true);
    expect(q('[data-region="ratings"]').hidden).toBe(true);
  });

  it("labels only the demo regions: demo quotes mark the strip, the panel label stays off", async () => {
    const host = fakeHost(container);
    mount(ctxFor(liveHub().hub));
    await settle();
    expect(regionLabels()).toEqual(["strip"]);
    expect(q('.des-strip [data-demo-region="strip"]').textContent).toBe("Demo data");
    expect(demoCalls(host)).not.toContain(true);
  });

  it("every region live: no demo label anywhere", async () => {
    const host = fakeHost(container);
    const ctx = ctxFor(liveHub({ liveQuotes: true }).hub);
    mount(ctx);
    await settle();
    expect(regionLabels()).toEqual([]);
    expect(demoCalls(host)).not.toContain(true);
    const metas = (ctx.onFreshnessChange as ReturnType<typeof vi.fn>).mock.calls.map((c) => c[0] as FreshnessMeta);
    expect(metas.some((m) => m.sourceProvider === "demo")).toBe(false);
  });

  it("syncs fundamentals on mount and re-reads: the demo profile is replaced by the live one", async () => {
    const h = liveHub({ syncFirst: true, sync: () => Promise.resolve({ state: "completed" }) });
    mount(ctxFor(h.hub));
    await settle();
    expect(h.fundamentalsSyncs).toEqual([{ args: { figi: AAPL, ticker: "AAPL", exchange: "US", force: false } }]);
    const profileReads = h.reads.filter((r) => r.dataset === DATASET_PROFILE);
    expect(profileReads).toHaveLength(2);
    // Each read asks as of its own clock reading (rows captured during the sync must be visible).
    expect(Date.parse(profileReads[1]?.asOfUtc ?? "")).toBeGreaterThanOrEqual(Date.parse(profileReads[0]?.asOfUtc ?? ""));
    expect(q(".des-id__name").textContent).toBe("Apple Inc.");
    expect(container.querySelectorAll(".des-id__chip")).toHaveLength(1);
    expect(q('[data-region="eps"]').hidden).toBe(true);
    expect(regionLabels()).not.toContain("profile");
    expect(regionLabels()).not.toContain("rail");
  });

  it("a rejected SEC contact names the reason and points to KEYS", async () => {
    fakeHost(container);
    const h = liveHub({
      syncFirst: true,
      liveQuotes: true,
      sync: () => Promise.reject({ kind: "credential_rejected", detail: { reason: "must include an application name" } }),
    });
    mount(ctxFor(h.hub));
    await settle();
    expect(q(".des__sync .ui-statement").textContent).toBe("Your SEC contact was rejected: must include an application name. Fix it in KEYS.");
  });

  it("derived cells say Loading… (not —) while the first sync runs, and fill as soon as it completes", async () => {
    let release: () => void = () => undefined;
    const gate = new Promise<void>((r) => {
      release = r;
    });
    const empty = ["shares_out", "revenue_ttm", "book_value", "net_debt", "eps_ttm"].map((f) => snapRow(AAPL, f, null, null, "sec_edgar"));
    const h = liveHub({ snapshot: empty, sync: () => gate.then(() => ({ state: "completed" })) });
    mount(ctxFor(h.hub));
    for (let i = 0; i < 40; i++) await new Promise((r) => setTimeout(r, 0));
    expect(railValue("trl_pe").textContent).toBe("Loading…");
    release();
    await settle();
    expect(railValue("trl_pe").textContent).toBe("—");
  });

  it("a missing SEC contact is named; the demo profile stays labelled per region", async () => {
    const host = fakeHost(container);
    const h = liveHub({ syncFirst: true, liveQuotes: true, sync: () => Promise.reject({ kind: "host", detail: { code: "MISSING_CREDENTIAL" } }) });
    mount(ctxFor(h.hub));
    await settle();
    expect(q(".des__sync .ui-statement__lead").textContent).toBe("Add your SEC contact in KEYS.");
    expect(q(".des__sync .ui-statement").textContent).toBe("Add your SEC contact in KEYS. SEC filings need a contact name and email.");
    expect(regionLabels()).toEqual(expect.arrayContaining(["profile", "stats", "rail"]));
    expect(regionLabels()).not.toContain("strip");
    expect(regionLabels()).not.toContain("price");
    // Demo mode for the profile keeps the EPS estimates and ratings cards (labelled).
    expect(q('[data-region="eps"]').hidden).toBe(false);
    expect(regionLabels()).toEqual(expect.arrayContaining(["eps", "ratings"]));
    expect(demoCalls(host)).not.toContain(true);
  });

  it("a failed re-read after the sync keeps the demo profile labelled (D5)", async () => {
    const h = liveHub({ syncFirst: true, liveQuotes: true, sync: () => Promise.resolve({ state: "completed" }) });
    const query = h.hub.queryArrowBatch.bind(h.hub);
    let profileReads = 0;
    h.hub.queryArrowBatch = async (r) => {
      if (r.kind === "dataset" && r.dataset === DATASET_PROFILE && ++profileReads === 2) throw { kind: "storage", detail: { code: "Io" } };
      return query(r);
    };
    mount(ctxFor(h.hub));
    await settle();
    expect(profileReads).toBe(2);
    expect(railValue("exchange").classList.contains("is-missing")).toBe(false);
    expect(regionLabels()).toContain("profile");
  });

  it("no fundamentals sync for a listing outside US and B3", async () => {
    const h = liveHub();
    mount(ctxFor(h.hub, AAPL, "VOD LN"));
    await settle();
    expect(h.fundamentalsSyncs).toHaveLength(0);
  });
});

describe("DES live regions (B3, CVM)", () => {
  const b3Profile = profileRow({
    figi: PETR4,
    name: "PETROLEO BRASILEIRO S.A. PETROBRAS",
    exchange_mic: "BVMF",
    currency: "BRL",
    website: "https://petrobras.com.br",
    address: "Av. Henrique Valadares, 28, Rio de Janeiro, RJ",
    fiscal_year_end_month: 12,
    cik: null,
    cnpj: "33.000.167/0001-01",
    source: "cvm_dados_abertos",
    sector: "Petróleo e Gás",
    sic: null,
  });

  it("Shares Out, Market Cap and the share-count ratios say the B3 share count is not captured; Trl P/E is live", async () => {
    const h = liveHub({ profile: b3Profile, snapshot: PETR4_SNAPSHOT });
    mount(ctxFor(h.hub, PETR4, "PETR4 B3"));
    await settle();
    expect(h.fundamentalsSyncs).toEqual([{ args: { figi: PETR4, ticker: "PETR4", exchange: "B3", force: false } }]);
    expect(statsValue("Shares Out").textContent).toBe("—");
    expect(statsValue("Shares Out").dataset["provenance"]).toBe(B3_SHARES_TIP);
    expect(statsValue("Market Cap").dataset["provenance"]).toBe(B3_SHARES_TIP);
    for (const id of ["p_sales", "p_book", "ev", "ev_r"]) {
      expect(railValue(id).textContent, id).toBe("—");
      expect(railValue(id).dataset["provenance"], id).toContain(`Shares Out missing: ${B3_SHARES_TIP}`);
    }
    expect(railValue("trl_pe").classList.contains("is-missing")).toBe(false);
    expect(railValue("cik_cnpj").textContent).toBe("33.000.167/0001-01");
    expect(q('[data-field="industry"]').textContent).toBe("Petróleo e Gás");
    expect(q(".des-id__web").textContent).toBe("https://petrobras.com.br");
    expect(q('[data-region="eps"]').hidden).toBe(true);
  });
});

describe("derive: per-share units", () => {
  it("an EPS amount in USD/shares is in the price's currency", () => {
    const rows: SnapshotRow[] = AAPL_SNAPSHOT.map((r) => ({
      figi: String(r.figi),
      field: String(r.field),
      value: typeof r.value === "number" ? r.value : null,
      text: null,
      unit: typeof r.unit === "string" ? r.unit : null,
      source: String(r.source),
      knownAtUtc: typeof r.known_at_utc === "string" ? r.known_at_utc : null,
      formula: typeof r.formula === "string" ? r.formula : null,
    }));
    const snap = snapshotByField(rows);
    const cells = deriveRows({ value: 210, ccy: "USD", source: "tiingo", label: "live quote", knownAtUtc: null }, snap);
    expect(cells.trl_pe.missing).toBe(false);
    expect(cells.trl_pe.text).toBe("28.15x");
    const clash = deriveRows({ value: 210, ccy: "EUR", source: "x", label: "live quote", knownAtUtc: null }, snap);
    expect(clash.trl_pe.missing).toBe(true);
    expect(clash.trl_pe.tooltip).toContain("EPS TTM is in USD/shares, the price in EUR");
  });
});
