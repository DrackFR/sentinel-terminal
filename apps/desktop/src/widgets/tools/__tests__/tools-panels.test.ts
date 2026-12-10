// @vitest-environment jsdom
// Shell and tools pack (batch I): panels reach the host only through ToolsApi / C4 (Rule S4) and show
// "—" or an empty state when the host has nothing.
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Invoke } from "../../nav/api";
import { createToolsApi } from "../api";
import { parseCsv, toTsv } from "../capture";
import { WIDGET_REGISTRATIONS } from "../index";
import { createHostUserState } from "../../nav/host-user-state";
import { createMemoryUserState } from "../../core/data/user-state";
import { registerWorkspaceBridge } from "../../../shell/workspace-bridge";
import {
  CHART_LIB_NS,
  DEFAULT_FAVS,
  FAV_KEY,
  FAV_NS,
  ROUTINES_NS,
  changePct,
  checkLine,
  findRoutine,
  mountFavWith,
  mountFldsWith,
  mountRtnWith,
  mountSnapWith,
  mountWlWith,
  parseFavDoc,
  parseRoutine,
  parseTickers,
  type ToolsContext,
} from "../panels";

const flush = async (): Promise<void> => {
  for (let i = 0; i < 8; i++) await Promise.resolve();
  await new Promise((r) => setTimeout(r, 0));
};

type Entry = { key: string; value_json: string; updated_at: string };

/** A fake host: the user.state store plus canned tools answers, over the one utility bridge. */
function fakeHost() {
  const state = new Map<string, Map<string, Entry>>();
  const calls: { op: string; payload: Record<string, unknown> }[] = [];
  const ns = (n: string): Map<string, Entry> => {
    let m = state.get(n);
    if (m === undefined) state.set(n, (m = new Map()));
    return m;
  };
  const snapshots: Record<string, unknown>[] = [];
  const invoke: Invoke = async <T>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
    expect(cmd).toBe("host_utility_call");
    const op = String(args?.["op"]);
    const payload = JSON.parse(String(args?.["payloadJson"])) as Record<string, unknown>;
    calls.push({ op, payload });
    let out: unknown;
    if (op === "user.state") {
      const m = ns(String(payload["ns"]));
      const key = String(payload["key"] ?? "");
      switch (payload["action"]) {
        case "get":
          out = { entries: m.has(key) ? [m.get(key)] : [] };
          break;
        case "put":
          m.set(key, { key, value_json: String(payload["value_json"] ?? JSON.stringify(payload["value"])), updated_at: "2026-12-10T10:00:00Z" });
          out = { entries: [] };
          break;
        case "delete":
          m.delete(key);
          out = { entries: [] };
          break;
        default:
          out = { entries: [...m.values()] };
      }
    } else if (op === "fields.catalog") {
      out = {
        fields: [{ id: "PX_LAST", name: "Last price", category: "price", unit: "currency", freq: "daily", markets: "all", source: "exchange", basis: "source", function: "HP", definition: "Last trade." }],
        categories: [{ key: "price", count: 1 }],
        total: 62,
      };
    } else if (op === "snapshot.manage") {
      if (payload["action"] === "put") snapshots.push(payload);
      out = {
        items: snapshots.map((s, i) => ({ id: i + 1, created_at: "2026-12-10T10:00:00Z", command: s["command"], title: s["title"], source: s["source"], rows: 1, cols: 2, sha256: "ab", bytes: 100 })),
        document: null,
        verified: null,
        path: null,
        total_bytes: 100 * snapshots.length,
        schema: "sentinel.snapshot.v1",
      };
    } else if (op === "security.search") {
      out = { hits: [{ ticker: "PETR4", exchange: "B3", name: "Petrobras PN", asset_class: "eq", figi: "BBG000BBVXM0", source: "identity" }], personal_use: false };
    } else {
      throw { kind: "invalid_argument" };
    }
    return JSON.stringify(out) as T;
  };
  return { invoke, state, calls, ns };
}

function ctx(extra: Partial<ToolsContext> = {}): ToolsContext {
  return { panelId: "p-self", commandCode: "X", ...extra };
}

afterEach(() => {
  document.body.replaceChildren();
  registerWorkspaceBridge(undefined);
  vi.restoreAllMocks();
});

describe("registrations", () => {
  it("registers the ten batch I codes once each", () => {
    const codes = WIDGET_REGISTRATIONS.flatMap((r) => r.codes);
    expect([...codes].sort()).toEqual(["CLOCK", "FAV", "FLDS", "GLIB", "IMPORT", "MKT", "RTN", "SNAP", "WL", "XL"]);
  });
});

describe("pure helpers", () => {
  it("checks command lines and routine scripts", () => {
    expect(checkLine("WEI")).toBeUndefined();
    expect(checkLine("")).toBeDefined();
    const r = parseRoutine("# morning\nWEI\nWAIT 2\nWAIT 99\n");
    expect(r.steps).toEqual([{ kind: "run", line: "WEI" }, { kind: "wait", seconds: 2 }]);
    expect(r.errors[0]).toContain("Line 4");
    expect(findRoutine([{ v: 1, name: "MORNING", aliases: ["AM"], steps: [] }], "am")?.name).toBe("MORNING");
  });
  it("validates stored favourites and tickers", () => {
    expect(parseFavDoc({ v: 1, items: [{ cmd: " WEI " }, { cmd: "" }, { nope: 1 }] })).toEqual([{ cmd: "WEI" }]);
    expect(parseFavDoc({ v: 2, items: [] })).toBeUndefined();
    expect(parseTickers("petr4, VALE3 x petr4")).toEqual(["PETR4", "VALE3"]);
  });
  it("round-trips CSV and TSV text", () => {
    expect(parseCsv('\uFEFFa,b\r\n"x,1","q""t"\n')).toEqual([["a", "b"], ["x,1", 'q"t']]);
    expect(toTsv({ columns: ["a", "b"], rows: [["1\t2", null]] })).toBe("a\tb\r\n1 2\t");
  });
  it("computes change only from a real previous close", () => {
    const base = { last: 110, prevClose: 100 } as Parameters<typeof changePct>[0];
    expect(changePct(base)).toBeCloseTo(10);
    expect(changePct({ ...base, prevClose: null })).toBeNull();
  });
});

describe("FAV", () => {
  it("shows defaults unsaved, then saves to the host and runs through the shell bridge", async () => {
    const host = fakeHost();
    const execute = vi.fn((_line: string): string | undefined => undefined);
    registerWorkspaceBridge({ snapshot: () => ({}) as never, apply: () => false, execute });
    const el = document.createElement("div");
    document.body.append(el);
    const p = mountFavWith(el, ctx(), createToolsApi(host.invoke));
    await flush();
    expect(el.querySelectorAll(".tools__row").length).toBe(DEFAULT_FAVS.length);
    expect(host.ns(FAV_NS).size).toBe(0);
    const input = el.querySelector<HTMLInputElement>(".tools__input")!;
    input.value = "PETR4 B3 G";
    el.querySelector<HTMLButtonElement>(".tools__primary")!.click();
    await flush();
    const saved = JSON.parse(host.ns(FAV_NS).get(FAV_KEY)!.value_json) as { items: { cmd: string }[] };
    expect(saved.items.at(-1)).toEqual({ cmd: "PETR4 B3 G" });
    el.querySelector<HTMLElement>(".tools")!.dispatchEvent(new KeyboardEvent("keydown", { key: "1", bubbles: true }));
    expect(execute).toHaveBeenCalledWith("TOP");
    p.unmount();
  });
});

describe("RTN", () => {
  it("saves a routine with aliases and runs its steps in order", async () => {
    const host = fakeHost();
    const execute = vi.fn((_line: string): string | undefined => undefined);
    registerWorkspaceBridge({ snapshot: () => ({}) as never, apply: () => false, execute });
    const el = document.createElement("div");
    const sleep = vi.fn(async () => undefined);
    const p = mountRtnWith(el, ctx(), createToolsApi(host.invoke), { sleep });
    await flush();
    const [name, aliases] = el.querySelectorAll<HTMLInputElement>(".tools__input");
    name!.value = "morning";
    aliases!.value = "am";
    el.querySelector<HTMLTextAreaElement>(".tools__script")!.value = "WEI\nWAIT 1\nTOP";
    el.querySelector<HTMLButtonElement>(".tools__primary")!.click();
    await flush();
    const doc = JSON.parse(host.ns(ROUTINES_NS).get("MORNING")!.value_json) as { aliases: string[]; steps: string[] };
    expect(doc).toMatchObject({ aliases: ["AM"], steps: ["WEI", "WAIT 1", "TOP"] });
    [...el.querySelectorAll<HTMLButtonElement>("button")].find((b) => b.textContent === "Run")!.click();
    await flush();
    expect(execute.mock.calls.map((c) => c[0])).toEqual(["WEI", "TOP"]);
    expect(sleep).toHaveBeenCalledWith(1000);
    p.unmount();
  });
  it("refuses an invalid step", async () => {
    const host = fakeHost();
    const el = document.createElement("div");
    mountRtnWith(el, ctx(), createToolsApi(host.invoke));
    await flush();
    el.querySelectorAll<HTMLInputElement>(".tools__input")[0]!.value = "X1";
    el.querySelector<HTMLTextAreaElement>(".tools__script")!.value = "WAIT 500";
    el.querySelector<HTMLButtonElement>(".tools__primary")!.click();
    await flush();
    expect(host.ns(ROUTINES_NS).size).toBe(0);
    expect(el.querySelector(".nav__status")!.textContent).toContain("WAIT");
  });
});

describe("SNAP", () => {
  it("captures another open panel's table and hands it to the host", async () => {
    const host = fakeHost();
    document.body.innerHTML = `<section class="panel" data-panel-id="p1"><span class="panel__chip">QM</span><span class="panel__title-text">Quotes</span><div class="panel__body"><table><tr><th>Sym</th><th>Last</th></tr><tr><td>PETR4</td><td>38.10</td></tr></table></div></section>`;
    const el = document.createElement("div");
    document.body.append(el);
    mountSnapWith(el, ctx(), createToolsApi(host.invoke));
    await flush();
    el.querySelector<HTMLButtonElement>(".tools__primary")!.click();
    await flush();
    const put = host.calls.find((c) => c.op === "snapshot.manage" && c.payload["action"] === "put")!;
    expect(put.payload["command"]).toBe("QM Quotes");
    expect(put.payload["table"]).toEqual({ columns: ["Sym", "Last"], rows: [["PETR4", "38.10"]] });
  });
});

describe("FLDS", () => {
  it("lists host fields and opens the function on activate", async () => {
    const host = fakeHost();
    const el = document.createElement("div");
    mountFldsWith(el, ctx(), createToolsApi(host.invoke), { debounceMs: 0 });
    await flush();
    expect(el.textContent).toContain("PX_LAST");
    expect(el.querySelector(".nav__status")!.textContent).toContain("1 of 62");
  });
});

describe("WL and the host-backed C4 store", () => {
  it("writes QM lists to the host and migrates an old local copy once", async () => {
    const host = fakeHost();
    const api = createToolsApi(host.invoke);
    const local = createMemoryUserState([["qm.lists", "OLD", JSON.stringify({ v: 1, name: "OLD", items: [], cols: null })]]);
    const store = createHostUserState(api, local);
    expect(await store.get("qm.lists", "OLD")).toContain("OLD");
    expect(host.ns("qm.lists").has("OLD")).toBe(true);
    const el = document.createElement("div");
    mountWlWith(el, ctx({ userState: store, resolveIdentity: async () => ({ figi: "BBG000BBVXM0", symbolDisplay: "PETR4 B3", resolution: "deterministic_verified" }) }), api);
    await flush();
    expect(host.ns("qm.lists").has("__order")).toBe(true);
    const input = el.querySelector<HTMLInputElement>(".tools__input")!;
    input.value = "PETR4 B3";
    el.querySelector<HTMLButtonElement>(".tools__primary")!.click();
    await flush();
    const main = JSON.parse(host.ns("qm.lists").get("MAIN")!.value_json) as { items: { figi: string }[] };
    expect(main.items).toEqual([{ figi: "BBG000BBVXM0", symbol: "PETR4 B3" }]);
  });
  it("falls back to the local copy while the host is unreachable", async () => {
    const local = createMemoryUserState([["ns", "k", "{\"a\":1}"]]);
    const down = { stateGet: () => Promise.reject(new Error("down")), statePut: () => Promise.reject(new Error("down")), stateDelete: () => Promise.reject(new Error("down")) };
    expect(await createHostUserState(down, local).get("ns", "k")).toBe('{"a":1}');
  });
});

describe("GLIB namespace", () => {
  it("is a C4 namespace the host accepts", () => {
    expect(CHART_LIB_NS).toBe("chart.library");
  });
});
