// @vitest-environment jsdom
// Valuation pack (batch O): the overrides each panel sends, the FFLD / DCFMC pictures of the host's tables and the
// EST entry form (append-only rows: new, revision, tombstone). Synthetic answers shaped like `company_wire.rs`.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import type { CompanyAnswer, CompanyApi, CompanyReq, CompanyTable } from "../api";
import { createCompanyApi, ESTIMATES_NS } from "../api";
import { footballField, histogram, priceOf } from "../charts";
import { estimateForm, newKey, periodOf, valueOf } from "../estimate-form";
import { SPECS } from "../index";
import { mountCompanyWith } from "../panel";

const NOW = Date.parse("2026-12-09T18:00:00Z");

function ctxOf(code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return { panelId: "p1", commandCode: code, invokedCode: code, tickerGroup: "none", dataHub: {} as DataHubClient, onFreshnessChange: vi.fn(), onNavigateSymbol: vi.fn(), openFunction: vi.fn(), ...extra };
}

const bars: CompanyTable = {
  name: "bars",
  title: "Value per share by method",
  columns: [
    { key: "method", label: "Method", format: "text" },
    { key: "low", label: "Low", format: "num" },
    { key: "mid", label: "Mid", format: "num" },
    { key: "high", label: "High", format: "num" },
  ],
  rows: [
    ["DCF (WACC ±1pp, g ±0.5pp)", 30, 36, 44],
    ["52-week range", 28, null, 41],
    ["No data", null, null, null],
  ],
};

const bins: CompanyTable = {
  name: "histogram",
  title: "Distribution",
  columns: [
    { key: "low", label: "From", format: "num" },
    { key: "high", label: "To", format: "num" },
    { key: "count", label: "Draws", format: "int" },
    { key: "share", label: "Share", format: "pct" },
  ],
  rows: [
    [10, 20, 5, 0.25],
    [20, 30, 10, 0.5],
    [30, 40, 5, 0.25],
  ],
};

function answer(over: Partial<CompanyAnswer> = {}): CompanyAnswer {
  return {
    kind: "ffld",
    refreshing: false,
    source: { state: "live", reason: null, source: "brapi v2", personal_use: false, known_at: "2026-12-09T18:00:00Z" },
    title: "SINTETICA ALFA S.A.",
    facts: [{ label: "Price", value: "35.20" }],
    notes: [],
    tables: [bars],
    ...over,
  };
}

function fakeApi(a: (r: CompanyReq) => CompanyAnswer): CompanyApi & { reqs: CompanyReq[]; puts: { ns: string; key: string; value: unknown }[] } {
  const reqs: CompanyReq[] = [];
  const puts: { ns: string; key: string; value: unknown }[] = [];
  return {
    reqs,
    puts,
    data: (r) => {
      reqs.push(r);
      return Promise.resolve(a(r));
    },
    statePut: (ns, key, value) => {
      puts.push({ ns, key, value });
      return Promise.resolve();
    },
  };
}

async function settle(): Promise<void> {
  for (let i = 0; i < 40; i++) await Promise.resolve();
}

let host: HTMLElement;
beforeEach(() => {
  host = document.createElement("div");
  document.body.append(host);
});
afterEach(() => host.remove());

describe("overrides", () => {
  it("DCF sends its choices and only the filled override boxes", async () => {
    const api = fakeApi(() => answer({ kind: "dcf", tables: [], facts: [{ label: "Value per share", value: "36.00" }] }));
    const p = mountCompanyWith(host, ctxOf("DCF", { symbolDisplay: "ZZAA3 B3" }), api, SPECS["DCF"]!, { now: () => NOW });
    await settle();
    expect(api.reqs[0]).toEqual({ kind: "dcf", symbols: ["ZZAA3"], params: { years: "5", method: "gordon", mid: "1" }, as_of: "2026-12-09T18:00:00.000Z" });
    const wacc = host.querySelector<HTMLInputElement>('input[data-param="wacc"]')!;
    wacc.value = "12.5";
    wacc.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    expect(api.reqs[1]?.params).toEqual({ years: "5", method: "gordon", mid: "1", wacc: "12.5" });
    p.unmount();
  });

  it("every batch O spec asks one B3 ticker", () => {
    for (const code of ["WACC", "DCF", "DCFMC", "FFLD", "SCORE", "ERNM", "EST", "MODL"]) expect(SPECS[code]?.input).toBe("one");
  });
});

describe("charts", () => {
  it("FFLD draws a bar per method with data and the price line", async () => {
    const svg = footballField(bars, 35.2)!;
    expect(svg.querySelectorAll(".co-chart__bar")).toHaveLength(2);
    expect(svg.querySelectorAll(".co-chart__mid")).toHaveLength(1);
    expect(svg.querySelector(".co-chart__price title")?.textContent).toContain("35.20");
    const api = fakeApi(() => answer());
    const p = mountCompanyWith(host, ctxOf("FFLD", { symbolDisplay: "ZZAA3 B3" }), api, SPECS["FFLD"]!, { now: () => NOW });
    await settle();
    expect(host.querySelector(".co-ffld")).not.toBeNull();
    p.unmount();
  });

  it("DCFMC draws the histogram bins scaled to the tallest", () => {
    const svg = histogram(bins, 25)!;
    const rects = [...svg.querySelectorAll<SVGRectElement>(".co-chart__bar")];
    expect(rects).toHaveLength(3);
    expect(Number(rects[1]?.getAttribute("height"))).toBe(140);
    expect(Number(rects[0]?.getAttribute("height"))).toBe(70);
    expect(svg.querySelector(".co-chart__price")).not.toBeNull();
    expect(priceOf(answer({ facts: [{ label: "Price", value: "n/a" }] }))).toBeNull();
  });
});

describe("EST form", () => {
  it("parses periods, values and keys", () => {
    expect(periodOf("2026q1")).toBe("2026Q1");
    expect(periodOf("2026Q5")).toBeNull();
    expect(valueOf("1 234,5")).toBe(1234.5);
    expect(valueOf("1,234.5")).toBe(1234.5);
    expect(valueOf("x")).toBeNull();
    expect(newKey("ZZAA3", 0, () => 0)).toBe("ZZAA3/0-0");
  });

  it("writes a new row, a revision of the picked row and a tombstone, then reloads", async () => {
    const api = fakeApi(() => answer());
    const reload = vi.fn();
    const form = estimateForm(api, { ticker: () => "ZZAA3", reload }, () => NOW);
    host.append(form.el);
    const inputs = [...form.el.querySelectorAll("input")];
    const [period, value] = inputs;
    const [save, del] = [...form.el.querySelectorAll("button")];
    expect(del?.disabled).toBe(true);
    period!.value = "2026";
    value!.value = "1500";
    save!.click();
    await settle();
    expect(api.puts[0]).toMatchObject({ ns: ESTIMATES_NS, value: { metric: "revenue", period: "2026", value: 1500, currency: "BRL", source: "own", as_of: "2026-12-09" } });
    expect(api.puts[0]?.key.startsWith("ZZAA3/")).toBe(true);
    expect(reload).toHaveBeenCalledTimes(1);

    form.select?.("estimates", { metric: "EPS", period: "2026Q1", value: 1.2, currency: "BRL", source: "house", note: null, key: "ZZAA3/abc" });
    expect(save?.textContent).toBe("Save revision");
    value!.value = "1.4";
    save!.click();
    await settle();
    expect(api.puts[1]?.value).toMatchObject({ metric: "eps", period: "2026Q1", value: 1.4, source: "house", supersedes: "ZZAA3/abc" });

    form.select?.("estimates", { metric: "EPS", period: "2026Q1", value: 1.4, currency: "BRL", source: "house", key: "ZZAA3/def" });
    del!.click();
    await settle();
    expect(api.puts[2]?.value).toMatchObject({ metric: "eps", period: "2026Q1", value: 1.4, supersedes: "ZZAA3/def", deleted: true });
    expect(reload).toHaveBeenCalledTimes(3);
    form.destroy();
  });

  it("refuses a bad period without writing", async () => {
    const api = fakeApi(() => answer());
    const form = estimateForm(api, { ticker: () => "ZZAA3", reload: vi.fn() }, () => NOW);
    const [period, value] = [...form.el.querySelectorAll("input")];
    period!.value = "26";
    value!.value = "1";
    form.el.querySelector("button")!.click();
    await settle();
    expect(api.puts).toHaveLength(0);
    expect(form.el.textContent).toContain("Period");
  });

  it("the EST panel mounts the form above the view and a picked row fills it", async () => {
    const est: CompanyTable = {
      name: "estimates",
      title: "Estimates",
      columns: [
        { key: "metric", label: "Metric", format: "text" },
        { key: "period", label: "Period", format: "text" },
        { key: "value", label: "Value", format: "num" },
        { key: "key", label: "Id", format: "text" },
      ],
      rows: [["Net revenue", "2026", 1500, "ZZAA3/abc"]],
    };
    const api = fakeApi(() => answer({ kind: "est", tables: [est], facts: [{ label: "Estimates", value: "1" }] }));
    const p = mountCompanyWith(host, ctxOf("EST", { symbolDisplay: "ZZAA3 B3" }), api, SPECS["EST"]!, { now: () => NOW, addon: (h) => estimateForm(api, h, () => NOW) });
    await settle();
    expect(host.querySelector(".co-form")).not.toBeNull();
    host.querySelector<HTMLElement>("[data-key]")!.click();
    expect(host.querySelector(".co-form")?.textContent).toContain("Editing Net revenue 2026");
    p.unmount();
  });

  it("the API writes estimates through user.state", async () => {
    const call = vi.fn().mockResolvedValue("{}");
    await createCompanyApi(call as never).statePut!(ESTIMATES_NS, "ZZAA3/x", { a: 1 });
    expect(call).toHaveBeenCalledWith("host_utility_call", { op: "user.state", payloadJson: JSON.stringify({ action: "put", ns: "estimates", key: "ZZAA3/x", value_json: '{"a":1}' }) });
  });
});
