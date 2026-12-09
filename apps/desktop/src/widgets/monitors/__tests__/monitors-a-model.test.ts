// SPEC-0021 A3 pure parts: the squarified treemap, the GLCO/MOST/GRID models and the new decoders (fed by the
// DEMO fixtures, which use the same Arrow layout and `sentinel.status` metadata as the host).
import { describe, expect, it } from "vitest";
import { encodeTable } from "../data/arrow";
import { decodeGridBars, decodeHeatmap, decodeIndexSnapshot, decodeMovers, STATUS_KEY, type IndexSnapshotRow } from "../data/datasets";
import { demoGridBars, demoHeatmap, demoIndexSnapshot, demoMovers } from "../data/demo";
import { GLCO_CONTRACTS, GLCO_DEFAULT } from "../data/universes/glco";
import { GRID_UNIVERSES } from "../data/universes/grid";
import { glcoColumns, glcoRows, glcoSourceText } from "../glco/model";
import { cellLayout, cellSummary } from "../grid/model";
import { heatIndex, hitTest, squarify, treemap } from "../heatmap/layout";
import { classState, moverName, moverRows, moversUnsettled } from "../most/model";

describe("squarify", () => {
  const rect = { x: 0, y: 0, w: 300, h: 200 };
  const items = [
    { key: "a", value: 6 },
    { key: "b", value: 6 },
    { key: "c", value: 4 },
    { key: "d", value: 3 },
    { key: "e", value: 2 },
    { key: "f", value: 2 },
    { key: "g", value: 1 },
  ];

  it("gives each positive item an area proportional to its value, inside the rect, without overlap", () => {
    const out = squarify(items, rect);
    expect(out.size).toBe(7);
    const total = items.reduce((s, i) => s + i.value, 0);
    for (const it of items) {
      const r = out.get(it.key);
      expect(r).toBeDefined();
      if (r === undefined) continue;
      expect(r.w * r.h).toBeCloseTo((it.value / total) * 300 * 200, 6);
      expect(r.x).toBeGreaterThanOrEqual(-1e-9);
      expect(r.y).toBeGreaterThanOrEqual(-1e-9);
      expect(r.x + r.w).toBeLessThanOrEqual(300 + 1e-9);
      expect(r.y + r.h).toBeLessThanOrEqual(200 + 1e-9);
    }
    const rects = [...out.values()];
    for (let i = 0; i < rects.length; i++)
      for (let j = i + 1; j < rects.length; j++) {
        const a = rects[i];
        const b = rects[j];
        if (a === undefined || b === undefined) continue;
        const ox = Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x);
        const oy = Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y);
        expect(ox <= 1e-6 || oy <= 1e-6).toBe(true);
      }
  });

  it("is deterministic regardless of input order and drops non-positive values", () => {
    const shuffled = [...items].reverse().concat([{ key: "z", value: 0 }, { key: "n", value: -3 }, { key: "x", value: Number.NaN }]);
    expect([...squarify(shuffled, rect)]).toEqual([...squarify(items, rect)].sort(() => 0));
    expect(squarify(shuffled, rect).has("z")).toBe(false);
    expect(squarify(items, { x: 0, y: 0, w: 0, h: 10 }).size).toBe(0);
  });

  it("keeps aspect ratios bounded for a power-law set", () => {
    const many = Array.from({ length: 60 }, (_, i) => ({ key: `k${i}`, value: 1 / (i + 1) }));
    const worst = Math.max(...[...squarify(many, { x: 0, y: 0, w: 800, h: 500 }).values()].map((r) => Math.max(r.w / r.h, r.h / r.w)));
    expect(worst).toBeLessThan(12);
  });
});

describe("treemap", () => {
  it("frames groups by total value and places members inside their group's inner rect", () => {
    const t = treemap(
      [
        { key: "AAPL", group: "Tech", value: 30 },
        { key: "MSFT", group: "Tech", value: 25 },
        { key: "JPM", group: "Fin", value: 10 },
        { key: "NOCAP", group: "Fin", value: null },
      ],
      { x: 0, y: 0, w: 400, h: 300 },
    );
    expect(t.groups.map((g) => [g.name, g.total])).toEqual([
      ["Tech", 55],
      ["Fin", 10],
    ]);
    expect(t.tiles.has("NOCAP")).toBe(false);
    for (const g of t.groups)
      for (const k of g.name === "Tech" ? ["AAPL", "MSFT"] : ["JPM"]) {
        const r = t.tiles.get(k);
        expect(r).toBeDefined();
        if (r === undefined) continue;
        expect(r.x).toBeGreaterThanOrEqual(g.inner.x - 1e-9);
        expect(r.y).toBeGreaterThanOrEqual(g.inner.y - 1e-9);
        expect(r.x + r.w).toBeLessThanOrEqual(g.inner.x + g.inner.w + 1e-9);
      }
    const a = t.tiles.get("AAPL");
    expect(a && hitTest(t.tiles, a.x + 1, a.y + 1)).toBe("AAPL");
    expect(hitTest(t.tiles, -5, -5)).toBeNull();
  });

  it("maps moves onto the 7-step ramp", () => {
    expect(heatIndex(null, 3)).toBe(0);
    expect(heatIndex(0.4, 3)).toBe(0);
    expect(heatIndex(1.2, 3)).toBe(1);
    expect(heatIndex(-2.1, 3)).toBe(-2);
    expect(heatIndex(9, 3)).toBe(3);
    expect(heatIndex(-9, 3)).toBe(-3);
  });
});

describe("GLCO model", () => {
  it("computes changes from the host's reference closes and keeps nulls for unserved rows", () => {
    const snap = decodeIndexSnapshot(demoIndexSnapshot(GLCO_DEFAULT));
    expect(snap.rows).toHaveLength(GLCO_CONTRACTS.length);
    const byId = new Map<string, IndexSnapshotRow>(snap.rows.map((r) => [r.instrument, r]));
    const cl = byId.get("cmd:CL");
    expect(cl?.ma50).not.toBeNull();
    byId.delete("cmd:GF");
    const rows = glcoRows(byId);
    expect(rows.map((r) => r.group).filter((g, i, a) => a.indexOf(g) === i)).toEqual(["Energy", "Metals", "Agriculture", "Livestock"]);
    const wti = rows.find((r) => r.contract.id === "cmd:CL");
    expect(wti?.chgPct).toBeCloseTo(((cl?.last ?? 0) / (cl?.prevClose ?? 1) - 1) * 100, 9);
    expect(wti?.vsMa50Pct).toBeCloseTo(((cl?.last ?? 0) / (cl?.ma50 ?? 1) - 1) * 100, 9);
    const gf = rows.find((r) => r.contract.id === "cmd:GF");
    expect([gf?.last, gf?.chgPct, gf?.ytdPct]).toEqual([null, null, null]);
    expect(glcoSourceText(rows)).toContain("1 without a source");
  });

  it("shows spreads as dashes (licensed curve)", () => {
    const cols = glcoColumns("spreads");
    const rows = glcoRows(new Map());
    for (const id of ["m1m2", "m1m2pct", "curve"]) expect(cols.find((c) => c.id === id)?.text(rows[0] as never)).toBe("—");
    expect(glcoColumns("averages").map((c) => c.id)).toContain("ma200");
  });
});

describe("movers decode and model", () => {
  it("decodes ranked rows and per-class status, and filters by class and direction", () => {
    const m = decodeMovers(demoMovers("MOST.DEFAULT", { market: "BR", window: "5D", n: "5" }));
    expect(m.market).toBe("BR");
    expect(m.window).toBe("5D");
    expect(m.classes.map((c) => c.assetClass)).toEqual(["equity"]);
    const gainers = moverRows(m, "equity", "gainers");
    expect(gainers.length).toBeGreaterThan(0);
    expect(gainers.length).toBeLessThanOrEqual(5);
    expect(gainers.map((r) => r.rank)).toEqual(gainers.map((_, i) => i + 1));
    expect(gainers.every((r) => r.chgPct > 0)).toBe(true);
    const both = moverRows(m, "equity", "both");
    expect(both.map((r) => r.direction).filter((d, i, a) => a.indexOf(d) === i)).toEqual(["gainers", "losers"]);
    expect(classState(m, "equity", "gainers", gainers)).toBeNull();
    expect(classState(m, "fx", "gainers", [])?.lead).toBe("No source for FX movers yet.");
    const gold = { ...(gainers[0] as NonNullable<(typeof gainers)[0]>), assetClass: "commodity", instrument: "cmd:GC", name: "GC" };
    expect(moverName(gold)).toBe("Gold");
  });

  it("says personal use is needed when the host has no source", () => {
    const buf = encodeTable([{ name: "instrument", type: "utf8", values: [] }], {
      [STATUS_KEY]: JSON.stringify({ market: "US", window: "1D", refreshing: false, classes: [{ asset_class: "equity", state: "unavailable", reason: "NO_SOURCE", source: null, personal_use: false, known_at: null, delay_minutes: null, universe_size: 0 }] }),
    });
    const m = decodeMovers(buf);
    expect(m.rows).toEqual([]);
    expect(classState(m, "equity", "gainers", [])?.lead).toBe("Equities movers need personal-use sources.");
    expect(moversUnsettled(m)).toBe(false);
  });

  it("treats a capture withheld by the as-of cutoff as loading and asks again soon", () => {
    const buf = encodeTable([{ name: "instrument", type: "utf8", values: [] }], {
      [STATUS_KEY]: JSON.stringify({ market: "BR", window: "1D", refreshing: false, classes: [{ asset_class: "equity", state: "unavailable", reason: "NOT_KNOWN_AS_OF", source: null, personal_use: false, known_at: null, delay_minutes: null, universe_size: 0 }] }),
    });
    const m = decodeMovers(buf);
    expect(moversUnsettled(m)).toBe(true);
    expect(classState(m, "equity", "gainers", [])?.lead).toBe("Loading equities movers…");
  });
});

describe("heatmap and grid decode", () => {
  it("decodes members, the index move and the source", () => {
    const hm = decodeHeatmap(demoHeatmap("IDX.IBOV"));
    expect(hm.index).toBe("IBOV");
    expect(hm.rows).toHaveLength(40);
    expect(hm.indexChgPct).not.toBeNull();
    expect(hm.source.state).toBe("live");
    expect(hm.rows[0]?.currency).toBe("BRL");
  });

  it("decodes per-series status and bars, and reports unknown ids", () => {
    const ids = ["idx:SPX", "idx:NOPE"];
    const g = decodeGridBars(demoGridBars("GRID.WEI", { ids: ids.join(","), range: "5D" }));
    expect(g.range).toBe("5D");
    const spx = g.series.get("idx:SPX");
    expect(spx?.close.length).toBe(130);
    expect(spx?.ms).toEqual([...(spx?.ms ?? [])].sort((a, b) => a - b));
    expect(g.series.get("idx:NOPE")?.reason).toBe("UNKNOWN_INSTRUMENT");
    const u = GRID_UNIVERSES[0];
    const item = u?.items.find((i) => i.id === "idx:SPX");
    if (item === undefined) throw new Error("no SPX item");
    const c = cellSummary(item, spx);
    expect(c.status).toBeNull();
    expect(c.chgPct).toBeCloseTo(((spx?.last ?? 0) / (spx?.baseClose ?? 1) - 1) * 100, 9);
    expect(cellSummary(item, undefined).status).toBe("loading…");
    expect(cellSummary(item, { ...(spx as NonNullable<typeof spx>), state: "unavailable", reason: "NO_SOURCE", close: [], ms: [] }).status).toBe("needs personal use");
  });

  it("lays cells out in as many columns as fit", () => {
    expect(cellLayout(500, 7).cols).toBe(2);
    expect(cellLayout(500, 7).height).toBe(4 * 96);
    expect(cellLayout(50, 3).cols).toBe(1);
    expect(cellLayout(700, 5).cells[4]).toEqual({ x: 0, y: 96, w: 175, h: 96 });
    expect(cellLayout(700, 5).cells[3]).toEqual({ x: 525, y: 0, w: 175, h: 96 });
  });

  it("matches the host's GRID universe sizes (≤ 40 ids per request)", () => {
    expect(GRID_UNIVERSES.map((u) => u.items.length)).toEqual([22, 26, 30, 20]);
  });
});
