// @vitest-environment jsdom
// CRYP, TOP/N and CENB widgets (SPEC-0021 A4): DEMO adapter fallback with the "Demo data" badge, host rows
// with honest "—", the requests they send, keyboard handling, unmount. Synthetic buffers only.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable } from "../data/arrow";
import { CRYP_INSTRUMENTS } from "../data/universes/cryp";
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

/** The host before batch B: every dataset query is an unsupported kind, so the DEMO adapter answers. */
const demoHub = (): ReturnType<typeof hubOf> => hubOf(() => Promise.reject(new Error("unknown arrow query kind")));

function ctxOf(hub: DataHubClient, code: string, extra: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return {
    panelId: "p1",
    commandCode: code,
    invokedCode: code,
    tickerGroup: "none",
    dataHub: hub,
    onFreshnessChange: vi.fn(),
    onNavigateSymbol: vi.fn(),
    openFunction: vi.fn(),
    openExternalUrl: vi.fn(),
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

const press = (target: HTMLElement, k: string): KeyboardEvent => {
  const ev = new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true });
  target.dispatchEvent(ev);
  return ev;
};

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

describe("batch-B registrations", () => {
  it("registers CRYP, TOP/N and CENB as global widgets", () => {
    const byCode = (c: string) => WIDGET_REGISTRATIONS.find((r) => r.codes.includes(c));
    expect(byCode("CRYP")?.freshnessMode).toBe("live");
    expect(byCode("TOP")).toBe(byCode("N"));
    expect(byCode("CENB")?.freshnessMode).toBe("eod");
    for (const c of ["CRYP", "TOP", "CENB"]) expect(byCode(c)?.supportedAssetClasses).toEqual([]);
  });
});

describe("CRYP", () => {
  it("falls back to the DEMO adapter, badges it and computes the index header", async () => {
    const ctx = ctxOf(demoHub(), "CRYP");
    const w = mount(ctx, host);
    await settle();
    expect(host.textContent).toContain("Sentinel Crypto 10");
    expect(host.textContent).toContain("COINS 15");
    expect(host.textContent).toContain("FUTURES 6");
    expect(host.textContent).toContain("Demo data");
    expect(host.querySelector(".mon-cryp__last")?.textContent).not.toBe("—");
    expect(ctx.onFreshnessChange).toHaveBeenCalledWith(expect.objectContaining({ sourceProvider: "demo" }));
    w.unmount();
    expect(host.childElementCount).toBe(0);
  });

  it("shows — for a venue row the host cannot fill, and asks for 15m, 1d bars and crypto news", async () => {
    const ids = CRYP_INSTRUMENTS.map((i) => i.id);
    const hub = hubOf((q) => {
      if (q.dataset === "crypto.snapshot")
        return Promise.resolve(
          encodeTable([
            { name: "instrument", type: "utf8", values: ids },
            { name: "kind", type: "utf8", values: CRYP_INSTRUMENTS.map((i) => (i.section === "coins" ? "coin" : "perp")) },
            { name: "state", type: "utf8", values: ids.map(() => "unavailable") },
            { name: "reason", type: "utf8", values: ids.map(() => "UPSTREAM") },
            { name: "last", type: "f64", values: ids.map(() => null) },
            { name: "refreshing", type: "bool", values: ids.map(() => false) },
          ]),
        );
      return Promise.resolve(encodeTable([{ name: "instrument", type: "utf8", values: [] }]));
    });
    const ctx = ctxOf(hub, "CRYP");
    const w = mount(ctx, host);
    await settle();
    expect(host.textContent).not.toContain("Demo data");
    expect(host.querySelector(".mon-cryp__last")?.textContent).toBe("—");
    expect(hub.queries.map((q) => [q.dataset, q.key, q.params["interval"] ?? q.params["limit"] ?? ""])).toEqual(
      expect.arrayContaining([
        ["crypto.snapshot", "CRYP.DEFAULT", ""],
        ["crypto.bars", "CRYP.DEFAULT", "15m"],
        ["crypto.bars", "CRYP.DEFAULT", "1d"],
        ["news.backlog", "crypto", "3"],
      ]),
    );
    expect(press(host.querySelector(".mon-cryp") as HTMLElement, "d").defaultPrevented).toBe(true);
    await settle();
    expect(host.textContent).toContain("Funding 8h");
    w.unmount();
  });
});

describe("TOP / N", () => {
  it("TOP shows the DEMO feed, filters by the modifier's tab, and opens / closes the story pane", async () => {
    const ctx = ctxOf(demoHub(), "TOP", { modifier: "CRYPTO" });
    const w = mount(ctx, host);
    await settle();
    expect(host.textContent).toContain("Demo data");
    expect(host.textContent).toContain("Main feed · 3 items");
    expect(host.textContent).toContain("Stablecoin supply reaches new high");
    expect(host.textContent).not.toContain("Consumer prices rise");
    const root = host.querySelector(".mon-news") as HTMLElement;
    // Esc is not consumed while no story is open.
    expect(press(root, "Escape").defaultPrevented).toBe(false);
    // `1` selects All.
    press(root, "1");
    await settle();
    expect(host.textContent).toContain("Main feed · 12 items");
    w.unmount();
  });

  it("TOP (UI v2): ranks the rows, sets headlines in the prose role and puts at most one lead story on the highlight", async () => {
    const w = mount(ctxOf(demoHub(), "TOP"), host);
    await settle();
    const ranks = [...host.querySelectorAll(".mon-news__rank")].map((e) => e.textContent);
    expect(ranks.slice(0, 3)).toEqual(["1", "2", "3"]);
    expect(host.querySelector(".ui-table__td--prose .mon-news__headline")).not.toBeNull();
    expect(host.querySelectorAll(".mon-news__row--lead").length).toBeLessThanOrEqual(1);
    w.unmount();
  });

  it("N with a security asks for its coverage and pause holds new items", async () => {
    const hub = hubOf((q) =>
      Promise.resolve(
        q.dataset === "news.backlog"
          ? encodeTable([
              { name: "id", type: "utf8", values: ["a"] },
              { name: "published_ns", type: "i64", values: [Date.parse("2026-12-08T10:00:00Z") * 1e6] },
              { name: "source", type: "utf8", values: ["Official feed"] },
              { name: "source_class", type: "utf8", values: ["Central bank"] },
              { name: "headline", type: "utf8", values: ["Copom raises Selic rate"] },
              { name: "url", type: "utf8", values: ["https://example.org/a"] },
              { name: "tickers", type: "utf8", values: [""] },
              { name: "figis", type: "utf8", values: ["BBG000TEST01"] },
              { name: "category", type: "utf8", values: ["Central banks"] },
              { name: "export_class", type: "utf8", values: ["personal_use"] },
            ])
          : encodeTable([
              { name: "provider", type: "utf8", values: ["bcb_press"] },
              { name: "channel", type: "utf8", values: ["cb.bcb"] },
              { name: "state", type: "utf8", values: ["ok"] },
              { name: "personal_use", type: "bool", values: [true] },
              { name: "last_ok_ns", type: "ts_ns", values: [Date.parse("2026-12-08T10:00:00Z")] },
              { name: "items", type: "u32", values: [1] },
            ]),
      ),
    );
    const ctx = ctxOf(hub, "N", { canonicalFigi: "BBG000TEST01" });
    const w = mount(ctx, host);
    await settle();
    expect(hub.queries.find((q) => q.dataset === "news.backlog")?.params["coverage"]).toBe("BBG000TEST01");
    expect(host.textContent).toContain("Copom raises Selic rate");
    expect(host.textContent).toContain("Personal use");
    expect(host.querySelector(".sev-3")).not.toBeNull();
    const root = host.querySelector(".mon-news") as HTMLElement;
    press(root, " ");
    await settle();
    expect(host.textContent).toContain("Paused · 0 new");
    w.unmount();
  });
});

describe("N security news (A7)", () => {
  it("asks news.security for the panel's host symbol and merges its stories with the personal-use source", async () => {
    const statusMeta = { "sentinel.status": JSON.stringify({ state: "ok", reason: null, source: "yahoo", personal_use: true, known_at_ms: Date.parse("2026-12-08T11:00:00Z"), refreshing: false }) };
    const hub = hubOf((q) =>
      Promise.resolve(
        q.dataset === "news.security"
          ? encodeTable(
              [
                { name: "id", type: "utf8", values: ["yahoo:s1"] },
                { name: "published_ns", type: "i64", values: [Date.parse("2026-12-08T10:30:00Z") * 1e6] },
                { name: "source", type: "utf8", values: ["Example Wire"] },
                { name: "source_class", type: "utf8", values: ["Wire"] },
                { name: "headline", type: "utf8", values: ["Petrobras raises output guidance"] },
                { name: "url", type: "utf8", values: ["https://example.org/s1"] },
                { name: "tickers", type: "utf8", values: ["PETR4.SA"] },
                { name: "figis", type: "utf8", values: ["BBG000TEST01"] },
                { name: "category", type: "utf8", values: ["General"] },
                { name: "export_class", type: "utf8", values: ["personal_use"] },
              ],
              statusMeta,
            )
          : q.dataset === "news.backlog"
            ? encodeTable([
                { name: "id", type: "utf8", values: [] },
                { name: "published_ns", type: "i64", values: [] },
                { name: "headline", type: "utf8", values: [] },
              ])
            : encodeTable([
                { name: "provider", type: "utf8", values: ["bcb_press"] },
                { name: "channel", type: "utf8", values: ["cb.bcb"] },
                { name: "state", type: "utf8", values: ["ok"] },
                { name: "personal_use", type: "bool", values: [false] },
                { name: "items", type: "u32", values: [0] },
              ]),
      ),
    );
    const w = mount(ctxOf(hub, "N", { canonicalFigi: "BBG000TEST01", symbolDisplay: "PETR4 BZ" }), host);
    await settle();
    const sec = hub.queries.find((q) => q.dataset === "news.security");
    expect(sec?.key).toBe("PETR4.SA");
    expect(sec?.params["figi"]).toBe("BBG000TEST01");
    expect(host.textContent).toContain("Petrobras raises output guidance");
    expect(host.textContent).toContain("2 of 2 feeds ok");
    w.unmount();
  });

  it("TOP never asks news.security", async () => {
    const hub = demoHub();
    const w = mount(ctxOf(hub, "TOP", { symbolDisplay: "AAPL US" }), host);
    await settle();
    expect(hub.queries.some((q) => q.dataset === "news.security")).toBe(false);
    w.unmount();
  });
});

describe("CENB", () => {
  it("opens the modifier's bank on DEMO data and B cycles to the next bank", async () => {
    const hub = demoHub();
    const ctx = ctxOf(hub, "CENB", { modifier: "FED" });
    const w = mount(ctx, host);
    await settle();
    expect(host.textContent).toContain("Fed funds target range");
    expect(host.textContent).toContain("Last rate change");
    expect(host.textContent).toContain("Next decision");
    expect(host.textContent).toContain("Demo data");
    expect(host.textContent).toContain("Related functions");
    expect(hub.queries.some((q) => q.dataset === "cb.metrics" && q.key === "FED")).toBe(true);
    press(host.querySelector(".mon-cenb") as HTMLElement, "b");
    await settle();
    expect(hub.queries.some((q) => q.dataset === "cb.metrics" && q.key === "ECB")).toBe(true);
    expect(host.textContent).toContain("Deposit facility rate");
    w.unmount();
    expect(host.childElementCount).toBe(0);
  });

  it("says why the host is unavailable instead of inventing values", async () => {
    const hub = hubOf(() => Promise.reject({ kind: "host", detail: { code: "UPSTREAM" } }));
    const w = mount(ctxOf(hub, "CENB"), host);
    await settle();
    expect(host.textContent).toContain("Central bank data is unavailable.");
    w.unmount();
  });
});
