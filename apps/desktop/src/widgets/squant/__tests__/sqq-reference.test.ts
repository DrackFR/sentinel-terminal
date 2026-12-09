// @vitest-environment jsdom
// SPEC-0016 §4.10 / §7 M1 SQQ Reference: search over the registry and field catalog responses (an
// injected function appears without code change) with bounded work per keystroke, detail pane
// (signature, parameters, PIT, gated datasets with availability, examples), Open in Builder loads
// the example into a Builder, Copy writes the clipboard, and fields list unit/PIT/adjustment/params.
import { afterEach, describe, expect, it, vi } from "vitest";
import { createDemoSquantClient } from "../demo/client";
import type { FunctionEntry, FunctionsRegistry } from "../shared/dto";
import type { SquantClient } from "../shared/squant-client";
import type { SqqEnv, SqqReferenceMount } from "../sqq/api";
import { mountSqqBuilder } from "../sqq/builder";
import { mountSqqReference } from "../sqq/reference";
import { until } from "./helpers";

const AS_OF = "2026-12-07T21:00:00Z";
const EXTRA_FN: FunctionEntry = {
  name: "ts.demo_extra",
  namespace: "ts",
  axis: "time",
  params: [
    { name: "x", type: "num", required: true, default: null, doc: "Input series." },
    { name: "w", type: "window", required: true, default: null, doc: "Trailing window." },
  ],
  returns: "f64",
  alias_of: null,
  aliases: [],
  datasets: [],
  pit: "Window values as known at each evaluation date.",
  doc: "Injected fixture reducer proving the panels read the registry response.",
  examples: [{ sqq: "ts.demo_extra(px.close, 5B)", doc: "Fixture example." }],
};

function clientWithExtra(): SquantClient {
  const base = createDemoSquantClient({ stepMs: 0 });
  return {
    async control<T>(op: string, payload: unknown): Promise<T> {
      const res = await base.control<unknown>(op, payload);
      if (op !== "catalog.functions") return res as T;
      const reg = res as FunctionsRegistry;
      return { ...reg, entries: [...reg.entries, EXTRA_FN].sort((a, b) => (a.name < b.name ? -1 : 1)) } as T;
    },
    arrow: (op, payload) => base.arrow(op, payload),
    events: (fn) => base.events(fn),
  };
}

function env(client: SquantClient, openInBuilder: (t: string) => void = () => undefined): SqqEnv & { refs: string[] } {
  const refs: string[] = [];
  return { client, demo: true, refs, projectId: () => "p1", defaultAsOf: () => AS_OF, openInBuilder, openReference: (n) => refs.push(n) };
}

async function mount(client: SquantClient = clientWithExtra(), openInBuilder?: (t: string) => void): Promise<{ r: SqqReferenceMount; host: HTMLElement }> {
  const host = document.createElement("div");
  document.body.append(host);
  const r = mountSqqReference(host, env(client, openInBuilder));
  await until(() => host.querySelector(".sqqr__list .ui-table") !== null);
  return { r, host };
}

const listKeys = (host: HTMLElement): string[] => [...host.querySelectorAll<HTMLElement>(".sqqr__list .ui-table__row")].map((r) => r.dataset["key"] ?? "");
const detail = (host: HTMLElement): HTMLElement => host.querySelector(".sqqr__detail") as HTMLElement;

// Search budget (SPEC-0016 §5: 16 ms per keystroke) as work-done bounds (A1.1 P-6; the timing proxy
// is perf/studio.perf.test.ts): per keystroke the list renders at most the kit's row window whatever
// the number of matches, builds DOM only for those rows, and reuses its table within a mode.
/** Rows the result list may render per keystroke (the kit DataTable windows above this many). */
const REFERENCE_ROW_WINDOW = 100;
/** Elements created per rendered result row (row, cells, chip) … */
const REFERENCE_CREATES_PER_ROW = 10;
/** … plus this many per keystroke (tabs, count, empty state). */
const REFERENCE_CREATES_FIXED = 40;
const KEYSTROKE_WORDS = ["ts.avg", "zscore by sector", "known_at", "fa.revenue", "volatility", "rolling", "market cap", "options.nulls", "point in time", "xs.wav", "estimate", "universe members", "drawdown", "a"];
const KEYSTROKES: string[] = [];
while (KEYSTROKES.length < 200) for (const w of KEYSTROKE_WORDS) for (let i = 1; i <= w.length && KEYSTROKES.length < 200; i += 1) KEYSTROKES.push(w.slice(0, i));

afterEach(() => {
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

describe("SQQ Reference (SPEC-0016 §4.10)", () => {
  it("lists the registry response: an injected function is searchable without code change", async () => {
    const { r, host } = await mount();
    expect(host.querySelector('[data-sq-panel="sqq-reference"]')).not.toBeNull();
    expect(host.querySelector(".sqqr__count")?.textContent).toBe("137 functions · 48 fields");
    r.search("demo_extra");
    expect(listKeys(host)).toEqual(["ts.demo_extra"]);
    // Result rows carry the namespace chip (kit code chip), name, axis and returns.
    const row = host.querySelector('.sqqr__list .ui-table__row[data-key="ts.demo_extra"]') as HTMLElement;
    expect(row.querySelector(".ui-chip--code")?.textContent).toBe("ts");
    expect([...row.querySelectorAll(".ui-table__td")].map((c) => c.textContent)).toEqual(["ts", "ts.demo_extra", "time", "f64"]);
  });

  it("prefix + token search over name, namespace and doc ranks exact names first", async () => {
    const { r, host } = await mount();
    r.search("zscore");
    expect(listKeys(host).slice(0, 2)).toEqual(["zscore", "xs.zscore"]);
    r.search("ts.av");
    expect(listKeys(host)[0]).toBe("ts.avg");
    r.search("cross median");
    expect(listKeys(host)).toContain("xs.median");
    r.search("qqqzzz");
    expect(host.querySelector(".sqqr__list")?.textContent).toContain("No match.");
    // A field-only query switches to the Fields section.
    r.search("eps_diluted");
    expect(host.querySelector('[role="tab"][aria-selected="true"]')?.textContent).toMatch(/^Fields/);
    expect(listKeys(host)).toContain("fa.eps_diluted");
  });

  it("detail pane shows signature, parameters, PIT statement, gated datasets with availability and examples", async () => {
    const { r, host } = await mount();
    r.show("holdings");
    const d = detail(host);
    expect(d.querySelector(".sqqr__title")?.textContent).toBe("holdings");
    expect(d.querySelector(".sqqr__sig")?.textContent).toBe("holdings(holder: string [, at: dbound]) → universe");
    expect([...d.querySelectorAll(".sqqr__params .ui-table__row")].map((x) => x.getAttribute("data-key"))).toEqual(["holder", "at"]);
    expect(d.querySelector(".sqqr__pit")?.textContent).toMatch(/report_date/);
    const ds = [...d.querySelectorAll<HTMLElement>(".sqqr__dataset")].map((x) => `${x.dataset["dataset"]}:${x.querySelector(".sq-badge")?.textContent}`);
    expect(ds).toEqual(["holdings_pit:demo data only", "portfolios:demo data only"]);
    expect(d.querySelectorAll(".sqqr__example").length).toBeGreaterThanOrEqual(1);
    // Highlighted example code (spans, no innerHTML).
    expect(d.querySelector(".sqqr__example .sqq-tok--stage")?.textContent).toBe("universe");
    // Alias links navigate.
    r.show("xs.zscore");
    const alias = [...detail(host).querySelectorAll<HTMLElement>(".sqqr__chips .ui-chip")].find((c) => c.textContent === "zscore") as HTMLElement;
    alias.click();
    expect(detail(host).querySelector(".sqqr__title")?.textContent).toBe("zscore");
    expect(detail(host).textContent).toContain("Alias of");
  });

  it("Open in Builder loads the example into the Builder (bare expressions wrapped with the default as_of)", async () => {
    const bHost = document.createElement("div");
    document.body.append(bHost);
    const client = clientWithExtra();
    const builder = mountSqqBuilder(bHost, env(client));
    await until(() => bHost.querySelector(".sqqb-card") !== null);
    const { r, host } = await mount(client, (t) => builder.load(t));
    r.show("ts.avg");
    (detail(host).querySelector('[data-act="open-in-builder"]') as HTMLButtonElement).click();
    expect(builder.text()).toBe(`universe members("IDX:DEMO50")\n| select x = ts.avg(px.close, 20B)\n| as_of ${AS_OF}`);
    // A full-query example is loaded verbatim (normalised by the Builder).
    r.show("as_of");
    (detail(host).querySelector('[data-act="open-in-builder"]') as HTMLButtonElement).click();
    expect(builder.text()).toBe(`universe members("IDX:DEMO50")\n| select c = px.close\n| as_of ${AS_OF} pit fixed adjust split_adjusted`);
    builder.unmount();
  });

  it("Copy writes the example to the clipboard (write only)", async () => {
    const write = vi.fn(() => Promise.resolve());
    Object.defineProperty(navigator, "clipboard", { value: { writeText: write }, configurable: true });
    const { r, host } = await mount();
    r.show("ts.std");
    (detail(host).querySelector('[data-act="copy"]') as HTMLButtonElement).click();
    expect(write).toHaveBeenCalledWith("ts.std(px.return, 63B)");
    await until(() => detail(host).querySelector(".sqqr__copied")?.textContent === "Copied");
  });

  it("fields section lists unit, PIT semantics, adjustment sensitivity, params and docs", async () => {
    const { r, host } = await mount();
    r.show("fa.revenue");
    expect(host.querySelector('[role="tab"][aria-selected="true"]')?.textContent).toMatch(/^Fields/);
    const d = detail(host);
    const kv = [...d.querySelectorAll(".ui-kv__key")].map((k) => `${k.textContent}=${k.nextElementSibling?.textContent}`);
    expect(kv).toEqual(["Unit=currency", "PIT semantics=Bitemporal", "Adjustment=Not sensitive", "Period model=actual", "Dataset=fundamentals_pit"]);
    expect([...d.querySelectorAll(".sqqr__params .ui-table__row")].map((x) => x.getAttribute("data-key"))).toEqual(["period", "offset", "fiscal", "year_end", "calendarize"]);
    expect(d.querySelector(".sqqr__doc")?.textContent).toMatch(/revenue/i);
    r.show("px.close");
    expect(detail(host).textContent).toContain("Sensitive: needs adjust");
    r.show("est.eps");
    expect(detail(host).querySelector(".sqqr__dataset .sq-badge")?.textContent).toBe("demo data only");
    // Metadata chips link to the accessor entries.
    [...detail(host).querySelectorAll<HTMLElement>(".sqqr__chips .ui-chip")].find((c) => c.textContent === ".known_at")?.click();
    expect(detail(host).querySelector(".sqqr__title")?.textContent).toBe(".known_at");
  });

  it("show() before the catalog arrives is applied on load; unknown names fall back to a search", async () => {
    const host = document.createElement("div");
    document.body.append(host);
    const r = mountSqqReference(host, env(clientWithExtra()));
    r.show("ts.beta");
    await until(() => detail(host).querySelector(".sqqr__title") !== null);
    expect(detail(host).querySelector(".sqqr__title")?.textContent).toBe("ts.beta");
    r.show("rolling_m");
    expect((host.querySelector(".sqqr__search input") as HTMLInputElement).value).toBe("rolling_m");
    expect(listKeys(host)).toEqual(["rolling_max", "rolling_mean", "rolling_min"]);
    r.unmount();
    expect(host.childElementCount).toBe(0);
  });

  it(`Reference search: ${KEYSTROKES.length} keystrokes, each rendering ≤ ${REFERENCE_ROW_WINDOW} rows with ≤ ${REFERENCE_CREATES_PER_ROW} elements per row`, async () => {
    const { r, host } = await mount();
    expect(KEYSTROKES.length).toBe(200);
    const create = vi.spyOn(document, "createElement");
    let largest = 0;
    let lastTable: Element | null = null;
    let lastMode = "";
    for (const q of KEYSTROKES) {
      create.mockClear();
      r.search(q);
      const rows = host.querySelectorAll(".sqqr__list .ui-table__row, .sqqr__list .ui-table__group").length;
      const matches = Number(/^(\d+) matches$/.exec(host.querySelector(".sqqr__count")?.textContent ?? "")?.[1] ?? 0);
      largest = Math.max(largest, matches);
      expect(rows, q).toBeLessThanOrEqual(REFERENCE_ROW_WINDOW);
      expect(create.mock.calls.length, q).toBeLessThanOrEqual(REFERENCE_CREATES_PER_ROW * rows + REFERENCE_CREATES_FIXED);
      // Same section and search mode → the same table instance gets new rows (no remount).
      const table = host.querySelector(".sqqr__list .ui-table");
      const mode = `${host.querySelector('[role="tab"][aria-selected="true"]')?.textContent?.split(" ")[0] ?? ""}`;
      if (table !== null && lastTable !== null && mode === lastMode) expect(table, q).toBe(lastTable);
      lastTable = table;
      lastMode = mode;
    }
    // The sequence includes a query with more matches than the window (so windowing is exercised).
    expect(largest).toBeGreaterThan(REFERENCE_ROW_WINDOW);
    // Browsing the whole registry (empty query) is windowed too.
    create.mockClear();
    r.search("");
    expect(host.querySelectorAll(".sqqr__list .ui-table__row, .sqqr__list .ui-table__group").length).toBeLessThanOrEqual(REFERENCE_ROW_WINDOW);
    create.mockRestore();
    r.unmount();
  });
});
