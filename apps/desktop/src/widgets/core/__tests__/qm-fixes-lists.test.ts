// QM list review fixes (PR #92): an existing MAIN is never overwritten when `__order` is missing or
// corrupt (finding 9), and JSON import keeps display labels such as "BRK B" (finding 10).
import { describe, expect, it } from "vitest";
import type { QuoteListDocV1, UserStateStore } from "../../../registry/contracts";
import { DEMO_QM_LIST } from "../data/demo-securities";
import { createListsStore, LISTS_NS, ORDER_KEY, serializeListDoc } from "../qm/lists/doc";
import { exportJson, importLabel, MAX_LABEL_LENGTH, parseImport } from "../qm/lists/io";

function memStore(initial: Record<string, string> = {}): UserStateStore & { data: Map<string, string> } {
  const data = new Map<string, string>(Object.entries(initial).map(([k, v]) => [`${LISTS_NS}/${k}`, v]));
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

/** 40 valid FIGIs: a 3-letter prefix ending in G, 8 alphanumerics and a check digit. */
const FORTY: { figi: string; symbol: string }[] = Array.from({ length: 40 }, (_, i) => ({
  figi: `BBG0${String(i).padStart(7, "0")}${i % 10}`,
  symbol: `S${i}`,
}));
const MAIN40: QuoteListDocV1 = { v: 1, name: "MAIN", items: FORTY, cols: ["symbol", "last"] };

describe("finding 9: seeding never overwrites an existing list", () => {
  for (const [label, order] of [
    ["missing", undefined],
    ["corrupt", "{not json"],
    ["not an array", '{"a":1}'],
    ["empty", "[]"],
  ] as const) {
    it(`__order ${label}: names() rebuilds the order from the stored 40-item MAIN and keeps it`, async () => {
      const mem = memStore({ MAIN: serializeListDoc(MAIN40), ...(order === undefined ? {} : { [ORDER_KEY]: order }) });
      const store = createListsStore(mem);
      expect(await store.peek()).toMatchObject({ name: "MAIN", items: FORTY });
      expect(await store.names()).toEqual(["MAIN"]);
      expect((await store.load("MAIN"))?.items).toHaveLength(40);
      expect(JSON.parse(mem.data.get(`${LISTS_NS}/${ORDER_KEY}`) ?? "null")).toEqual(["MAIN"]);
    });
  }

  it("with a demo seed, a stored MAIN is not replaced by the seed list", async () => {
    const seed: QuoteListDocV1 = { v: 1, name: "MAIN", items: DEMO_QM_LIST.map((i) => ({ ...i })), cols: null };
    const mem = memStore({ MAIN: serializeListDoc(MAIN40), [ORDER_KEY]: "garbage" });
    const store = createListsStore(mem, { seed });
    expect(await store.names()).toEqual(["MAIN"]);
    expect((await store.load("MAIN"))?.items).toEqual(FORTY);
  });

  it("peek() writes nothing", async () => {
    const mem = memStore();
    const writes: string[] = [];
    const store = createListsStore({ ...mem, put: async (_ns, key, json) => void writes.push(key, json) });
    expect(await store.peek()).toBeNull();
    expect(writes).toEqual([]);
  });

  it("save() with a corrupt __order keeps the existing MAIN in the order", async () => {
    const mem = memStore({ MAIN: serializeListDoc(MAIN40), [ORDER_KEY]: "{" });
    const store = createListsStore(mem);
    await store.save({ v: 1, name: "BANKS", items: [], cols: null });
    expect(await store.names()).toEqual(["MAIN", "BANKS"]);
    expect((await store.load("MAIN"))?.items).toHaveLength(40);
  });

  it("delete() with a corrupt __order keeps the stored MAIN (never re-seeded empty over it)", async () => {
    const mem = memStore({ MAIN: serializeListDoc(MAIN40), BANKS: serializeListDoc({ v: 1, name: "BANKS", items: [], cols: null }), [ORDER_KEY]: "{" });
    const store = createListsStore(mem);
    await store.delete("BANKS");
    expect(await store.names()).toEqual(["MAIN"]);
    expect((await store.load("MAIN"))?.items).toHaveLength(40);
  });

  it("delete() of the last listed name keeps a readable MAIN that was not in the order", async () => {
    const mem = memStore({ MAIN: serializeListDoc(MAIN40), X: serializeListDoc({ v: 1, name: "X", items: [], cols: null }), [ORDER_KEY]: '["X"]' });
    const store = createListsStore(mem);
    await store.delete("X");
    expect(await store.names()).toEqual(["MAIN"]);
    expect((await store.load("MAIN"))?.items).toHaveLength(40);
  });

  it("an unreadable MAIN is still replaced by the seed when nothing else exists", async () => {
    const mem = memStore({ MAIN: "{broken" });
    const store = createListsStore(mem);
    expect(await store.names()).toEqual(["MAIN"]);
    expect(await store.load("MAIN")).toEqual({ v: 1, name: "MAIN", items: [], cols: null });
  });
});

describe("finding 10: JSON export → import keeps display labels", () => {
  const items = [
    { figi: "BBG000000001", symbol: "BRK B" },
    { figi: "BBG000000002", symbol: "BTC/USD" },
    { figi: "BBG000000003", symbol: "Petrobras PN (B3)" },
  ];
  const doc: QuoteListDocV1 = { v: 1, name: "MIXED", items, cols: null };

  it("round-trips labels that are not paste tokens", () => {
    const r = parseImport(exportJson([doc], new Date(0)), new Set());
    expect(r.lists).toHaveLength(1);
    expect(r.lists[0]?.items).toEqual(items);
    expect(r.lists[0]?.tokens).toEqual([]);
  });

  it("keeps any non-empty label ≤ 64 chars without control characters; else the FIGI", () => {
    const figi = "BBG000000009";
    expect(importLabel("  BRK B ", figi)).toBe("BRK B");
    expect(importLabel("x".repeat(MAX_LABEL_LENGTH), figi)).toBe("x".repeat(64));
    expect(importLabel("x".repeat(MAX_LABEL_LENGTH + 1), figi)).toBe(figi);
    expect(importLabel("A\u0000B", figi)).toBe(figi);
    expect(importLabel("A\nB", figi)).toBe(figi);
    expect(importLabel("A\u0085B", figi)).toBe(figi);
    expect(importLabel("   ", figi)).toBe(figi);
  });
});
