// @vitest-environment jsdom
// FA (vertical slice 2, brief §4 PR3 tests): renders `fa.statements` from an Arrow fixture (line
// items as rows, periods as columns, newest on the right), the statement / frequency toggles, units
// (millions, EPS 2 decimals), D5 tooltips with form, vintage and known_at, the derived-cell formula
// (italic), the host sync and re-read, and the empty states.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ArrowQueryRequest, DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { registerPanelHost } from "../../../ui";
import type { ExportFormat, ExportResult, PanelHost } from "../../../ui";
import { encodeRows } from "../data/arrow";
import type { CellValue } from "../data/arrow";
import { DATASET_FA_STATEMENTS } from "../data/datasets";
import {
  FA_STATEMENT_COLUMNS,
  NOT_SYNCED_LEAD,
  NO_SECURITY_LEAD,
  SYNCING_LEAD,
  UNSUPPORTED_LEAD,
  cellTooltip,
  decodeStatement,
  formatFaValue,
  mountFa,
  unitCaption,
  spanItems,
  spanPeriods,
  unitKind,
} from "../fa";
import type { FaHandle } from "../fa";
import { setTokens } from "./helpers/chart-harness";

const FIGI = "BBG000B9XRY4";
const ACC = (n: number): string => `0000320193-${String(20 + n)}-000106`;

type Row = Record<string, CellValue>;

interface LineSpec {
  readonly id: string;
  readonly label: string;
  readonly unit: string;
  /** One value per period (null = no value). */
  readonly values: readonly (number | null)[];
  /** Period indexes whose cell is derived (formula given). */
  readonly derived?: Readonly<Record<number, string>>;
}

interface PeriodSpec {
  readonly label: string;
  readonly fy: number;
  readonly fp: string;
  readonly end: string;
}

function statementRows(periods: readonly PeriodSpec[], lines: readonly LineSpec[], form = "10-K"): Row[] {
  const rows: Row[] = [];
  lines.forEach((l, li) => {
    periods.forEach((p, pi) => {
      const v = l.values[pi] ?? null;
      const formula = l.derived?.[pi] ?? null;
      rows.push({
        line_id: l.id,
        line_label: l.label,
        line_order: li,
        period_label: p.label,
        period_order: pi,
        fiscal_year: p.fy,
        fiscal_period: p.fp,
        period_end: p.end,
        value: v,
        unit: v === null ? null : l.unit,
        form: v === null || formula !== null ? null : form,
        vintage_id: v === null ? null : formula !== null ? `derived(${ACC(pi)}|${ACC(pi - 1)})` : ACC(pi),
        known_at_utc: v === null ? null : `${p.fy}-11-01T20:30:00Z`,
        known_at_basis: v === null ? null : "source_instant",
        formula,
        derived: formula !== null,
      });
    });
  });
  return rows;
}

const ANNUAL: readonly PeriodSpec[] = [
  { label: "FY2021", fy: 2021, fp: "FY", end: "2021-09-25" },
  { label: "FY2022", fy: 2022, fp: "FY", end: "2022-09-24" },
  { label: "FY2023", fy: 2023, fp: "FY", end: "2023-09-30" },
  { label: "FY2024", fy: 2024, fp: "FY", end: "2024-09-28" },
  { label: "FY2025", fy: 2025, fp: "FY", end: "2025-09-27" },
];

const INCOME: readonly LineSpec[] = [
  { id: "revenue", label: "Revenue", unit: "USD", values: [365_817e6, 394_328e6, 383_285e6, 391_035e6, 416_161e6] },
  { id: "net_income", label: "Net income", unit: "USD", values: [94_680e6, 99_803e6, 96_995e6, 93_736e6, -1_250.5e6] },
  { id: "eps_diluted", label: "EPS, diluted", unit: "USD/shares", values: [5.61, 6.11, 6.13, 6.08, 7.46] },
  { id: "diluted_shares", label: "Diluted shares", unit: "shares", values: [16_864_919_000, 16_325_819_000, null, 15_408_095_000, 15_004_697_000] },
];

const QUARTERS: readonly PeriodSpec[] = [
  { label: "Q3 FY2025", fy: 2025, fp: "Q3", end: "2025-06-28" },
  { label: "Q4 FY2025", fy: 2025, fp: "Q4", end: "2025-09-27" },
  { label: "Q1 FY2026", fy: 2026, fp: "Q1", end: "2025-12-27" },
];

const QUARTERLY_CF: readonly LineSpec[] = [
  { id: "cfo", label: "Operating cash flow", unit: "USD", values: [27_867e6, 29_728e6, 39_895e6], derived: { 0: "9M FY2025 − 6M FY2025", 1: "FY2025 − 9M FY2025" } },
];

const BR_PERIODS: readonly PeriodSpec[] = [
  { label: "2T24", fy: 2024, fp: "Q2", end: "2024-06-30" },
  { label: "3T24", fy: 2024, fp: "Q3", end: "2024-09-30" },
  { label: "2024", fy: 2024, fp: "FY", end: "2024-12-31" },
];

const buf = (rows: Row[]): ArrayBuffer => encodeRows(FA_STATEMENT_COLUMNS, rows);

// ------------------------------------------------------------------------------------------ fakes

interface Hub {
  readonly hub: DataHubClient;
  readonly reads: Extract<ArrowQueryRequest, { kind: "dataset" }>[];
  readonly syncs: unknown[];
}

interface HubOptions {
  /** The answer of `fa.statements` for (statement, freq) and the read count so far. */
  readonly read?: (statement: string, freq: string, n: number) => ArrayBuffer | Promise<ArrayBuffer>;
  /** The answer of `request_fundamentals_sync`. */
  readonly sync?: () => Promise<unknown>;
}

function liveHub(o: HubOptions = {}): Hub {
  const reads: Extract<ArrowQueryRequest, { kind: "dataset" }>[] = [];
  const syncs: unknown[] = [];
  const hub: DataHubClient = {
    subscribeTopic: () => Promise.reject({ kind: "invalid_topic", detail: {} }),
    async queryArrowBatch(r) {
      if (r.kind !== "dataset" || r.dataset !== DATASET_FA_STATEMENTS) throw new Error("unexpected query");
      reads.push(r);
      const read = o.read ?? (() => buf(statementRows(ANNUAL, INCOME)));
      return read(r.params["statement"] ?? "", r.params["freq"] ?? "", reads.length - 1);
    },
    executeControlCommand<T>(name: string, payload: unknown): Promise<T> {
      if (name !== "request_fundamentals_sync") return Promise.reject(new Error("unexpected command"));
      syncs.push(payload);
      return (o.sync ?? (() => Promise.resolve({ state: "fresh" })))() as Promise<T>;
    },
  };
  return { hub, reads, syncs };
}

function makeCtx(hub: DataHubClient, over: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return {
    panelId: "p1",
    commandCode: "FA",
    invokedCode: "FA",
    tickerGroup: "None",
    dataHub: hub,
    onFreshnessChange: vi.fn(),
    onNavigateSymbol: vi.fn(),
    canonicalFigi: FIGI,
    symbolDisplay: "AAPL US",
    ...over,
  };
}

function fakeHost(el: HTMLElement): { host: PanelHost; exportHandler(): ((f: ExportFormat) => Promise<ExportResult>) | undefined } {
  let handler: ((f: ExportFormat) => Promise<ExportResult>) | undefined;
  const host: PanelHost = {
    panelId: "p1",
    initialFunctionTab: undefined,
    setFunctionTabs: vi.fn(),
    setActiveFunctionTab: vi.fn(),
    clearFunctionTabs: vi.fn(),
    setExportHandler: vi.fn((h: ((f: ExportFormat) => Promise<ExportResult>) | undefined) => {
      handler = h;
    }),
    setSettingsRenderer: vi.fn(),
    setHelp: vi.fn(),
    setTitleSuffix: vi.fn(),
    setDemoData: vi.fn(),
    setBusy: vi.fn(),
    setRefreshHandler: vi.fn(),
  };
  registerPanelHost(el, host);
  return { host, exportHandler: () => handler };
}

let container: HTMLElement;
let handle: FaHandle | null = null;
beforeEach(() => {
  window.history.replaceState(null, "", "/");
  setTokens();
  container = document.createElement("div");
  document.body.append(container);
});
afterEach(() => {
  handle?.unmount();
  handle = null;
  container.remove();
});

const settle = async (): Promise<void> => {
  await handle?.ready;
  for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
};
const mount = (ctx: WidgetMountContext): FaHandle => {
  handle = mountFa(container, ctx);
  return handle;
};
const q = <T extends HTMLElement = HTMLElement>(sel: string, root: ParentNode = container): T => {
  const el = root.querySelector<T>(sel);
  if (el === null) throw new Error(`missing ${sel}`);
  return el;
};
const headers = (): string[] => [...container.querySelectorAll(".ui-table__th")].map((th) => th.textContent ?? "");
const rowCells = (id: string): string[] => [...q(`.ui-table__row[data-key="${id}"]`).querySelectorAll(".ui-table__td")].map((td) => td.textContent ?? "");
const cellEl = (id: string, i: number): HTMLElement => q(`.ui-table__row[data-key="${id}"] .ui-table__td:nth-child(${i + 2}) .fa__v`);
const state = (): string => q(".fa").dataset["state"] ?? "";
const leadText = (): string => q(".ui-empty .ui-statement__lead").textContent ?? "";
const seg = (role: string, label: string): HTMLButtonElement => {
  const b = [...container.querySelectorAll<HTMLButtonElement>(`[data-role="${role}"] .ui-seg__item`)].find((x) => x.textContent === label);
  if (b === undefined) throw new Error(`no ${label}`);
  return b;
};

// ------------------------------------------------------------------------------------------ model

describe("FA model (pure)", () => {
  it("decodes the long form into rows per line and columns per period, oldest first", () => {
    const t = decodeStatement(buf(statementRows(ANNUAL, INCOME).reverse()));
    expect(t.periods.map((p) => p.label)).toEqual(["FY2021", "FY2022", "FY2023", "FY2024", "FY2025"]);
    expect(t.lines.map((l) => l.id)).toEqual(["revenue", "net_income", "eps_diluted", "diluted_shares"]);
    expect(t.currency).toBe("USD");
    expect(t.latestKnownAtUtc).toBe("2025-11-01T20:30:00Z");
    expect(t.lines[3]?.cells[2]).toBeNull();
  });

  it("units: currency and shares in millions with one decimal, per-share values with two", () => {
    const t = decodeStatement(buf(statementRows(ANNUAL, INCOME)));
    const [rev, ni, eps, shares] = t.lines;
    expect(formatFaValue(rev?.cells[3] as never)).toBe("391,035.0");
    expect(formatFaValue(ni?.cells[4] as never)).toBe("−1,250.5");
    expect(formatFaValue(eps?.cells[3] as never)).toBe("6.08");
    expect(formatFaValue(shares?.cells[3] as never)).toBe("15,408.1");
    expect(unitKind("USD/shares")).toBe("per_share");
    expect(unitKind("BRL")).toBe("currency");
    expect(unitKind("shares")).toBe("shares");
    expect(unitCaption(t)).toBe("USD millions · per share in USD · shares in millions · latest known values (as restated)");
  });

  it("a reported cell's tooltip carries form, vintage and known_at; a derived one its formula", () => {
    const t = decodeStatement(buf(statementRows(ANNUAL, INCOME)));
    const rev = t.lines[0];
    const p = t.periods[3];
    if (rev === undefined || p === undefined || rev.cells[3] === null || rev.cells[3] === undefined) throw new Error("fixture");
    const tip = cellTooltip(rev, p, rev.cells[3]);
    expect(tip).toContain("Revenue · FY2024 (period end 2024-09-28)");
    expect(tip).toContain("391,035,000,000 USD");
    expect(tip).toContain(`10-K · vintage ${ACC(3)}`);
    expect(tip).toContain("Known at 2024-11-01T20:30:00Z (filing acceptance time)");
    const cf = decodeStatement(buf(statementRows(QUARTERS, QUARTERLY_CF, "10-Q")));
    const line = cf.lines[0];
    const q4 = cf.periods[1];
    if (line === undefined || q4 === undefined || line.cells[1] === null || line.cells[1] === undefined) throw new Error("fixture");
    const dtip = cellTooltip(line, q4, line.cells[1]);
    expect(dtip).toContain("Derived: FY2025 − 9M FY2025");
    expect(dtip).toContain(`Inputs derived(${ACC(1)}|${ACC(0)})`);
    expect(dtip).not.toContain("10-Q");
  });
});

// ------------------------------------------------------------------------------------------ widget

describe("FA widget", () => {
  it("renders the statement from an Arrow fixture: rows = lines, columns = periods (newest right)", async () => {
    const h = liveHub();
    const { host } = fakeHost(container);
    const ctx = makeCtx(h.hub);
    mount(ctx);
    await settle();
    expect(state()).toBe("table");
    expect(headers()).toEqual(["", "FY2021", "FY2022", "FY2023", "FY2024", "FY2025"]);
    expect(rowCells("revenue")).toEqual(["Revenue", "365,817.0", "394,328.0", "383,285.0", "391,035.0", "416,161.0"]);
    expect(rowCells("eps_diluted")).toEqual(["EPS, diluted", "5.61", "6.11", "6.13", "6.08", "7.46"]);
    expect(rowCells("diluted_shares")[3]).toBe("—");
    expect(q(".fa__cap").textContent).toContain("USD millions");
    expect(h.reads[0]?.params).toEqual({ statement: "income", freq: "annual", periods: "5" });
    expect(h.reads[0]?.key).toBe(FIGI);
    expect(Number.isFinite(Date.parse(h.reads[0]?.asOfUtc ?? ""))).toBe(true);
    // D5 freshness: filings are end-of-period data (`*`) with the latest known_at.
    expect(ctx.onFreshnessChange).toHaveBeenLastCalledWith({ code: "*", sourceProvider: "sec_edgar", updatedAtUtc: "2025-11-01T20:30:00Z" });
    expect(host.setHelp).toHaveBeenCalled();
  });

  it("asks the host to sync once on mount and re-reads on completed", async () => {
    const h = liveHub({ sync: () => Promise.resolve({ state: "completed" }) });
    mount(makeCtx(h.hub));
    await settle();
    expect(h.syncs).toEqual([{ args: { figi: FIGI, ticker: "AAPL", exchange: "US", force: false } }]);
    expect(h.reads.length).toBe(2);
  });

  it("toggles statement and frequency, re-reading with the matching params", async () => {
    const h = liveHub({
      read: (st, fr) => (st === "cash_flow" && fr === "quarterly" ? buf(statementRows(QUARTERS, QUARTERLY_CF, "10-Q")) : buf(statementRows(ANNUAL, INCOME))),
    });
    mount(makeCtx(h.hub));
    await settle();
    seg("statement", "Cash flow").click();
    await settle();
    expect(h.reads.at(-1)?.params).toEqual({ statement: "cash_flow", freq: "annual", periods: "5" });
    seg("freq", "Quarterly").click();
    await settle();
    expect(h.reads.at(-1)?.params).toEqual({ statement: "cash_flow", freq: "quarterly", periods: "8" });
    expect(headers()).toEqual(["", "Q3 FY2025", "Q4 FY2025", "Q1 FY2026"]);
    seg("statement", "Balance").click();
    await settle();
    expect(h.reads.at(-1)?.params).toEqual({ statement: "balance", freq: "quarterly", periods: "8" });
  });

  it("the history selector re-reads with 10 / all periods and follows the frequency", async () => {
    const h = liveHub();
    mount(makeCtx(h.hub));
    await settle();
    expect([...container.querySelectorAll('[data-role="span"] .ui-seg__item')].map((b) => b.textContent)).toEqual(["5Y", "10Y", "All"]);
    seg("span", "10Y").click();
    await settle();
    expect(h.reads.at(-1)?.params["periods"]).toBe("10");
    seg("span", "All").click();
    await settle();
    expect(h.reads.at(-1)?.params["periods"]).toBe("all");
    seg("freq", "Quarterly").click();
    await settle();
    expect(h.reads.at(-1)?.params["periods"]).toBe("all");
    expect([...container.querySelectorAll('[data-role="span"] .ui-seg__item')].map((b) => b.textContent)).toEqual(["8Q", "16Q", "All"]);
  });

  it("cells carry D5 tooltips; derived cells are italic with their formula", async () => {
    const h = liveHub({ read: () => buf(statementRows(QUARTERS, QUARTERLY_CF, "10-Q")) });
    mount(makeCtx(h.hub));
    await settle();
    const reported = cellEl("cfo", 2);
    expect(reported.classList.contains("is-derived")).toBe(false);
    expect(reported.dataset["provenance"]).toContain(`10-Q · vintage ${ACC(2)}`);
    expect(reported.dataset["provenance"]).toContain("Known at 2026-11-01T20:30:00Z");
    const q4 = cellEl("cfo", 1);
    expect(q4.classList.contains("is-derived")).toBe(true);
    expect(q4.dataset["provenance"]).toContain("Derived: FY2025 − 9M FY2025");
    expect(q4.dataset["tip"]).toBe(q4.dataset["provenance"]);
    // The derived style is italic (jsdom loads no CSS: check the rule itself).
    const fs = await import("node:fs");
    const css = fs.readFileSync("src/widgets/core/fa/fa.css", "utf8");
    expect(css).toMatch(/\.fa__v\.is-derived\s*\{[^}]*font-style:\s*italic/);
  });

  it("labels Brazilian periods 2024 / 3T24 and captions BRL millions", async () => {
    const lines: LineSpec[] = [{ id: "revenue", label: "Revenue", unit: "BRL", values: [123_456e6, 121_000e6, 490_829e6] }];
    const h = liveHub({ read: () => buf(statementRows(BR_PERIODS, lines, "ITR")) });
    const ctx = makeCtx(h.hub, { symbolDisplay: "PETR4 B3" });
    mount(ctx);
    await settle();
    expect(headers()).toEqual(["", "2T24", "3T24", "2024"]);
    expect(q(".fa__cap").textContent).toMatch(/^BRL millions/);
    expect(ctx.onFreshnessChange).toHaveBeenLastCalledWith(expect.objectContaining({ sourceProvider: "cvm_dados_abertos" }));
  });

  it("header clicks never re-sort the statement", async () => {
    mount(makeCtx(liveHub().hub));
    await settle();
    const before = [...container.querySelectorAll(".ui-table__row")].map((r) => (r as HTMLElement).dataset["key"]);
    q<HTMLElement>('.ui-table__th[data-col="p4"]').click();
    const after = [...container.querySelectorAll(".ui-table__row")].map((r) => (r as HTMLElement).dataset["key"]);
    expect(after).toEqual(before);
  });

  it("exports the shown statement as CSV", async () => {
    const h = liveHub();
    const host = fakeHost(container);
    mount(makeCtx(h.hub));
    await settle();
    const handler = host.exportHandler();
    if (handler === undefined) throw new Error("no export");
    const res = await handler("csv");
    const lines = String(res.data).trimEnd().split("\n");
    expect(lines[0]).toBe("line,FY2021,FY2022,FY2023,FY2024,FY2025");
    expect(lines[1]).toBe("Revenue,365817.0,394328.0,383285.0,391035.0,416161.0");
    expect(lines[2]).toBe("Net income,94680.0,99803.0,96995.0,93736.0,-1250.5");
    expect(res.filename).toBe("FA-AAPL-income-annual.csv");
  });
});

describe("FA empty states", () => {
  const notSynced = { kind: "not_ready", detail: { component: "fundamentals" } };

  it("no security selected", async () => {
    mount(makeCtx(liveHub().hub, { canonicalFigi: undefined as unknown as string }));
    await settle();
    expect(leadText()).toBe(NO_SECURITY_LEAD);
  });

  it("unsupported layout (banks, insurers, IFRS filers)", async () => {
    const h = liveHub({
      read: () => Promise.reject({ kind: "invalid_argument", detail: { field: "issuer", reason: "UNSUPPORTED_LAYOUT" } }),
      sync: () => Promise.resolve({ state: "completed" }),
    });
    mount(makeCtx(h.hub, { symbolDisplay: "JPM US" }));
    await settle();
    expect(state()).toBe("unsupported");
    expect(leadText()).toBe(UNSUPPORTED_LEAD);
    expect(leadText()).toBe("Statement layout not supported for this issuer.");
  });

  it.each([
    ["vault locked", { kind: "vault_locked" }, "Vault locked.", "Unlock it in KEYS to fetch filings."],
    ["SEC contact missing", { kind: "host", detail: { code: "MISSING_CREDENTIAL" } }, "Add your SEC contact in KEYS.", "SEC filings need a contact name and email."],
    ["host offline", { kind: "host", detail: { code: "HOST_RESTARTED" } }, "Data host offline.", "Showing stored filings only."],
    [
      "SEC contact rejected",
      { kind: "credential_rejected", detail: { reason: "contact email is a placeholder" } },
      "Your SEC contact was rejected: contact email is a placeholder.",
      "Fix it in KEYS.",
    ],
  ])("%s, with nothing stored, shows the sync failure", async (_name, err, lead, rest) => {
    const h = liveHub({ read: () => Promise.reject(notSynced), sync: () => Promise.reject(err) });
    mount(makeCtx(h.hub));
    await settle();
    expect(state()).toBe("sync-error");
    expect(leadText()).toBe(lead);
    expect(q(".ui-empty .ui-statement").textContent).toBe(`${lead} ${rest}`);
    expect(container.textContent).not.toContain("MISSING_CREDENTIAL");
  });

  it("a failed sync over stored filings keeps the table and names the failure", async () => {
    const h = liveHub({ sync: () => Promise.reject({ kind: "host", detail: { code: "MISSING_CREDENTIAL" } }) });
    mount(makeCtx(h.hub));
    await settle();
    expect(state()).toBe("table");
    expect(q(".fa__note .ui-statement__lead").textContent).toBe("Add your SEC contact in KEYS.");
  });

  it("not synced yet: 'fetching' while the sync runs, then the table after the re-read", async () => {
    let release: (v: unknown) => void = () => undefined;
    const pending = new Promise((r) => {
      release = r;
    });
    const h = liveHub({
      read: (_s, _f, n) => (n === 0 ? Promise.reject(notSynced) : buf(statementRows(ANNUAL, INCOME))),
      sync: () => pending,
    });
    mount(makeCtx(h.hub));
    for (let i = 0; i < 10; i++) await new Promise((r) => setTimeout(r, 0));
    expect(state()).toBe("syncing");
    expect(leadText()).toBe(SYNCING_LEAD);
    release({ state: "completed" });
    await settle();
    expect(state()).toBe("table");
  });

  it("not synced yet and no sync possible (frozen demo workspace)", async () => {
    window.history.replaceState(null, "", "/?demo=1");
    const h = liveHub({ read: () => Promise.reject(notSynced) });
    mount(makeCtx(h.hub));
    await settle();
    expect(h.syncs).toHaveLength(0);
    expect(state()).toBe("not-synced");
    expect(leadText()).toBe(NOT_SYNCED_LEAD);
  });
});

describe("FA history span and the known-at lines", () => {
  const base = {
    value: 1,
    unit: "BRL",
    form: "DFP",
    vintageId: "v1",
    knownAtUtc: "2026-12-09T18:47:00Z",
    knownAtBasis: "capture_time",
    sourcePublishedUtc: null as string | null,
    formula: null,
    derived: false,
  };
  const line = { id: "revenue", label: "Revenue", cells: [] };
  const period = { label: "2024", fiscalYear: 2024, fiscalPeriod: "FY", periodEnd: "2024-12-31" };

  it("maps the span to the periods request and its labels", () => {
    expect(spanPeriods("annual", "default")).toBe("5");
    expect(spanPeriods("annual", "more")).toBe("10");
    expect(spanPeriods("quarterly", "more")).toBe("16");
    expect(spanPeriods("quarterly", "all")).toBe("all");
    expect(spanItems("annual").map((i) => i.label)).toEqual(["5Y", "10Y", "All"]);
    expect(spanItems("quarterly").map((i) => i.label)).toEqual(["8Q", "16Q", "All"]);
  });

  it("shows the source publication and Sentinel's capture on separate lines when both are stored", () => {
    const tip = cellTooltip(line, period, { ...base, sourcePublishedUtc: "2025-03-20T03:00:00Z" });
    expect(tip).toContain("Published by CVM: 2025-03-20T03:00:00Z\nIn Sentinel since: 2026-12-09T18:47:00Z");
    expect(tip).not.toContain("Known at");
  });

  it("labels a capture-only time as Sentinel's, never as the source's", () => {
    const tip = cellTooltip(line, period, base);
    expect(tip).toContain("In Sentinel since: 2026-12-09T18:47:00Z");
    expect(tip).not.toContain("Published by");
  });

  it("keeps the plain Known at line for a source-instant cell", () => {
    const tip = cellTooltip(line, period, { ...base, form: "10-K", knownAtBasis: "source_instant", sourcePublishedUtc: "2026-12-09T18:47:00Z" });
    expect(tip).toContain("Known at 2026-12-09T18:47:00Z (filing acceptance time)");
  });
});
