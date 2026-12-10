// @vitest-environment jsdom
// Company pack (batch M): registrations, the `company.data` request each panel sends, the drawing of the host's
// facts / tables / notes, statements, the refresh poll, the OWNN graph and the CVM section of HDS. Synthetic
// answers shaped like `crates/sentinel-core/src/company_wire.rs`.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { mountHds } from "../../equities/views";
import type { CompanyAnswer, CompanyApi, CompanyReq } from "../api";
import { createCompanyApi } from "../api";
import { SPECS, WIDGET_REGISTRATIONS } from "../index";
import { formatCell, mountCompanyWith, ownershipGraph, REFRESH_POLL_MS, symbolsOf, tickerOf } from "../panel";

const NOW = Date.parse("2026-12-09T18:00:00Z");

function hub(): DataHubClient {
  return {
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: () => Promise.reject(new Error("no commands")),
    queryArrowBatch: () => Promise.reject(Object.assign(new Error("down"), { kind: "host", detail: { code: "HOST_UNAVAILABLE" } })),
  } as unknown as DataHubClient;
}

function ctxOf(code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return { panelId: "p1", commandCode: code, invokedCode: code, tickerGroup: "none", dataHub: hub(), onFreshnessChange: vi.fn(), onNavigateSymbol: vi.fn(), openFunction: vi.fn(), ...extra };
}

function answer(over: Partial<CompanyAnswer> = {}): CompanyAnswer {
  return {
    kind: "fdmt",
    refreshing: false,
    source: { state: "live", reason: null, source: "brapi v2", personal_use: false, known_at: "2026-12-09T18:00:00Z" },
    title: "SINTETICA ALFA S.A.",
    facts: [{ label: "Sector", value: "Synthetic Energy" }],
    notes: ["Negative multiples are blank."],
    tables: [
      {
        name: "fundamentals",
        title: "Fundamentals",
        columns: [
          { key: "ticker", label: "Ticker", format: "text" },
          { key: "pe", label: "P/E", format: "mult" },
          { key: "roe", label: "ROE", format: "pct" },
          { key: "market_cap", label: "Mkt cap", format: "money" },
        ],
        rows: [
          ["PETR4", 5, 0.2, 5e11],
          ["ZZCC3", null, 0.1, 4e11],
        ],
      },
    ],
    ...over,
  };
}

function fakeApi(answers: CompanyAnswer[] | ((r: CompanyReq) => CompanyAnswer)): CompanyApi & { reqs: CompanyReq[] } {
  const reqs: CompanyReq[] = [];
  let i = 0;
  return {
    reqs,
    data: (r) => {
      reqs.push(r);
      if (typeof answers === "function") return Promise.resolve(answers(r));
      const a = answers[Math.min(i, answers.length - 1)];
      i += 1;
      return a === undefined ? Promise.reject(new Error("none")) : Promise.resolve(a);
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
  it("registers the batch M and batch O panels as end-of-day equity panels", () => {
    const codes = WIDGET_REGISTRATIONS.flatMap((r) => r.codes).sort();
    expect(codes).toEqual(["CNPJ", "COMP", "DCF", "DCFMC", "EST", "FDMT", "FFLD", "FHLD", "IDS", "INS", "MGMT", "MODL", "OWNN", "RELS", "SCORE", "SEGM", "WACC", "ERNM"].sort());
    for (const r of WIDGET_REGISTRATIONS) {
      expect(r.freshnessMode).toBe("eod");
      expect(r.supportedAssetClasses).toEqual(["EQ"]);
    }
  });

  it("sends company.data through the utility bridge", async () => {
    const call = vi.fn().mockResolvedValue(JSON.stringify(answer()));
    const api = createCompanyApi(call as never);
    const a = await api.data({ kind: "fdmt", symbols: ["PETR4"], params: {}, as_of: "2026-12-09T18:00:00Z" });
    expect(a.title).toBe("SINTETICA ALFA S.A.");
    expect(call).toHaveBeenCalledWith("host_utility_call", { op: "company.data", payloadJson: expect.stringContaining('"kind":"fdmt"') });
  });
});

describe("helpers", () => {
  it("parses symbols and formats cells by column format", () => {
    expect(tickerOf("petr4 B3")).toBe("PETR4");
    expect(symbolsOf("petr4, vale3  itub4")).toEqual(["PETR4", "VALE3", "ITUB4"]);
    expect(formatCell(null, "num")).toBe("—");
    expect(formatCell(0.125, "pct")).toBe("12.50%");
    expect(formatCell(5, "mult")).toBe("5.00x");
    expect(formatCell(true, "bool")).toBe("Yes");
    expect(formatCell("2026-05-01", "date")).toBe("2026-05-01");
  });
});

describe("panel", () => {
  it("asks for the linked ticker and draws facts, tables and notes", async () => {
    const api = fakeApi([answer()]);
    const ctx = ctxOf("FDMT", { symbolDisplay: "PETR4 B3" });
    const p = mountCompanyWith(host, ctx, api, SPECS["FDMT"]!, { now: () => NOW });
    await settle();
    expect(api.reqs[0]).toEqual({ kind: "fdmt", symbols: ["PETR4"], params: {}, as_of: "2026-12-09T18:00:00.000Z" });
    const text = host.textContent ?? "";
    expect(text).toContain("SINTETICA ALFA S.A.");
    expect(text).toContain("Synthetic Energy");
    expect(text).toContain("5.00x");
    expect(text).toContain("20.00%");
    expect(text).toContain("Negative multiples are blank.");
    expect(ctx.onFreshnessChange).toHaveBeenCalledWith(expect.objectContaining({ code: "*", sourceProvider: "brapi v2" }));
    p.unmount();
    expect(host.textContent).toBe("");
  });

  it("asks again shortly while the host is fetching", async () => {
    vi.useFakeTimers();
    const pending = answer({ refreshing: true, tables: [], facts: [], title: null, source: { state: "pending", reason: null, source: null, personal_use: false, known_at: null } });
    const api = fakeApi([pending, answer()]);
    const p = mountCompanyWith(host, ctxOf("FDMT", { symbolDisplay: "PETR4 B3" }), api, SPECS["FDMT"]!, { now: () => NOW });
    await settle();
    expect(host.textContent).toContain("loading");
    await vi.advanceTimersByTimeAsync(REFRESH_POLL_MS);
    await settle();
    expect(api.reqs).toHaveLength(2);
    expect(host.textContent).toContain("SINTETICA ALFA S.A.");
    p.unmount();
  });

  it("says a brapi key is needed", async () => {
    const missing = answer({ tables: [], facts: [], title: null, source: { state: "unavailable", reason: "MISSING_CREDENTIAL", source: null, personal_use: false, known_at: null } });
    const p = mountCompanyWith(host, ctxOf("INS", { symbolDisplay: "PETR4 B3" }), fakeApi([missing]), SPECS["INS"]!, { now: () => NOW });
    await settle();
    expect(host.textContent).toContain("needs a brapi key");
    p.unmount();
  });

  it("sends modes and choices; a market mode needs no symbol", async () => {
    const api = fakeApi(() => answer({ kind: "ownn", tables: [] , facts: [{ label: "Links", value: "0" }] }));
    const p = mountCompanyWith(host, ctxOf("OWNN"), api, SPECS["OWNN"]!, { now: () => NOW });
    await settle();
    // No linked security: a statement, no request.
    expect(api.reqs).toHaveLength(0);
    const mkt = [...host.querySelectorAll<HTMLElement>("[data-id]")].find((b) => b.dataset["id"] === "mkt");
    mkt?.click();
    await settle();
    expect(api.reqs[0]?.symbols).toEqual([]);
    expect(api.reqs[0]?.params).toEqual({ mode: "mkt", depth: "2", min: "5", pf: "false" });
    p.unmount();
  });

  it("draws the ownership network by level", () => {
    const nodes = {
      name: "nodes",
      title: "Participants",
      columns: [
        { key: "id", label: "Id", format: "text" as const },
        { key: "name", label: "Name", format: "text" as const },
        { key: "symbol", label: "Ticker", format: "text" as const },
        { key: "level", label: "Level", format: "int" as const },
        { key: "root", label: "Root", format: "bool" as const },
      ],
      rows: [
        ["c1", "SINTETICA ALFA S.A.", "PETR4", 0, true],
        ["g1", "UNIAO SINTETICA", null, -1, false],
        ["h1", "SINTETICA SUB S.A.", "ZZDD3", 1, false],
      ],
    };
    const edges = {
      name: "edges",
      title: "Links",
      columns: [
        { key: "from", label: "From", format: "text" as const },
        { key: "to", label: "To", format: "text" as const },
        { key: "total_pct", label: "Total", format: "pct" as const },
        { key: "controller", label: "Control", format: "bool" as const },
      ],
      rows: [
        ["g1", "c1", 0.366, true],
        ["c1", "h1", 0.3, false],
      ],
    };
    const svg = ownershipGraph(nodes, edges);
    expect(svg?.querySelectorAll("line")).toHaveLength(2);
    expect(svg?.querySelectorAll(".co-graph__edge--ctl")).toHaveLength(1);
    expect(svg?.querySelector(".co-graph__node--root")?.textContent).toContain("PETR4");
  });
});

describe("HDS CVM section", () => {
  it("adds the CVM controllers for a B3 listing", async () => {
    const api = fakeApi([answer({ kind: "holders", title: "SINTETICA ALFA S.A.", facts: [{ label: "Controller", value: "UNIAO SINTETICA" }], tables: [], notes: [] })]);
    const p = mountHds(host, ctxOf("HDS", { symbolDisplay: "PETR4 B3", canonicalFigi: "BBG000TEST01" }), api);
    await settle();
    expect(api.reqs[0]).toMatchObject({ kind: "holders", symbols: ["PETR4"] });
    expect(host.textContent).toContain("UNIAO SINTETICA");
    p.unmount();
  });

  it("keeps a US listing on the source's holders only", async () => {
    const api = fakeApi([answer()]);
    const p = mountHds(host, ctxOf("HDS", { symbolDisplay: "AAPL US", canonicalFigi: "BBG000TEST02" }), api);
    await settle();
    expect(api.reqs).toHaveLength(0);
    p.unmount();
  });
});
