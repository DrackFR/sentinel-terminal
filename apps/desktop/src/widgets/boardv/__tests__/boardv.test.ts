// @vitest-environment jsdom
// Batch V board pack (PersonalBB parity, maps, trade and pricers): registrations, the `board.<board>` requests each panel sends, host
// values and notes on screen, honest statements for missing keys and personal use, drill-down, unmount. Synthetic
// buffers only (made-up numbers; no vendor payloads).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { DataHubClient, UserStateStore, WidgetMountContext } from "../../../registry/contracts";
import { encodeTable, type ColumnSpec } from "../../monitors/data/arrow";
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
      try {
        return Promise.resolve(serve(q));
      } catch (e) {
        return Promise.reject(e);
      }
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
function mount(ctx: WidgetMountContext): { unmount(): void; setVisible(v: boolean): void } {
  const reg = WIDGET_REGISTRATIONS.find((r) => r.codes.includes(ctx.commandCode));
  if (reg === undefined) throw new Error("no registration");
  return reg.mount(host, ctx);
}
const text = (): string => host.textContent ?? "";

beforeEach(() => {
  vi.spyOn(Date, "now").mockReturnValue(NOW_MS);
  host = document.createElement("div");
  document.body.append(host);
});
afterEach(() => {
  host.remove();
  vi.restoreAllMocks();
});

function memoryState(initial: Record<string, string> = {}): UserStateStore & { data: Record<string, string> } {
  const data: Record<string, string> = { ...initial };
  return {
    data,
    get: (ns, key) => Promise.resolve(data[`${ns}/${key}`]),
    put: (ns, key, json) => {
      data[`${ns}/${key}`] = json;
      return Promise.resolve();
    },
    delete: (ns, key) => {
      delete data[`${ns}/${key}`];
      return Promise.resolve();
    },
  };
}

const buttonNamed = (label: string): HTMLButtonElement | undefined =>
  [...host.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent?.trim() === label);

describe("batch V pack", () => {
  it("registers the batch-V codes", () => {
    expect(WIDGET_REGISTRATIONS.flatMap((r) => r.codes)).toEqual(["YASQ", "CDSW", "SWPM", "TRAN", "GEO", "MAP", "TV"]);
  });

  it("YASQ asks for the LTN on the default curve and shows the host's value and flows", async () => {
    const hub = hubOf((q) =>
      buf(
        [
          { name: "date", type: "utf8", values: ["2030-01-02"] },
          { name: "du", type: "f64", values: [771] },
          { name: "amount", type: "f64", values: [1000] },
          { name: "pv", type: "f64", values: [679.12] },
        ],
        live("b3_swap", { kind: "LTN", z_spread_bp: "50.00", theoretical_ytm: "13.5000", curve: "PRE (B3 DI × pré swaps)" }, ["flows", "curve"], q.params["table"] ?? "flows"),
      ),
    );
    const p = mount(ctxOf(hub, "YASQ"));
    await settle();
    expect(hub.queries[0]?.dataset).toBe("board.yasq");
    expect(hub.queries[0]?.key).toBe("LTN");
    expect(hub.queries[0]?.params).toMatchObject({ table: "flows" });
    expect(text()).toContain("50.00");
    expect(text()).toContain("DU");
    expect(text()).toContain("PRE (B3 DI × pré swaps)");
    p.unmount();
  });

  it("CDSW and SWPM send their trade defaults", async () => {
    const hub = hubOf((q) => buf([], live("fred_alfred", { par_spread_bp: "150.00", pv: "0.00" }, [q.params["table"] ?? ""], q.params["table"] ?? "")));
    const a = mount(ctxOf(hub, "CDSW"));
    await settle();
    expect(hub.queries[0]?.params).toMatchObject({ table: "years", side: "BUY", tenor: "5", coupon_bp: "100" });
    expect(text()).toContain("150.00");
    a.unmount();
    const b = mount(ctxOf(hub, "SWPM"));
    await settle();
    const q = hub.queries.find((x) => x.dataset === "board.swpm");
    expect(q?.key).toBe("DIPRE");
    expect(q?.params).toMatchObject({ table: "flows", side: "PAY" });
    b.unmount();
  });

  it("TRAN opens a filing at CVM in the browser", async () => {
    const hub = hubOf(() =>
      buf(
        [
          { name: "filed", type: "utf8", values: ["2026-11-06"] },
          { name: "subject", type: "utf8", values: ["Transcrição da teleconferência 3T26"] },
          { name: "match", type: "utf8", values: ["explicit"] },
          { name: "link", type: "utf8", values: ["https://www.rad.cvm.gov.br/doc/1"] },
        ],
        live("cvm_ipe", { filings: "1", explicit: "1" }, ["filings"], "filings"),
      ),
    );
    const openExternalUrl = vi.fn();
    const p = mount(ctxOf(hub, "TRAN", { openExternalUrl }));
    await settle();
    expect(hub.queries[0]?.key).toBe("PETR4");
    expect(text()).toContain("Transcrição");
    const row = host.querySelector<HTMLElement>(".ui-table__row") ?? host.querySelector<HTMLElement>("[data-key='0']");
    row?.dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));
    expect(openExternalUrl).toHaveBeenCalledWith("https://www.rad.cvm.gov.br/doc/1");
    p.unmount();
  });

  it("GEO and MAP render the host's tables", async () => {
    const hub = hubOf((q) =>
      q.dataset === "board.geo"
        ? buf(
            [
              { name: "seen", type: "utf8", values: ["2026-12-10T12:00:00Z"] },
              { name: "title", type: "utf8", values: ["Border clash reported"] },
              { name: "url", type: "utf8", values: ["https://news.example/a"] },
            ],
            live("gdelt", { theme: "Geopolitical risk", tone_7d: "-3.00" }, ["headlines", "timeline"], "headlines"),
          )
        : buf(
            [
              { name: "id", type: "utf8", values: ["chokepoint1"] },
              { name: "name", type: "utf8", values: ["Canal A"] },
              { name: "avg7", type: "f64", values: [60] },
              { name: "chg_pct", type: "f64", values: [20] },
            ],
            live("imf_portwatch", { chokepoints: "1", latest: "2026-12-03" }, ["points", "history"], "points"),
          ),
    );
    const g = mount(ctxOf(hub, "GEO"));
    await settle();
    expect(hub.queries[0]?.key).toBe("*");
    expect(text()).toContain("Border clash reported");
    expect(text()).toContain("-3.00");
    g.unmount();
    const m = mount(ctxOf(hub, "MAP"));
    await settle();
    expect(text()).toContain("Canal A");
    expect(text()).toContain("2026-12-03");
    m.unmount();
  });

  it("TV resolves a saved YouTube channel through the host and opens the live video", async () => {
    const state = memoryState({ "tv/channels": JSON.stringify([{ id: "a", name: "News", kind: "ytchannel", link: "https://www.youtube.com/@NewsLive" }]) });
    const hub = hubOf((q) => {
      expect(q.dataset).toBe("board.tv");
      return buf([], live("youtube", { status: "live", video_id: "Ab3_dEf-hIj", title: "News Live 24/7", channel_url: "https://www.youtube.com/@NewsLive" }, [], "", true));
    });
    const openExternalUrl = vi.fn();
    const p = mount(ctxOf(hub, "TV", { userState: state, openExternalUrl }));
    await settle();
    expect(hub.queries[0]?.key).toBe("NewsLive");
    expect(text()).toContain("News Live 24/7");
    expect(text()).toContain("live");
    buttonNamed("Watch in browser")?.click();
    expect(openExternalUrl).toHaveBeenCalledWith("https://www.youtube.com/watch?v=Ab3_dEf-hIj");
    p.unmount();
    expect(host.children).toHaveLength(0);
  });

  it("TV says when personal use is off, and saves channels host-side", async () => {
    const state = memoryState();
    const hub = hubOf(() => buf([], meta({ state: "unavailable", reason: "NO_SOURCE", source: "youtube", personal_use: true, refreshing: false, notes: {}, tables: [] })));
    const p = mount(ctxOf(hub, "TV", { userState: state }));
    await settle();
    expect(text()).toContain("No channels yet");
    buttonNamed("Manage channels")?.click();
    buttonNamed("Add channel")?.click();
    const inputs = host.querySelectorAll<HTMLInputElement>("input");
    const [name, link] = [inputs[0], inputs[1]];
    if (name === undefined || link === undefined) throw new Error("no inputs");
    name.value = "Sky";
    name.dispatchEvent(new Event("input", { bubbles: true }));
    link.value = "@SkyNews";
    link.dispatchEvent(new Event("input", { bubbles: true }));
    buttonNamed("Save")?.click();
    await settle();
    expect(JSON.parse(state.data["tv/channels"] ?? "[]")).toMatchObject([{ name: "Sky", kind: "ytchannel", link: "@SkyNews" }]);
    expect(hub.queries[0]?.key).toBe("SkyNews");
    expect(text()).toContain("personal-use source, switched off in SET");
    p.unmount();
  });
});
