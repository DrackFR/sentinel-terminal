// @vitest-environment jsdom
// Batch W pack (PersonalBB parity, news signals and AI tools): registrations, the `board.<board>` requests of the
// boards, and the AI panels over a fake `ai.ask` / `user.state` (no key, a key, a dry run, IB rooms with `/ask`).
// Synthetic data only.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
import type { StateEntry } from "../../nav/api";
import { AI_SPECS, mountAiWith, mountIbWith } from "../ai";
import { aiStatement, askCommand, createResearchApi, parseSymbols, roomsOf, type AiAskReq, type AiAskResp, type ResearchApi } from "../api";
import { WIDGET_REGISTRATIONS } from "../index";

const NOW_MS = Date.UTC(2026, 11, 10, 15, 0, 0);

interface Query {
  readonly dataset: string;
  readonly key: string;
  readonly params: Readonly<Record<string, string>>;
}

function hubOf(serve: (q: Query) => ArrayBuffer): DataHubClient & { queries: Query[] } {
  const queries: Query[] = [];
  return {
    queries,
    subscribeTopic: () => Promise.reject(new Error("no topics")),
    executeControlCommand: () => Promise.reject(new Error("no")),
    queryArrowBatch: (request) => {
      if (request.kind !== "dataset") return Promise.reject(new Error("kind"));
      const q = { dataset: request.dataset, key: request.key, params: request.params };
      queries.push(q);
      return Promise.resolve(serve(q));
    },
  };
}

const meta = (s: Record<string, unknown>): Record<string, string> => ({ "sentinel.status": JSON.stringify(s) });
const live = (source: string, notes: Record<string, string>, tables: string[], table: string, personal = false): Record<string, string> =>
  meta({ state: "live", reason: null, source, personal_use: personal, known_at_ms: NOW_MS, refreshing: false, notes, tables, table });
const buf = (cols: ColumnSpec[], m: Record<string, string>): ArrayBuffer => encodeTable(cols, m);

function ctxOf(hub: DataHubClient, code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return { panelId: "p1", commandCode: code, invokedCode: code, tickerGroup: "none", dataHub: hub, onFreshnessChange: vi.fn(), onNavigateSymbol: vi.fn(), openFunction: vi.fn(), ...extra };
}

async function settle(): Promise<void> {
  for (let r = 0; r < 6; r++) {
    for (let i = 0; i < 20; i++) await Promise.resolve();
    await new Promise((res) => setTimeout(res, 0));
  }
}

let host: HTMLElement;
const text = (): string => host.textContent ?? "";
function mount(ctx: WidgetMountContext): { unmount(): void } {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes(ctx.commandCode));
  if (reg === undefined) throw new Error("no registration");
  return reg.mount(host, ctx);
}

beforeEach(() => {
  vi.spyOn(Date, "now").mockReturnValue(NOW_MS);
  host = document.createElement("div");
  document.body.append(host);
});
afterEach(() => {
  host.remove();
  vi.restoreAllMocks();
});

const noHub = hubOf(() => {
  throw new Error("no board");
});

function answer(over: { [K in keyof AiAskResp]?: AiAskResp[K] | undefined } = {}): AiAskResp {
  const a: AiAskResp = {
    tool: "nask",
    configured: false,
    reason: "AI_NOT_CONFIGURED",
    text: "",
    context: [
      { n: 1, source: "news", text: "FOMC holds rates (Fed, 2026-12-10 14:00 UTC)", personal_use: false },
      { n: 2, source: "news:security", text: "ACME: Acme agrees to buy Widgetco", personal_use: true },
    ],
    answered_at: "2026-12-10T15:00:00Z",
  };
  const out: Record<string, unknown> = { ...a };
  for (const [k, v] of Object.entries(over)) {
    if (v === undefined) delete out[k];
    else out[k] = v;
  }
  return out as unknown as AiAskResp;
}

function fakeApi(reply: (req: AiAskReq) => AiAskResp, entries: StateEntry[] = []): ResearchApi & { asks: AiAskReq[]; puts: [string, string, unknown][] } {
  const asks: AiAskReq[] = [];
  const puts: [string, string, unknown][] = [];
  return {
    asks,
    puts,
    ask: (req) => {
      asks.push(req);
      return Promise.resolve(reply(req));
    },
    stateList: () => Promise.resolve(entries),
    statePut: (ns, key, value) => {
      puts.push([ns, key, JSON.parse(JSON.stringify(value)) as unknown]);
      return Promise.resolve();
    },
    stateDelete: () => Promise.resolve(),
  };
}

const click = (label: string): void => {
  const b = [...host.querySelectorAll<HTMLButtonElement>("button")].find((x) => x.textContent?.includes(label));
  if (b === undefined) throw new Error(`no button ${label}`);
  b.click();
};

describe("batch W pack", () => {
  it("registers the batch-W codes (WIDGETS stays Planned)", () => {
    expect(WIDGET_REGISTRATIONS.flatMap((r) => r.codes)).toEqual(["NSIG", "ALRT", "AIOD", "BRIEF", "BI", "NASK", "RPT", "WATCH", "IB"]);
  });

  it("NSIG ranks the watch list and drills into a ticker", async () => {
    const hub = hubOf((q) =>
      q.key === "*"
        ? buf(
            [
              { name: "ticker", type: "utf8", values: ["ACME", "VALE3"] },
              { name: "signal", type: "utf8", values: ["accelerating", ""] },
              { name: "count", type: "f64", values: [9, 1] },
              { name: "z", type: "f64", values: [3.2, -0.1] },
            ],
            live("news_backlog+yahoo", { window: "24 h", tickers: "ACME VALE3" }, ["rank", "events", "themes"], "rank", true),
          )
        : buf([{ name: "window", type: "utf8", values: ["6 h"] }, { name: "signal", type: "utf8", values: ["accelerating"] }], live("news_backlog", { window: "24 h" }, ["windows", "hourly"], "windows")),
    );
    const p = mount(ctxOf(hub, "NSIG"));
    await settle();
    expect(hub.queries[0]).toMatchObject({ dataset: "board.nsig", key: "*" });
    expect(hub.queries[0]?.params).toMatchObject({ table: "rank", window: "24", min_sources: "3" });
    expect(text()).toContain("accelerating");
    expect(text()).toContain("Personal use");
    const row = host.querySelectorAll<HTMLElement>(".ui-table__row")[0];
    row?.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    row?.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect(hub.queries.some((q) => q.key === "ACME")).toBe(true);
    p.unmount();
    expect(host.children).toHaveLength(0);
  });

  it("ALRT without the SEC contact shows the host's statement", async () => {
    const hub = hubOf(() =>
      buf(
        [
          { name: "known_at", type: "f64", values: [NOW_MS] },
          { name: "ticker", type: "utf8", values: ["PETR4"] },
          { name: "kind", type: "utf8", values: ["Fato Relevante"] },
          { name: "importance", type: "utf8", values: ["HIGH"] },
        ],
        live("cvm_ipe", { halves: "BR: 1 filings · US: needs the SEC contact (sec_edgar / user_agent)" }, ["filings", "tickers"], "filings"),
      ),
    );
    const p = mount(ctxOf(hub, "ALRT"));
    await settle();
    expect(hub.queries[0]?.params).toMatchObject({ table: "filings", market: "ALL", days: "30" });
    expect(text()).toContain("Fato Relevante");
    expect(text()).toContain("needs the SEC contact");
    expect(text()).toContain("2026-12-10 15:00 UTC");
    p.unmount();
  });

  it("AIOD, BRIEF and BI ask their boards", async () => {
    for (const [code, board, table] of [
      ["AIOD", "board.aiod", "summary"],
      ["BRIEF", "board.brief", "brief"],
      ["BI", "board.bi", "industries"],
    ] as const) {
      const hub = hubOf(() => buf([{ name: "section", type: "utf8", values: ["Need to know"] }], live("news_backlog", { method: "Assembled without AI" }, [table], table)));
      const p = mount(ctxOf(hub, code, code === "AIOD" ? { symbolDisplay: "PETR4 BZ EQUITY" } : {}));
      await settle();
      expect(hub.queries[0]?.dataset).toBe(board);
      expect(hub.queries[0]?.params["table"]).toBe(table);
      if (code === "AIOD") expect(hub.queries[0]?.key).toBe("PETR4");
      p.unmount();
    }
  });
});

describe("AI panels", () => {
  it("NASK without a key says AI not configured and shows the context", async () => {
    const api = fakeApi(() => answer());
    const p = mountAiWith(host, ctxOf(noHub, "NASK", { modifier: "What did the Fed say?" }), api, AI_SPECS.NASK);
    await settle();
    expect(api.asks[0]).toMatchObject({ tool: "nask", prompt: "What did the Fed say?", dry_run: false });
    expect(text()).toContain("AI not configured.");
    expect(text()).toContain("FOMC holds rates");
    expect(text()).toContain("Personal use");
    p.unmount();
    expect(host.children).toHaveLength(0);
  });

  it("NASK with a key shows the AI text and the provider; Context is a dry run", async () => {
    const api = fakeApi((req) =>
      req.dry_run
        ? answer({ configured: true, reason: undefined, provider: "anthropic" })
        : answer({ configured: true, reason: undefined, provider: "anthropic", model: "claude-sonnet-5-5", text: "Acme agreed to buy Widgetco [2].", input_tokens: 321, output_tokens: 12 }),
    );
    const p = mountAiWith(host, ctxOf(noHub, "NASK", { symbolDisplay: "ACME US EQUITY" }), api, AI_SPECS.NASK);
    const ta = host.querySelector<HTMLTextAreaElement>("textarea");
    if (ta === null) throw new Error("no prompt");
    ta.value = "Why is Acme in the news?";
    ta.dispatchEvent(new Event("input"));
    click("Context");
    await settle();
    expect(api.asks[0]).toMatchObject({ dry_run: true, symbols: ["ACME"] });
    expect(text()).toContain("dry run: nothing was sent");
    click("Ask");
    await settle();
    expect(api.asks[1]).toMatchObject({ dry_run: false, prompt: "Why is Acme in the news?" });
    expect(text()).toContain("Acme agreed to buy Widgetco [2].");
    expect(text()).toContain("anthropic (claude-sonnet-5-5)");
    expect(text()).toContain("Not a recommendation");
    p.unmount();
  });

  it("RPT needs a security; WATCH digests the watch list", async () => {
    const api = fakeApi((req) => answer({ tool: req.tool }));
    const rpt = mountAiWith(host, ctxOf(noHub, "RPT"), api, AI_SPECS.RPT);
    click("Write report");
    await settle();
    expect(api.asks).toHaveLength(0);
    expect(text()).toContain("Pick a security.");
    rpt.unmount();
    const watch = mountAiWith(host, ctxOf(noHub, "WATCH", { symbolDisplay: "PETR4 BZ EQUITY" }), api, AI_SPECS.WATCH);
    click("Digest new filings");
    await settle();
    expect(api.asks[0]).toMatchObject({ tool: "watch", symbols: ["PETR4"] });
    watch.unmount();
  });

  it("IB loads rooms from user state, posts messages and answers /ask in the room", async () => {
    const entries: StateEntry[] = [{ key: "room:Chats", value_json: JSON.stringify({ room: "Chats", messages: [{ at: "2026-12-10T14:00:00Z", from: "me", text: "Watching $ACME today" }] }), updated_at: "2026-12-10T14:00:00Z" }];
    const api = fakeApi(() => answer({ tool: "ib", configured: true, reason: undefined, provider: "openai", text: "The Fed held rates [1]." }), entries);
    const p = mountIbWith(host, ctxOf(noHub, "IB"), api);
    await settle();
    expect(text()).toContain("Watching $ACME today");
    const input = host.querySelector<HTMLInputElement>(".ib-compose input");
    if (input === null) throw new Error("no input");
    input.value = "/ask What is the Fed doing?";
    input.dispatchEvent(new Event("input"));
    input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
    await settle();
    expect(api.asks[0]).toMatchObject({ tool: "ib", prompt: "What is the Fed doing?" });
    expect(text()).toContain("The Fed held rates [1].");
    const last = api.puts.at(-1);
    expect(last?.[0]).toBe("ib");
    expect(last?.[1]).toBe("room:Chats");
    expect((last?.[2] as { messages: unknown[] }).messages).toHaveLength(3);
    p.unmount();
  });
});

describe("research api", () => {
  it("routes ai.ask through the utility bridge", async () => {
    const call = vi.fn((_cmd: string, _args?: Record<string, unknown>) => Promise.resolve(JSON.stringify(answer())));
    const api = createResearchApi(call as never);
    const req: AiAskReq = { tool: "nask", symbols: [], prompt: "x", dry_run: true, as_of: "2026-12-10T15:00:00Z" };
    await api.ask(req);
    expect(call).toHaveBeenCalledWith("host_utility_call", { op: "ai.ask", payloadJson: JSON.stringify(req) });
  });

  it("parses symbols, /ask and rooms; states the reasons", () => {
    expect(parseSymbols("petr4, aapl petr4 bad!")).toEqual(["PETR4", "AAPL"]);
    expect(askCommand("/ask  why?")).toBe("why?");
    expect(askCommand("hello")).toBeNull();
    expect(roomsOf([{ key: "room:B", value_json: "{bad", updated_at: "" }, { key: "room:A", value_json: '{"messages":[]}', updated_at: "" }]).map((r) => r.room)).toEqual(["A"]);
    expect(aiStatement(answer())?.lead).toBe("AI not configured.");
    expect(aiStatement(answer({ reason: "VAULT_LOCKED" }))?.lead).toContain("locked");
    expect(aiStatement(answer({ configured: true, reason: "UPSTREAM_HTTP" }))?.lead).toContain("upstream http");
    expect(aiStatement(answer({ text: "ok", reason: undefined }))).toBeNull();
  });
});
