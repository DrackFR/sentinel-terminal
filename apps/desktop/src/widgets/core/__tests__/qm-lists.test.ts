import { describe, expect, it } from "vitest";
import type { QuoteListDocV1, ResolveIdentityFn, UserStateStore } from "../../../registry/contracts";
import {
  addItem,
  addItems,
  createListHistory,
  createListsStore,
  DEFAULT_QUOTE_KEYS,
  emptyList,
  exportJson,
  exportText,
  FIGI_RE,
  freeName,
  isFigi,
  KNOWN_COLUMN_KEYS,
  LIST_FULL_STATEMENT,
  LISTS_NS,
  MALFORMED_JSON_STATEMENT,
  NAME_STATEMENT,
  nextSort,
  normalizeName,
  ORDER_KEY,
  parseImport,
  PERFORMANCE_COLUMNS,
  perspectiveSort,
  placeKey,
  QUOTE_COLUMNS,
  QUOTE_HIDDEN_KEYS,
  refreshSymbol,
  removeItem,
  resolvePaste,
  sortRows,
  tokenize,
  visibleColumns,
  type SortState,
} from "../qm/lists";

/** Synthetic canonical FIGIs: `BCG` + 8 digits + check digit. */
function figi(i: number): string {
  return `BCG${String(i).padStart(8, "0")}${i % 10}`;
}

function median(xs: number[]): number {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)] as number;
}

function timeIt(fn: () => void, runs = 25, warmup = 10): number {
  for (let i = 0; i < warmup; i += 1) fn();
  const samples: number[] = [];
  for (let i = 0; i < runs; i += 1) {
    const t0 = performance.now();
    fn();
    samples.push(performance.now() - t0);
  }
  return median(samples);
}

describe("names", () => {
  it("trims, upper-cases and validates", () => {
    expect(normalizeName("  banks ")).toEqual({ ok: true, name: "BANKS" });
    expect(normalizeName("a-b_9")).toEqual({ ok: true, name: "A-B_9" });
    expect(normalizeName("ABCDEFGHIJKLMNOPQRST")).toEqual({ ok: true, name: "ABCDEFGHIJKLMNOPQRST" });
    for (const bad of ["", "   ", "ABCDEFGHIJKLMNOPQRSTU", "my list", "a.b", "é", "<SCRIPT>"]) {
      expect(normalizeName(bad)).toEqual({ ok: false, statement: "Use 1–20 letters, digits, - or _." });
    }
    expect(NAME_STATEMENT).toBe("Use 1–20 letters, digits, - or _.");
  });

  it("freeName vectors", () => {
    const taken = new Set(["W", "W_2", "ABCDEFGHIJKLMNOPQRST"]);
    expect(freeName("NEW", taken)).toBe("NEW");
    expect(freeName("W", taken)).toBe("W_3");
    expect(freeName("ABCDEFGHIJKLMNOPQRST", taken)).toBe("ABCDEFGHIJKLMNOPQR_2");
  });

  it("freeName shortens for longer suffixes and gives up after 499", () => {
    const base = "ABCDEFGHIJKLMNOPQRST";
    const taken = new Set([base]);
    for (let i = 2; i <= 9; i += 1) taken.add(`${base.slice(0, 18)}_${i}`);
    expect(freeName(base, taken)).toBe("ABCDEFGHIJKLMNOPQ_10");
    const all = new Set(["X"]);
    for (let i = 2; i <= 499; i += 1) all.add(`X_${i}`);
    expect(freeName("X", all)).toBeNull();
  });
});

describe("items", () => {
  it("FIGI regex accepts a valid FIGI and rejects junk", () => {
    expect(FIGI_RE.test("BBG000BLNNH6")).toBe(true);
    expect(isFigi("BBG000BLNNH6")).toBe(true);
    expect(isFigi(figi(1))).toBe(true);
    expect(isFigi("<SCRIPT>")).toBe(false);
    expect(isFigi("")).toBe(false);
    expect(isFigi("BBG000BLNNH67")).toBe(false); // 13 characters
    expect(isFigi("BBG000BLNNH")).toBe(false); // 11 characters
    expect(isFigi("bbg000blnnh6")).toBe(false); // lower case
    expect(isFigi("BAG000BLNNH6")).toBe(false); // vowel in the prefix
    expect(isFigi("BBG000BLNNHA")).toBe(false); // non-digit check
  });

  it("ignores a duplicate FIGI and refuses the 501st item", () => {
    let doc: QuoteListDocV1 = emptyList("MAIN");
    const first = addItem(doc, { figi: figi(1), symbol: "AAPL" });
    expect(first.added).toBe(true);
    expect(first.statement).toBeUndefined();
    doc = first.doc;
    const dup = addItem(doc, { figi: figi(1), symbol: "OTHER" });
    expect(dup.added).toBe(false);
    expect(dup.statement).toBeUndefined();
    expect(dup.doc).toBe(doc);
    expect(dup.doc.items).toEqual([{ figi: figi(1), symbol: "AAPL" }]);

    for (let i = 2; i <= 500; i += 1) doc = addItem(doc, { figi: figi(i), symbol: `S${i}` }).doc;
    expect(doc.items).toHaveLength(500);
    const full = addItem(doc, { figi: figi(501), symbol: "S501" });
    expect(full.added).toBe(false);
    expect(full.statement).toBe("This list is full (500 securities).");
    expect(LIST_FULL_STATEMENT).toBe("This list is full (500 securities).");
    expect(full.doc.items).toHaveLength(500);
    // A duplicate on a full list is still silently ignored.
    expect(addItem(doc, { figi: figi(7), symbol: "S7" }).statement).toBeUndefined();
  });

  it("refuses a non-canonical FIGI", () => {
    const r = addItem(emptyList("MAIN"), { figi: "AAPL", symbol: "AAPL" });
    expect(r.added).toBe(false);
    expect(r.doc.items).toHaveLength(0);
  });

  it("addItems applies the same rules in bulk", () => {
    const base = addItems(emptyList("L"), Array.from({ length: 499 }, (_, i) => ({ figi: figi(i + 1), symbol: `S${i + 1}` }))).doc;
    const r = addItems(base, [
      { figi: figi(1), symbol: "DUP" },
      { figi: figi(600), symbol: "A" },
      { figi: figi(601), symbol: "B" },
    ]);
    expect(r.added).toBe(1);
    expect(r.doc.items).toHaveLength(500);
    expect(r.statement).toBe(LIST_FULL_STATEMENT);
  });

  it("removes items and refreshes symbols", () => {
    let doc = addItem(emptyList("L"), { figi: figi(1), symbol: "A" }).doc;
    doc = addItem(doc, { figi: figi(2), symbol: "B" }).doc;
    expect(removeItem(doc, figi(1)).items).toEqual([{ figi: figi(2), symbol: "B" }]);
    expect(removeItem(doc, figi(9))).toBe(doc);
    const refreshed = refreshSymbol(doc, figi(2), "BNEW");
    expect(refreshed.items[1]).toEqual({ figi: figi(2), symbol: "BNEW" });
    expect(doc.items[1]).toEqual({ figi: figi(2), symbol: "B" });
    expect(refreshSymbol(doc, figi(2), "B")).toBe(doc);
    expect(refreshSymbol(doc, figi(2), "  ")).toBe(doc);
    expect(refreshSymbol(doc, figi(9), "Z")).toBe(doc);
  });
});

describe("paste", () => {
  it("splits, upper-cases, dedupes and drops headers and invalid tokens", () => {
    expect(tokenize("ticker\npetr4, vale3; PETR4\n")).toEqual(["PETR4", "VALE3"]);
    expect(tokenize('"Symbol","Name"\n"jpm";"<SCRIPT>"\tbrk.b ^gspc eurusd=x')).toEqual(["JPM", "BRK.B", "^GSPC", "EURUSD=X"]);
    expect(tokenize("FIGI\nbbg000blnnh6")).toEqual(["BBG000BLNNH6"]);
    expect(tokenize("")).toEqual([]);
    // v0.1: a ticker and the exchange token right after it are one `TICKER EXCHANGE` token.
    expect(tokenize("petr4 b3, VALE3 B3" + String.fromCharCode(10) + "AAPL US PETR4 B3 msft")).toEqual(["PETR4 B3", "VALE3 B3", "AAPL US", "MSFT"]);
    expect(tokenize("B3 US bbg000blnnh6 B3")).toEqual(["B3", "US", "BBG000BLNNH6"]);
    expect(tokenize(".X -Y A".concat("B".repeat(32)))).toEqual([]);
  });

  it("keeps at most 500 tokens", () => {
    const text = Array.from({ length: 700 }, (_, i) => `T${i}`).join(" ");
    const tokens = tokenize(text);
    expect(tokens).toHaveLength(500);
    expect(tokens[499]).toBe("T499");
  });

  it("adds FIGIs directly and resolves the rest", async () => {
    const calls: string[] = [];
    const resolve: ResolveIdentityFn = async (q) => {
      calls.push(q.symbol);
      if (q.symbol === "PETR4") return { figi: figi(44), symbolDisplay: "PETR4", resolution: "deterministic_verified" };
      if (q.symbol === "BAD") return { figi: "NOT-A-FIGI", symbolDisplay: "BAD", resolution: "deterministic_verified" };
      if (q.symbol === "BOOM") throw new Error("down");
      return undefined;
    };
    const r = await resolvePaste(tokenize(`${figi(1)} petr4 XXXX BAD BOOM YYYY`), resolve);
    expect(calls.sort()).toEqual(["BAD", "BOOM", "PETR4", "XXXX", "YYYY"]);
    expect(r.items).toEqual([
      { figi: figi(1), symbol: figi(1) },
      { figi: figi(44), symbol: "PETR4" },
    ]);
    expect(r.notFound).toEqual(["XXXX", "BAD", "BOOM", "YYYY"]);
    expect(r.statement).toBe("Not found: XXXX, BAD, BOOM, YYYY");
  });

  it("a `TICKER EXCHANGE` token is resolved with its exchange (v0.1)", async () => {
    const queries: { symbol: string; exchange?: string }[] = [];
    const resolve: ResolveIdentityFn = async (q) => {
      queries.push({ ...q });
      return q.symbol === "PETR4" && q.exchange === "B3" ? { figi: figi(45), symbolDisplay: "PETR4 BVMF", exchange: "BVMF", resolution: "deterministic_verified" } : undefined;
    };
    const r = await resolvePaste(tokenize("PETR4 B3 ZZZQ B3"), resolve);
    expect(queries).toEqual([
      { symbol: "PETR4", exchange: "B3" },
      { symbol: "ZZZQ", exchange: "B3" },
    ]);
    expect(r.items).toEqual([{ figi: figi(45), symbol: "PETR4 BVMF" }]);
    expect(r.statement).toBe("Not found: ZZZQ B3");
  });

  it("without a resolver accepts only FIGIs and names the rest", async () => {
    const r = await resolvePaste(tokenize(`PETR4, ${figi(3)}; VALE3`));
    expect(r.items).toEqual([{ figi: figi(3), symbol: figi(3) }]);
    expect(r.statement).toBe("Not found: PETR4, VALE3");
    const ok = await resolvePaste([figi(3)]);
    expect(ok.statement).toBeNull();
  });
});

describe("import / export", () => {
  const banks: QuoteListDocV1 = {
    v: 1,
    name: "BANKS",
    items: [
      { figi: figi(1), symbol: "ITUB4" },
      { figi: figi(2), symbol: "JPM" },
    ],
    cols: ["symbol", "last", "net"],
  };
  const main: QuoteListDocV1 = { v: 1, name: "MAIN", items: [{ figi: figi(3), symbol: "VALE3" }], cols: null };
  const at = new Date("2026-12-07T15:45:01Z");

  it("exports 2-space JSON with the exact envelope", () => {
    const json = exportJson([banks, main], at);
    expect(json).toBe(
      JSON.stringify(
        { kind: "sentinel-quote-list", v: 1, at: "2026-12-07T15:45:01.000Z", lists: [banks, main].map((l) => ({ name: l.name, items: l.items, cols: l.cols })) },
        null,
        2,
      ),
    );
    expect(json.split("\n")[1]).toBe('  "kind": "sentinel-quote-list",');
  });

  it("exports the text form", () => {
    expect(exportText(banks)).toBe("QM @BANKS ITUB4 JPM\n# symbol last net");
    expect(exportText(main)).toBe("QM @MAIN VALE3");
  });

  it("an exported file imports back to the same names, items and columns", () => {
    const r = parseImport(exportJson([banks, main], at), new Set());
    expect(r.statement).toBeUndefined();
    expect(r.lists.map((l) => ({ name: l.name, items: l.items, cols: l.cols }))).toEqual([
      { name: "BANKS", items: banks.items, cols: banks.cols },
      { name: "MAIN", items: main.items, cols: null },
    ]);
    expect(r.lists.every((l) => l.tokens.length === 0)).toBe(true);
  });

  it("collisions take _n against existing and earlier imported names", () => {
    const r = parseImport(exportJson([banks, banks, main], at), new Set(["MAIN", "BANKS"]));
    expect(r.lists.map((l) => l.name)).toEqual(["BANKS_2", "BANKS_3", "MAIN_2"]);
  });

  it("QM @ text with # columns", () => {
    const r = parseImport("QM @BANKS ITUB4 BBDC4 JPM\n# last net", new Set());
    expect(r.lists).toEqual([{ name: "BANKS", items: [], tokens: ["ITUB4", "BBDC4", "JPM"], cols: ["last", "net"] }]);
    expect(r.statement).toBeUndefined();
  });

  it("QM @ text: several lists, unknown columns dropped, bad name becomes IMPORT", () => {
    const r = parseImport("qm @tech AAPL msft\nNVDA\n# symbol bogus pct\nQM @bad.name X1\nQM @tech Y1", new Set());
    expect(r.lists).toEqual([
      { name: "TECH", items: [], tokens: ["AAPL", "MSFT", "NVDA"], cols: ["symbol", "pct"] },
      { name: "IMPORT", items: [], tokens: ["X1"], cols: null },
      { name: "TECH_2", items: [], tokens: ["Y1"], cols: null },
    ]);
  });

  it("loose list → IMPORT", () => {
    const r = parseImport("ticker\npetr4, vale3; PETR4\n", new Set());
    expect(r.lists).toEqual([{ name: "IMPORT", items: [], tokens: ["PETR4", "VALE3"], cols: null }]);
    expect(parseImport("ticker\npetr4", new Set(["IMPORT"])).lists[0]?.name).toBe("IMPORT_2");
  });

  it("bare JSON array of strings and a single list object", () => {
    expect(parseImport('["petr4", "vale3", "<SCRIPT>"]', new Set()).lists).toEqual([
      { name: "IMPORT", items: [], tokens: ["PETR4", "VALE3"], cols: null },
    ]);
    const single = parseImport(
      JSON.stringify({ v: 1, name: "fx", items: [{ figi: figi(5), symbol: "EURUSD" }, { symbol: "gbpusd" }, "usdjpy", { figi: figi(5), symbol: "DUP" }], cols: ["last", "nope"] }),
      new Set(),
    );
    expect(single.lists).toEqual([
      { name: "FX", items: [{ figi: figi(5), symbol: "EURUSD" }], tokens: ["GBPUSD", "USDJPY"], cols: ["last"] },
    ]);
  });

  it("malformed JSON and empty text import nothing", () => {
    const bad = parseImport("{not json", new Set());
    expect(bad.lists).toEqual([]);
    expect(bad.statement).toBe(MALFORMED_JSON_STATEMENT);
    expect(parseImport("", new Set())).toEqual({ lists: [] });
    expect(parseImport("  \n ", new Set())).toEqual({ lists: [] });
    expect(parseImport('{"hello": 1}', new Set()).lists).toEqual([]);
    expect(parseImport("[1, 2]", new Set()).lists).toEqual([]);
  });

  it("more than 100 lists are cut to 100", () => {
    const lists: QuoteListDocV1[] = Array.from({ length: 130 }, (_, i) => ({ v: 1, name: `L${i}`, items: [], cols: null }));
    const r = parseImport(exportJson(lists, at), new Set());
    expect(r.lists).toHaveLength(100);
    expect(r.lists[99]?.name).toBe("L99");
    expect(r.statement).toBeDefined();
    const text = lists.map((l) => `QM @${l.name} A`).join("\n");
    expect(parseImport(text, new Set()).lists).toHaveLength(100);
  });
});

describe("columns", () => {
  it("Quote and Performance sets in the exact §4.5 order", () => {
    expect(QUOTE_COLUMNS.map((c) => c.header)).toEqual(["Symbol", "Class", "Last", "Net", "%", "Bid", "Ask", "Volume", "Time", ""]);
    expect(QUOTE_COLUMNS.map((c) => c.key)).toEqual(["symbol", "class", "last", "net", "pct", "bid", "ask", "volume", "time", "fresh"]);
    expect(QUOTE_HIDDEN_KEYS).toEqual(["figi", "updated_utc"]);
    expect(PERFORMANCE_COLUMNS.map((c) => c.header)).toEqual(["Symbol", "Last", "%", "5D %", "1M %", "YTD %", "52W range"]);
    expect(KNOWN_COLUMN_KEYS.size).toBe(14);
  });

  it("placeKey vectors", () => {
    expect(placeKey(["a", "b", "c"], "c", 0)).toEqual(["c", "a", "b"]);
    expect(placeKey(["a", "b", "c"], "a", 2)).toEqual(["b", "c", "a"]);
    expect(placeKey(["a", "b"], "x", 1)).toEqual(["a", "x", "b"]);
    expect(placeKey(["a", "b"], "x", 99)).toEqual(["a", "b", "x"]);
    expect(placeKey(["a"], "a", -3)).toEqual(["a"]);
  });

  it("Symbol and Last are never hidden; at most 14 unique keys", () => {
    expect(visibleColumns(null)).toEqual([...DEFAULT_QUOTE_KEYS]);
    expect(visibleColumns(["net", "pct"])).toEqual(["symbol", "last", "net", "pct"]);
    expect(visibleColumns(["pct", "symbol", "pct", "zzz"])).toEqual(["pct", "symbol", "last"]);
    const many = [...KNOWN_COLUMN_KEYS].reverse();
    const v = visibleColumns([...many, ...many]);
    expect(v.length).toBeLessThanOrEqual(14);
    expect(new Set(v).size).toBe(v.length);
    expect(v).toContain("symbol");
    expect(v).toContain("last");
  });
});

describe("sort", () => {
  type Row = { id: string; v: number | null };
  const rows: Row[] = [
    { id: "a", v: 2 },
    { id: "b", v: null },
    { id: "c", v: 5 },
    { id: "d", v: 2 },
  ];
  const get = (r: Row): number | null => r.v;

  it("cycles desc → asc → list order; another header starts at desc", () => {
    let s: SortState = null;
    s = nextSort(s, "last");
    expect(s).toEqual({ key: "last", dir: "desc" });
    s = nextSort(s, "last");
    expect(s).toEqual({ key: "last", dir: "asc" });
    expect(nextSort(s, "pct")).toEqual({ key: "pct", dir: "desc" });
    s = nextSort(s, "last");
    expect(s).toBeNull();
  });

  it("vector: missing last in both directions, ties in list order", () => {
    expect(sortRows(rows, { key: "v", dir: "desc" }, get).map((r) => r.id)).toEqual(["c", "a", "d", "b"]);
    expect(sortRows(rows, { key: "v", dir: "asc" }, get).map((r) => r.id)).toEqual(["a", "d", "c", "b"]);
    expect(sortRows(rows, null, get).map((r) => r.id)).toEqual(["a", "b", "c", "d"]);
    const nan = rows.map((r) => ({ ...r, v: r.v === null ? Number.NaN : r.v }));
    expect(sortRows(nan, { key: "v", dir: "asc" }, get).map((r) => r.id)).toEqual(["a", "d", "c", "b"]);
  });

  it("perspectiveSort builds the missing flag, the column and the list index", () => {
    expect(perspectiveSort({ key: "pct", dir: "desc" })).toEqual({
      expressions: { __missing_pct: 'if (is_null("pct")) { 1 } else { 0 }' },
      sort: [
        ["__missing_pct", "asc"],
        ["pct", "desc"],
        ["list_index", "asc"],
      ],
    });
    expect(perspectiveSort(null)).toEqual({ expressions: {}, sort: [["list_index", "asc"]] });
  });
});

describe("undo", () => {
  it("vector", () => {
    const h = createListHistory<number>();
    h.track(1);
    h.track(1);
    h.track(2);
    h.track(3);
    expect(h.undo()).toBe(2);
    h.track(2);
    expect(h.canRedo).toBe(true);
    expect(h.undo()).toBe(1);
    expect(h.undo()).toBeNull();
    expect(h.redo()).toBe(2);
    h.track(9);
    expect(h.canRedo).toBe(false);
    expect(h.undo()).toBe(2);
  });

  it("same vector with an initial state", () => {
    const h = createListHistory(1);
    h.track(1);
    h.track(2);
    h.track(3);
    expect(h.undo()).toBe(2);
    expect(h.undo()).toBe(1);
    expect(h.canUndo).toBe(false);
  });

  it("compares canonical JSON and caps at 40", () => {
    const h = createListHistory({ name: "A", items: [], cols: null as string[] | null });
    h.track({ cols: null, items: [], name: "A" });
    expect(h.canUndo).toBe(false);
    for (let i = 0; i < 60; i += 1) h.track({ name: `N${i}`, items: [], cols: null });
    let n = 0;
    while (h.undo() !== null) n += 1;
    expect(n).toBe(40);
  });
});

describe("ListsStore", () => {
  function memStore(): UserStateStore & { data: Map<string, string> } {
    const data = new Map<string, string>();
    return {
      data,
      get: async (ns, key) => data.get(`${ns}/${key}`),
      put: async (ns, key, json) => {
        data.set(`${ns}/${key}`, json);
      },
      delete: async (ns, key) => {
        data.delete(`${ns}/${key}`);
      },
    };
  }

  it("seeds MAIN, saves, renames and deletes under qm.lists", async () => {
    const mem = memStore();
    const store = createListsStore(mem);
    expect(await store.names()).toEqual(["MAIN"]);
    expect(JSON.parse(mem.data.get(`${LISTS_NS}/MAIN`) ?? "")).toEqual({ v: 1, name: "MAIN", items: [], cols: null });
    expect(JSON.parse(mem.data.get(`${LISTS_NS}/${ORDER_KEY}`) ?? "")).toEqual(["MAIN"]);

    const created = await store.create(" banks ");
    expect(created.ok).toBe(true);
    expect((await store.create("main")).ok && (await store.names())).toEqual(["MAIN", "BANKS", "MAIN_2"]);
    expect((await store.create("bad name")).ok).toBe(false);

    const doc = addItem(emptyList("BANKS"), { figi: figi(1), symbol: "ITUB4" }).doc;
    await store.save(doc);
    expect(await store.load("BANKS")).toEqual(doc);

    expect(await store.rename("BANKS", "main")).toEqual({ ok: true, name: "MAIN_3" });
    expect(await store.names()).toEqual(["MAIN", "MAIN_3", "MAIN_2"]);
    expect(await store.load("MAIN_3")).toEqual({ ...doc, name: "MAIN_3" });
    expect(await store.load("BANKS")).toBeNull();

    expect(await store.reorder(["MAIN_2", "ZZZ", "MAIN"])).toEqual(["MAIN_2", "MAIN", "MAIN_3"]);
    await store.delete("MAIN_2");
    await store.delete("MAIN");
    await store.delete("MAIN_3");
    expect(await store.names()).toEqual(["MAIN"]);
  });

  it("seeds the provided demo list", async () => {
    const demo: QuoteListDocV1 = { v: 1, name: "DEMO", items: [{ figi: figi(1), symbol: "NVDA" }], cols: null };
    const store = createListsStore(memStore(), { seed: demo });
    expect(await store.names()).toEqual(["DEMO"]);
    expect(await store.load("DEMO")).toEqual(demo);
  });
});

describe("perf (§5: parsing an import or paste of 500 tokens < 5 ms, excluding resolveIdentity)", () => {
  const paste = Array.from({ length: 500 }, (_, i) => (i % 5 === 0 ? figi(i) : `sym${i}`)).join(", ");
  const loose = Array.from({ length: 500 }, (_, i) => `T${i}`).join("\n");
  const qmText = `QM @BIG ${Array.from({ length: 500 }, (_, i) => `T${i}`).join(" ")}\n# last net pct`;
  const json = exportJson(
    [{ v: 1, name: "BIG", items: Array.from({ length: 500 }, (_, i) => ({ figi: figi(i), symbol: `S${i}` })), cols: ["last"] }],
    new Date("2026-12-07T15:45:01Z"),
  );

  // Wall-clock budgets: asserted on medians, retried once (owner #77).
  it("tokenize + resolvePaste partition of a 500-token paste", { retry: 1 }, async () => {
    const ms = timeIt(() => {
      const t = tokenize(paste);
      if (t.length !== 500) throw new Error("bad");
    });
    const samples: number[] = [];
    for (let i = 0; i < 30; i += 1) {
      const t0 = performance.now();
      await resolvePaste(tokenize(paste));
      samples.push(performance.now() - t0);
    }
    const withPartition = median(samples.slice(10));
    console.info(`[perf] tokenize 500-token paste median ${ms.toFixed(3)} ms; tokenize+resolvePaste (no resolver) median ${withPartition.toFixed(3)} ms`);
    expect(ms).toBeLessThan(5);
    expect(withPartition).toBeLessThan(5);
  });

  it("parseImport of 500 tokens in each form", { retry: 1 }, () => {
    const tLoose = timeIt(() => void parseImport(loose, new Set()));
    const tText = timeIt(() => void parseImport(qmText, new Set()));
    const tJson = timeIt(() => void parseImport(json, new Set()));
    console.info(`[perf] parseImport 500 tokens median: loose ${tLoose.toFixed(3)} ms, QM text ${tText.toFixed(3)} ms, JSON ${tJson.toFixed(3)} ms`);
    expect(tLoose).toBeLessThan(5);
    expect(tText).toBeLessThan(5);
    expect(tJson).toBeLessThan(5);
  });
});
