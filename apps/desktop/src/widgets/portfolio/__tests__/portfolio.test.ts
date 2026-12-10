// @vitest-environment jsdom
// Portfolio pack (batch R): registrations, the `portfolio.board` request each panel sends, the drawing of the
// host's facts / tables / notes, the edit forms' `portfolio.write` requests and the refresh poll. Synthetic
// answers shaped like `crates/sentinel-core/src/portfolio_wire.rs` (the `company.data` answer shape).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import type { PortfolioAnswer, PortfolioApi, PortfolioBoardReq, PortfolioWriteReq } from "../api";
import { createPortfolioApi } from "../api";
import { JOURNAL_PUT, LEDGER_ADD, LEDGER_REVERSE, SLEEVE_PUT, SPECS, UDF_DEFINE, UDF_SET, WIDGET_REGISTRATIONS } from "../index";
import { mountPortfolioWith, parseMembers, parseNum, REFRESH_POLL_MS } from "../panel";

const NOW = Date.parse("2026-12-10T15:00:00Z");
const CTX = { key: "", today: "2026-12-10" };

function hub(): DataHubClient {
  return {
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: () => Promise.reject(new Error("no commands")),
    queryArrowBatch: () => Promise.reject(new Error("down")),
  } as unknown as DataHubClient;
}

function ctxOf(code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return { panelId: "p1", commandCode: code, invokedCode: code, tickerGroup: "none", dataHub: hub(), onFreshnessChange: vi.fn(), onNavigateSymbol: vi.fn(), openFunction: vi.fn(), ...extra };
}

function answer(over: Partial<PortfolioAnswer> = {}): PortfolioAnswer {
  return {
    kind: "port",
    refreshing: false,
    source: { state: "live", reason: null, source: "brapi + manual", personal_use: false, known_at: "2026-12-10T14:55:00Z" },
    title: "Portfolio",
    facts: [{ label: "Market value", value: "BRL 4,612.00" }],
    notes: ["Prices: brapi Pro (B3)."],
    tables: [
      {
        name: "positions",
        title: "Positions",
        columns: [
          { key: "ticker", label: "Ticker", format: "text" },
          { key: "qty", label: "Qty", format: "num" },
          { key: "weight", label: "Weight", format: "pct" },
        ],
        rows: [["PETR4", 150, 0.25]],
      },
    ],
    ...over,
  };
}

function fakeApi(answers: PortfolioAnswer[]): PortfolioApi & { reqs: PortfolioBoardReq[]; writes: PortfolioWriteReq[] } {
  const reqs: PortfolioBoardReq[] = [];
  const writes: PortfolioWriteReq[] = [];
  let i = 0;
  return {
    reqs,
    writes,
    board: (r) => {
      reqs.push(r);
      const a = answers[Math.min(i, answers.length - 1)];
      i += 1;
      return a === undefined ? Promise.reject(new Error("none")) : Promise.resolve(a);
    },
    write: (w) => {
      writes.push(w);
      return Promise.resolve({ id: "000000000001", count: 1 });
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

afterEach(() => {
  host.remove();
  vi.useRealTimers();
});

describe("registrations", () => {
  it("registers the nine batch R panels as end-of-day panels", () => {
    const codes = WIDGET_REGISTRATIONS.flatMap((r) => r.codes).sort();
    expect(codes).toEqual(["ALOC", "JRNL", "LOOK", "PLAN", "PORT", "RMSI", "RMST", "UDF", "VTGT"]);
    for (const r of WIDGET_REGISTRATIONS) expect(r.freshnessMode).toBe("eod");
    expect(WIDGET_REGISTRATIONS.find((r) => r.codes[0] === "RMST")?.supportedAssetClasses).toEqual(["EQ"]);
  });

  it("sends both ops through the utility bridge", async () => {
    const call = vi.fn().mockResolvedValueOnce(JSON.stringify(answer())).mockResolvedValueOnce(JSON.stringify({ id: "7", count: 1 }));
    const api = createPortfolioApi(call as never);
    const a = await api.board({ board: "port", key: "", params: {}, as_of: "2026-12-10T15:00:00Z" });
    expect(a.title).toBe("Portfolio");
    expect(call).toHaveBeenCalledWith("host_utility_call", { op: "portfolio.board", payloadJson: expect.stringContaining('"board":"port"') });
    const w = await api.write({ action: "ledger_reverse", id: 7 });
    expect(w.id).toBe("7");
    expect(call).toHaveBeenLastCalledWith("host_utility_call", { op: "portfolio.write", payloadJson: '{"action":"ledger_reverse","id":7}' });
  });
});

describe("helpers and forms", () => {
  it("parses Brazilian and English numbers and sleeve members", () => {
    expect(parseNum("30,50")).toBe(30.5);
    expect(parseNum("1.234,5")).toBe(1234.5);
    expect(parseNum("1,234.5")).toBe(1234.5);
    expect(parseNum("")).toBeUndefined();
    expect(parseNum("abc")).toBeUndefined();
    expect(parseMembers("petr4:50 ITUB4")).toEqual([{ ticker: "PETR4", weight_pct: 50 }, { ticker: "ITUB4" }]);
  });

  it("shapes ledger lines and refuses incomplete ones", () => {
    expect(LEDGER_ADD.build({ kind: "BUY", trade_date: "2026-01-05", ticker: "petr4", qty: "100", price: "30,50", amount: "", account: "", currency: "", note: "" }, CTX)).toEqual({
      action: "ledger_add",
      entry: { kind: "BUY", trade_date: "2026-01-05", ticker: "PETR4", qty: 100, price: 30.5 },
    });
    expect(LEDGER_ADD.build({ kind: "DEPOSIT", trade_date: "2026-01-02", amount: "20.000,00" }, CTX)).toEqual({
      action: "ledger_add",
      entry: { kind: "DEPOSIT", trade_date: "2026-01-02", amount: 20000 },
    });
    expect(typeof LEDGER_ADD.build({ kind: "BUY", trade_date: "2026-01-05", ticker: "PETR4", qty: "100" }, CTX)).toBe("string");
    expect(typeof LEDGER_ADD.build({ kind: "FEE", trade_date: "2026-01-05" }, CTX)).toBe("string");
    expect(LEDGER_REVERSE.build({ id: "12", note: "" }, CTX)).toEqual({ action: "ledger_reverse", id: 12 });
    expect(typeof LEDGER_REVERSE.build({ id: "x" }, CTX)).toBe("string");
  });

  it("shapes fields, notes and sleeves", () => {
    expect(UDF_SET.build({ ticker: "", field: "ud_moat", value: "" }, { key: "VALE3", today: "2026-12-10" })).toEqual({ action: "udf_set", ticker: "VALE3", field: "UD_MOAT" });
    expect(UDF_DEFINE.build({ field: "ud_moat", label: "Moat", kind: "enum", options: "wide narrow", description: "" }, CTX)).toEqual({
      action: "udf_define",
      def: { field: "UD_MOAT", label: "Moat", kind: "enum", options: ["WIDE", "NARROW"] },
    });
    expect(typeof UDF_DEFINE.build({ field: "MOAT", label: "Moat", kind: "text" }, CTX)).toBe("string");
    expect(JOURNAL_PUT.build({ date: "2026-12-01", kind: "THESIS", ticker: "petr4", title: "Story", tags: "oil, div", id: "", body: "b" }, CTX)).toEqual({
      action: "journal_put",
      doc: { date: "2026-12-01", kind: "THESIS", ticker: "PETR4", title: "Story", body: "b", tags: ["oil", "div"] },
    });
    expect(SLEEVE_PUT.build({ name: "Equity", target_pct: "60", band_pct: "5", method: "FIXED", members: "PETR4:50 ITUB4:50", asset_class: "", id: "" }, CTX)).toEqual({
      action: "sleeve_put",
      doc: { name: "Equity", target_pct: 60, band_pct: 5, method: "FIXED", members: [{ ticker: "PETR4", weight_pct: 50 }, { ticker: "ITUB4", weight_pct: 50 }] },
    });
    expect(typeof SLEEVE_PUT.build({ name: "Equity", target_pct: "60", method: "FIXED", members: "PETR4" }, CTX)).toBe("string");
  });
});

describe("panel", () => {
  it("asks for its board and draws facts, tables and notes", async () => {
    const api = fakeApi([answer()]);
    const ctx = ctxOf("PORT");
    const p = mountPortfolioWith(host, ctx, api, SPECS["PORT"]!, { now: () => NOW });
    await settle();
    expect(api.reqs[0]).toEqual({ board: "port", key: "", params: {}, as_of: "2026-12-10T15:00:00.000Z" });
    const text = host.textContent ?? "";
    expect(text).toContain("BRL 4,612.00");
    expect(text).toContain("PETR4");
    expect(text).toContain("25.00%");
    expect(text).toContain("Prices: brapi Pro (B3).");
    expect(ctx.onFreshnessChange).toHaveBeenCalledWith(expect.objectContaining({ code: "*", sourceProvider: "brapi + manual" }));
    p.unmount();
    expect(host.textContent).toBe("");
  });

  it("switches PORT to the ledger view", async () => {
    const api = fakeApi([answer()]);
    const p = mountPortfolioWith(host, ctxOf("PORT"), api, SPECS["PORT"]!, { now: () => NOW });
    await settle();
    [...host.querySelectorAll<HTMLElement>("[data-id]")].find((b) => b.dataset["id"] === "ledger")?.click();
    await settle();
    expect(api.reqs[1]?.board).toBe("ledger");
    p.unmount();
  });

  it("sends a form's write and redraws", async () => {
    const api = fakeApi([answer()]);
    const p = mountPortfolioWith(host, ctxOf("PORT"), api, SPECS["PORT"]!, { now: () => NOW });
    await settle();
    const form = host.querySelector<HTMLElement>('[data-form="ledger_add"]')!;
    const inputs = [...form.querySelectorAll<HTMLInputElement>("input")];
    const byTitle = (t: string): HTMLInputElement => inputs.find((i) => i.title === t)!;
    expect(byTitle("Date").value).toBe("2026-12-10");
    byTitle("Ticker").value = "petr4";
    byTitle("Quantity").value = "100";
    byTitle("Price").value = "30,50";
    form.querySelector<HTMLButtonElement>("button")!.click();
    await settle();
    expect(api.writes[0]).toEqual({ action: "ledger_add", entry: { kind: "BUY", trade_date: "2026-12-10", ticker: "PETR4", qty: 100, price: 30.5 } });
    expect(api.reqs).toHaveLength(2);
    expect(form.textContent).toContain("Saved");
    expect(byTitle("Ticker").value).toBe("");
    // an incomplete line is not sent
    byTitle("Ticker").value = "PETR4";
    form.querySelector<HTMLButtonElement>("button")!.click();
    await settle();
    expect(api.writes).toHaveLength(1);
    expect(form.textContent).toContain("needs a quantity");
    p.unmount();
  });

  it("sends parameters and a typed list", async () => {
    const api = fakeApi([answer({ kind: "vtgt" })]);
    const p = mountPortfolioWith(host, ctxOf("VTGT"), api, SPECS["VTGT"]!, { now: () => NOW });
    await settle();
    expect(api.reqs[0]?.params).toEqual({ model: "garch", method: "ivol", window: "1y", lot: "auto" });
    const key = host.querySelector<HTMLInputElement>(".pf-key")!;
    key.value = "petr4 vale3";
    key.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
    await settle();
    expect(api.reqs[1]?.key).toBe("PETR4 VALE3");
    p.unmount();
  });

  it("RMST needs a ticker and follows the linked security", async () => {
    const api = fakeApi([answer({ kind: "rmst" })]);
    const empty = mountPortfolioWith(host, ctxOf("RMST"), api, SPECS["RMST"]!, { now: () => NOW });
    await settle();
    expect(api.reqs).toHaveLength(0);
    expect(host.textContent).toContain("needs a ticker");
    empty.unmount();
    const p = mountPortfolioWith(host, ctxOf("RMST", { symbolDisplay: "PETR4 B3" }), api, SPECS["RMST"]!, { now: () => NOW });
    await settle();
    expect(api.reqs[0]?.key).toBe("PETR4");
    p.unmount();
  });

  it("asks again shortly while the host is fetching, and says when there is nothing yet", async () => {
    vi.useFakeTimers();
    const pending = answer({ refreshing: true, facts: [], tables: [], source: { state: "pending", reason: null, source: null, personal_use: false, known_at: null } });
    const api = fakeApi([pending, answer({ facts: [], tables: [], notes: ["Empty ledger: add lines below."] })]);
    const p = mountPortfolioWith(host, ctxOf("ALOC"), api, SPECS["ALOC"]!, { now: () => NOW });
    await settle();
    expect(host.textContent).toContain("loading");
    await vi.advanceTimersByTimeAsync(REFRESH_POLL_MS);
    await settle();
    expect(api.reqs).toHaveLength(2);
    expect(host.textContent).toContain("Empty ledger: add lines below.");
    p.unmount();
  });
});
