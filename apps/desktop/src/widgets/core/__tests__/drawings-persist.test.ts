import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { UserStateStore } from "../../../registry/contracts";
import { scopeOf } from "../chart/core/types";
import { createDrawing } from "../chart/drawings/model";
import {
  DRAWINGS_MAX_BYTES,
  DRAWINGS_NS,
  createDrawingSaver,
  drawingsKey,
  parseDrawings,
  serializeDrawings,
} from "../chart/drawings/persist";
import type { Drawing, DrawingsDocV1 } from "../chart/drawings/types";

const FIGI = "FIGTEST00001";
const STYLE = { color: "series-2", width: 2, dash: "dash" } as const;
const line = (id: string, p: number, text?: string): Drawing =>
  createDrawing({
    id,
    kind: text === undefined ? "trend" : "text",
    points: text === undefined ? [{ t: 1_700_000_000, p }, { t: 1_700_086_400, p: p + 1 }] : [{ t: 1_700_000_000, p }],
    style: STYLE,
    ...(text === undefined ? {} : { text }),
  });

function memStore(): UserStateStore & { map: Map<string, string>; put: ReturnType<typeof vi.fn>; del: ReturnType<typeof vi.fn> } {
  const map = new Map<string, string>();
  const put = vi.fn(async (ns: string, key: string, json: string) => {
    map.set(`${ns}::${key}`, json);
  });
  const del = vi.fn(async (ns: string, key: string) => {
    map.delete(`${ns}::${key}`);
  });
  return {
    map,
    put,
    del,
    get: async (ns, key) => map.get(`${ns}::${key}`),
    delete: del,
  };
}

const doc = (items: readonly Drawing[], mode: DrawingsDocV1["mode"] = "SplitAdjusted", scope: DrawingsDocV1["scope"] = "D"): DrawingsDocV1 => ({
  v: 1,
  figi: FIGI,
  scope,
  mode,
  items,
});

function median(xs: number[]): number {
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)] as number;
}

describe("keys (§4.4 Persistence)", () => {
  it("namespace chart.drawings; keys exactly <FIGI>|D|SplitAdjusted and <FIGI>|D|Raw", () => {
    expect(DRAWINGS_NS).toBe("chart.drawings");
    expect(drawingsKey(FIGI, "D", "SplitAdjusted")).toBe(`${FIGI}|D|SplitAdjusted`);
    expect(drawingsKey(FIGI, "D", "Raw")).toBe(`${FIGI}|D|Raw`);
    expect(drawingsKey(FIGI, scopeOf("W"), "TotalReturn")).toBe(`${FIGI}|D|TotalReturn`);
    expect(drawingsKey(FIGI, scopeOf("1m"), "Raw")).toBe(`${FIGI}|I|Raw`);
  });
});

describe("serialize / parse", () => {
  it("writes the v1 JSON shape", () => {
    const ser = serializeDrawings(doc([line("a", 10)]));
    expect(JSON.parse(ser.json)).toEqual({
      v: 1,
      figi: FIGI,
      scope: "D",
      mode: "SplitAdjusted",
      items: [
        {
          id: "a",
          kind: "trend",
          points: [
            { t: 1_700_000_000, p: 10 },
            { t: 1_700_086_400, p: 11 },
          ],
          style: { color: "series-2", width: 2, dash: "dash" },
          locked: false,
          hidden: false,
        },
      ],
    });
  });

  it("rejects colours that are not token names", () => {
    const hex = "#" + "ff0000";
    for (const bad of [hex, "Series-1", "var(--up)", "series 1", "", "1series"]) {
      const json = serializeDrawings(doc([line("a", 1)])).json.replace('"series-2"', JSON.stringify(bad));
      const res = parseDrawings(json);
      expect(res.doc?.items).toEqual([]);
      expect(res.dropped).toBe(1);
      expect(res.statement).not.toBeNull();
      const bogus = { ...line("b", 1), style: { ...STYLE, color: bad } };
      const ser = serializeDrawings(doc([bogus, line("c", 2)]));
      expect(ser.invalid).toBe(1);
      expect(JSON.parse(ser.json).items.map((x: { id: string }) => x.id)).toEqual(["c"]);
    }
  });

  it("rejects a wrong version, malformed JSON, a mismatched key and bad items", () => {
    expect(parseDrawings("{").doc).toBeNull();
    expect(parseDrawings(JSON.stringify({ ...doc([]), v: 2 })).doc).toBeNull();
    const good = serializeDrawings(doc([line("a", 1)])).json;
    expect(parseDrawings(good, { figi: FIGI, scope: "D", mode: "Raw" }).doc).toBeNull();
    const raw = JSON.parse(good) as { items: unknown[] };
    raw.items.push({ id: "x", kind: "trend", points: [{ t: 0, p: null }, { t: 1, p: 1 }], style: STYLE, locked: false, hidden: false });
    raw.items.push({ id: "y", kind: "nope", points: [], style: STYLE, locked: false, hidden: false });
    raw.items.push({ id: "a", kind: "hline", points: [{ t: 0, p: 1 }], style: STYLE, locked: false, hidden: false });
    const res = parseDrawings(JSON.stringify(raw));
    expect(res.doc?.items.map((d) => d.id)).toEqual(["a"]);
    expect(res.dropped).toBe(3);
  });

  it("64 KB cap: the oldest items are rejected with a statement", () => {
    const big = "x".repeat(1000);
    const items = Array.from({ length: 100 }, (_, i) => line(`d${i}`, i, big));
    const ser = serializeDrawings(doc(items));
    expect(new TextEncoder().encode(ser.json).length).toBeLessThanOrEqual(DRAWINGS_MAX_BYTES);
    expect(ser.rejectedIds.length).toBeGreaterThan(0);
    expect(ser.rejectedIds[0]).toBe("d0");
    const kept = JSON.parse(ser.json).items.map((x: { id: string }) => x.id) as string[];
    expect(kept[kept.length - 1]).toBe("d99");
    expect(kept[0]).toBe(`d${ser.rejectedIds.length}`);
    expect(ser.saved + ser.rejectedIds.length).toBe(100);
    expect(ser.statement).toBe(`Drawings exceed 64 KB for this security. The ${ser.rejectedIds.length} oldest drawings were not saved.`);
    // one more item would not have fit
    const oneMore = serializeDrawings(doc(items.slice(ser.rejectedIds.length - 1)));
    expect(oneMore.rejectedIds).toEqual([`d${ser.rejectedIds.length - 1}`]);
    expect(serializeDrawings(doc(items.slice(ser.rejectedIds.length))).statement).toBeNull();
    // multi-byte text is measured in UTF-8
    const wide = Array.from({ length: 40 }, (_, i) => line(`w${i}`, i, "é".repeat(1000)));
    const wser = serializeDrawings(doc(wide));
    expect(new TextEncoder().encode(wser.json).length).toBeLessThanOrEqual(DRAWINGS_MAX_BYTES);
    expect(wser.rejectedIds.length).toBeGreaterThan(0);
  });

  it("perf: serialize of 200 drawings < 2 ms (median after warm-up)", { retry: 1 }, () => {
    const kinds = ["trend", "rect", "channel", "text", "path"] as const;
    const items: Drawing[] = Array.from({ length: 200 }, (_, i) => {
      const kind = kinds[i % kinds.length] as (typeof kinds)[number];
      const n = kind === "channel" ? 3 : kind === "text" ? 1 : kind === "path" ? 6 : 2;
      return createDrawing({
        id: `d${i}`,
        kind,
        points: Array.from({ length: n }, (_, k) => ({ t: 1_700_000_000 + (i + k) * 86_400, p: 100 + i * 0.37 + k })),
        style: { color: `series-${(i % 8) + 1}`, width: 1, dash: "solid" },
        ...(kind === "text" ? { text: `Note ${i}` } : {}),
      });
    });
    const d = doc(items);
    for (let i = 0; i < 30; i++) serializeDrawings(d);
    const runs: number[] = [];
    for (let r = 0; r < 31; r++) {
      const t0 = performance.now();
      serializeDrawings(d);
      runs.push(performance.now() - t0);
    }
    const med = median(runs);
    process.stdout.write(`[perf] drawings serialize 200: median ${med.toFixed(4)} ms\n`);
    expect(med).toBeLessThan(2);
    expect(parseDrawings(serializeDrawings(d).json).doc?.items).toHaveLength(200);
  });
});

describe("debounced saver over C4", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("puts 500 ms after the last change", async () => {
    const store = memStore();
    const saver = createDrawingSaver(store);
    saver.schedule(doc([line("a", 1)]));
    await vi.advanceTimersByTimeAsync(400);
    saver.schedule(doc([line("a", 1), line("b", 2)]));
    await vi.advanceTimersByTimeAsync(499);
    expect(store.put).not.toHaveBeenCalled();
    expect(saver.pending()).toBe(true);
    await vi.advanceTimersByTimeAsync(1);
    expect(store.put).toHaveBeenCalledTimes(1);
    expect(store.put.mock.calls[0]?.[0]).toBe("chart.drawings");
    expect(store.put.mock.calls[0]?.[1]).toBe(`${FIGI}|D|SplitAdjusted`);
    expect(JSON.parse(store.put.mock.calls[0]?.[2] as string).items).toHaveLength(2);
    expect(saver.pending()).toBe(false);
  });

  it("flush() writes immediately (unmount) and cancels the timer", async () => {
    const store = memStore();
    const saver = createDrawingSaver(store);
    saver.schedule(doc([line("a", 1)]));
    await saver.flush();
    expect(store.put).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(1000);
    expect(store.put).toHaveBeenCalledTimes(1);
    await saver.flush();
    expect(store.put).toHaveBeenCalledTimes(1);
  });

  it("an empty set deletes the key", async () => {
    const store = memStore();
    const saver = createDrawingSaver(store);
    saver.schedule(doc([]));
    await saver.flush();
    expect(store.put).not.toHaveBeenCalled();
    expect(store.del).toHaveBeenCalledWith("chart.drawings", `${FIGI}|D|SplitAdjusted`);
  });

  it("scopes: saved on D reload after D → W → D, absent on 1m; Split adj. → Raw loads the Raw set", async () => {
    const store = memStore();
    const saver = createDrawingSaver(store);
    saver.schedule(doc([line("adj", 1)], "SplitAdjusted", scopeOf("D")));
    saver.schedule(doc([line("raw", 2)], "Raw", scopeOf("D")));
    await saver.flush();
    expect([...store.map.keys()].sort()).toEqual([`chart.drawings::${FIGI}|D|Raw`, `chart.drawings::${FIGI}|D|SplitAdjusted`]);
    const onW = await saver.load(FIGI, scopeOf("W"), "SplitAdjusted");
    expect(onW.items.map((d) => d.id)).toEqual(["adj"]);
    const onD = await saver.load(FIGI, scopeOf("D"), "SplitAdjusted");
    expect(onD.items.map((d) => d.id)).toEqual(["adj"]);
    const on1m = await saver.load(FIGI, scopeOf("1m"), "SplitAdjusted");
    expect(on1m).toEqual({ v: 1, figi: FIGI, scope: "I", mode: "SplitAdjusted", items: [] });
    const raw = await saver.load(FIGI, "D", "Raw");
    expect(raw.items.map((d) => d.id)).toEqual(["raw"]);
    const other = await saver.load("FIGTEST00002", "D", "SplitAdjusted");
    expect(other.items).toEqual([]);
  });

  it("load returns a pending unsaved set; statements reach onStatement; store errors never reject", async () => {
    const store = memStore();
    const statements: string[] = [];
    const saver = createDrawingSaver(store, { onStatement: (s) => statements.push(s) });
    const pending = doc([line("p", 1)]);
    saver.schedule(pending);
    expect(await saver.load(FIGI, "D", "SplitAdjusted")).toBe(pending);
    saver.cancel();
    const big = Array.from({ length: 100 }, (_, i) => line(`d${i}`, i, "x".repeat(1000)));
    saver.schedule(doc(big));
    await saver.flush();
    expect(statements[0]).toMatch(/^Drawings exceed 64 KB for this security\./);
    const failing: UserStateStore = {
      get: async () => {
        throw new Error("boom");
      },
      put: async () => {
        throw new Error("boom");
      },
      delete: async () => undefined,
    };
    const s2 = createDrawingSaver(failing);
    await expect(s2.load(FIGI, "D", "Raw")).resolves.toEqual({ v: 1, figi: FIGI, scope: "D", mode: "Raw", items: [] });
    s2.schedule(doc([line("a", 1)]));
    await expect(s2.flush()).resolves.toBeUndefined();
  });
});
