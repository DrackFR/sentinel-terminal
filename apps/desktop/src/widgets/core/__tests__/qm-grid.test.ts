// @vitest-environment node
// QM grid configuration (SPEC-0008 §4.5 Columns / Missing values, §4.5.1 Sort and `Time`), the
// Datagrid header-click reading, and the #89 shim (SPEC-0020 A6.1 lifecycle stand-in, A6.4 `lost`).
// The view-config expressions are also run on the real Perspective 5.12.0 engine (Node build), so
// the §4.5.1 vectors are checked where they are computed, not on a stand-in.
import { afterEach, describe, expect, it, vi } from "vitest";
import { encodeColumns, readSchema } from "../data/arrow";
import { emptyTableBuffer, sortGesture } from "../qm/grid";
import {
  buildViewConfig,
  displayLabels,
  exchangeClock,
  FRESH_COLUMN_NAME,
  GRID_COLUMNS,
  missingFlagFor,
  sanitizeReference,
  sortConfig,
  TIME_EXPR,
  viewHeaders,
  viewKeys,
  zoneOffsetMs,
} from "../qm/grid-columns";
import { PERFORMANCE_COLUMNS, QUOTE_COLUMNS } from "../qm/lists/columns";
import { leaseLost, restoreViewer, type RestorableViewer } from "../qm/perspective-89";
import { engine } from "./helpers/qm-fakes";
import type { PerspectiveLease } from "../../../ui/engines/perspective";

vi.mock("../../../ui/engines/perspective", async () => (await import("./helpers/qm-fakes")).fakePerspectiveModule());

const base = { table: "t1", mode: "quote" as const, cols: null, sort: null, filter: "" };

afterEach(() => engine.reset());

describe("QM view config", () => {
  it("Quote and Performance column sets are exactly §4.5, named by their headers", () => {
    expect(viewKeys("quote", null)).toEqual(QUOTE_COLUMNS.map((c) => c.key));
    expect(viewHeaders(viewKeys("quote", null))).toEqual(["Symbol", "Class", "Last", "Net", "%", "Bid", "Ask", "Volume", "Time", ""]);
    expect(viewHeaders(viewKeys("performance", ["last", "symbol"]))).toEqual(["Symbol", "Last", "%", "5D %", "1M %", "YTD %", "52W range"]);
    expect(buildViewConfig(base).columns).toEqual(["Symbol", "Class", "Last", "Net", "%", "Bid", "Ask", "Volume", "Time", FRESH_COLUMN_NAME]);
    expect(FRESH_COLUMN_NAME).toBe(" "); // a blank header without pack styling (§4.5 "freshness dot" header is empty)
    expect(buildViewConfig({ ...base, mode: "performance" }).columns).toEqual(PERFORMANCE_COLUMNS.map((c) => c.header));
    const cfg = buildViewConfig(base);
    expect(cfg.plugin).toBe("Datagrid");
    expect(cfg.table).toBe("t1");
    expect(cfg.sort).toEqual([["list_index", "asc"]]);
    expect(cfg.filter).toEqual([]);
    expect(cfg.plugin_config).toEqual({ edit_mode: "READ_ONLY" });
  });

  it("a stored column set is honoured with Symbol and Last re-inserted", () => {
    expect(buildViewConfig({ ...base, cols: ["volume", "pct"] }).columns).toEqual(["Symbol", "Last", "Volume", "%"]);
  });

  it("change expressions read only table columns and never substitute 0 for a missing reference", () => {
    const ex = buildViewConfig(base).expressions;
    expect(ex["Symbol"]).toBe('"symbol"');
    expect(ex["Net"]).toBe('"last" - "prev_close"');
    expect(ex["%"]).toBe('("last" - "prev_close") / abs("prev_close") * 100');
    expect(ex["5D %"]).toContain('"close_5d"');
    expect(ex["1M %"]).toContain('"close_1m"');
    expect(ex["YTD %"]).toContain('"ytd_base"');
    expect(ex["52W range"]).toContain('"hi_52w"');
    expect(ex["updated_utc"]).toBe('datetime(floor("timestamp_ns" / 1000000))');
    expect(ex["Time"]).toBe(TIME_EXPR);
    for (const [name, expr] of Object.entries(ex)) {
      for (const other of GRID_COLUMNS) expect(expr, name).not.toContain(`"${other.name}"`); // no expression reads another
      if (name === "Time") continue; // the Time formatter branches on the day (checked on the engine below)
      expect(expr, name).not.toMatch(/coalesce|is_null|else/); // value expressions: nulls propagate, nothing defaults to 0
    }
  });

  it("formatting comes from columns_config only: prices, signed changes coloured by sign (theme --up/--down), compact volume, 52W bar", () => {
    const cc = buildViewConfig(base).columns_config;
    expect(cc["Last"]).toEqual({ fg_mode: "disabled", number_format: { minimumFractionDigits: 2, maximumFractionDigits: 2 } });
    expect(cc["Net"]).toEqual({ fg_mode: "color", number_format: { minimumFractionDigits: 2, maximumFractionDigits: 2, signDisplay: "exceptZero" } });
    expect(cc["%"]?.["fg_mode"]).toBe("color");
    // minimumFractionDigits 0: the viewer otherwise merges its default 2 and the renderer throws (found in the browser).
    expect(cc["Volume"]).toEqual({ fg_mode: "disabled", number_format: { notation: "compact", minimumFractionDigits: 0, maximumFractionDigits: 1 } });
    expect(buildViewConfig({ ...base, mode: "performance" }).columns_config["52W range"]).toEqual({ fg_mode: "bar", fg_gradient: 1 });
    // No colour value is ever passed: sign colours come from the engine theme.
    expect(JSON.stringify(cc)).not.toMatch(/fg_color|bg_color|bg_mode|#|rgb|hsl/);
  });

  it("reference sanitising: 0 or non-finite bases and an empty 52W range become null (missing)", () => {
    expect(sanitizeReference({ prevClose: 0, ytdBase: Number.NaN, hi52w: 5, lo52w: 5, close5d: null, close1m: 10 })).toEqual({
      prev_close: null,
      ytd_base: null,
      hi_52w: null,
      lo_52w: null,
      close_5d: null,
      close_1m: 10,
    });
    expect(sanitizeReference({ prevClose: 9, ytdBase: 8, hi52w: 12, lo52w: 4, close5d: 7, close1m: 6 })).toEqual({
      prev_close: 9,
      ytd_base: 8,
      hi_52w: 12,
      lo_52w: 4,
      close_5d: 7,
      close_1m: 6,
    });
  });

  it("sort: perspectiveSort's flag/list-index layout, mapped to the header column (Time to the hidden datetime), flag over table inputs", () => {
    expect(sortConfig(null)).toEqual({ expressions: {}, sort: [["list_index", "asc"]] });
    expect(sortConfig({ key: "pct", dir: "desc" })).toEqual({
      expressions: { __missing_pct: 'if (is_null("last") or is_null("prev_close")) { 1 } else { 0 }' },
      sort: [
        ["__missing_pct", "asc"],
        ["%", "desc"],
        ["list_index", "asc"],
      ],
    });
    expect(sortConfig({ key: "time", dir: "asc" }).sort).toEqual([["__missing_time", "asc"], ["updated_utc", "asc"], ["list_index", "asc"]]);
    const last = GRID_COLUMNS.find((c) => c.key === "last");
    if (last === undefined) throw new Error("last");
    expect(missingFlagFor(last)).toBe('if (is_null("last")) { 1 } else { 0 }');
    const cfg = buildViewConfig({ ...base, sort: { key: "last", dir: "asc" } });
    expect(cfg.sort).toEqual([["__missing_last", "asc"], ["Last", "asc"], ["list_index", "asc"]]);
    expect(cfg.expressions["__missing_last"]).toBeDefined();
  });

  it("Datagrid header clicks map to the §4.5.1 rotation: a column, a cleared sort, or a revert", () => {
    expect(sortGesture([["%", "desc"]])).toEqual({ kind: "column", key: "pct" });
    expect(sortGesture([["Time", "asc"]])).toEqual({ kind: "column", key: "time" });
    expect(sortGesture([])).toEqual({ kind: "clear" });
    expect(sortGesture([[FRESH_COLUMN_NAME, "desc"]])).toEqual({ kind: "revert" });
    expect(sortGesture([["__missing_pct", "asc"], ["list_index", "asc"]])).toEqual({ kind: "revert" });
    expect(sortGesture([["__missing_last", "asc"], ["Last", "desc"], ["list_index", "asc"]])).toEqual({ kind: "column", key: "last" });
  });

  it("filter upper-cases into a Symbol contains term; display labels are unique and FIGI-free", () => {
    expect(buildViewConfig({ ...base, filter: " nv " }).filter).toEqual([["Symbol", "contains", "NV"]]);
    expect(displayLabels([{ symbol: "SHEL" }, { symbol: "NVDA" }, { symbol: "SHEL" }, { symbol: "SHEL (2)" }, { symbol: "SHEL" }])).toEqual([
      "SHEL",
      "NVDA",
      "SHEL (2)",
      "SHEL (2) (2)",
      "SHEL (3)",
    ]);
  });

  it("exchange clock: zone offset and local day of the MIC's zone at the clock (UTC for unknown MICs)", () => {
    const now = Date.parse("2026-12-07T15:45:01Z");
    expect(exchangeClock("XNYS", now)).toEqual({ offsetMs: -5 * 3_600_000, day: Math.floor((now - 5 * 3_600_000) / 86_400_000) });
    expect(exchangeClock("BVMF", now).offsetMs).toBe(-3 * 3_600_000);
    expect(exchangeClock("XTKS", now).offsetMs).toBe(9 * 3_600_000);
    expect(exchangeClock(null, now)).toEqual({ offsetMs: 0, day: Math.floor(now / 86_400_000) });
    expect(exchangeClock("XCRY", now).offsetMs).toBe(0);
    expect(zoneOffsetMs("America/New_York", Date.parse("2026-07-01T12:00:00Z"))).toBe(-4 * 3_600_000); // DST
  });

  it("the table is created from an empty Arrow stream with the quote stream's types (i64 time)", () => {
    const schema = readSchema(emptyTableBuffer());
    const byName = new Map(schema.map((c) => [c.name, c.type]));
    expect(byName.get("figi")).toBe("utf8");
    expect(byName.get("timestamp_ns")).toBe("i64");
    for (const c of ["bid", "ask", "last", "bid_size", "ask_size", "volume", "prev_close", "ytd_base", "hi_52w", "lo_52w", "close_5d", "close_1m", "list_index", "tz_offset_ms", "local_day"]) {
      expect(byName.get(c), c).toBe("f64");
    }
    expect(byName.get("symbol")).toBe("utf8");
    expect(byName.get("class")).toBe("utf8");
    expect(byName.get("fresh")).toBe("utf8");
  });
});

interface EngineView {
  to_columns(): Promise<Record<string, unknown[]>>;
  delete(): Promise<void>;
}
interface EngineTable {
  update(data: ArrayBuffer | Record<string, unknown[]>): Promise<void>;
  view(config: Record<string, unknown>): Promise<EngineView>;
  delete(): Promise<void>;
}

describe("view config on the real Perspective 5.12.0 engine (Node build)", () => {
  const NOW = Date.parse("2026-12-07T15:45:01Z");
  const NY = -5 * 3_600_000;
  const SP = -3 * 3_600_000;
  const day = (off: number): number => Math.floor((NOW + off) / 86_400_000);

  async function engineTable(): Promise<EngineTable> {
    const specifier = "@perspective-dev/client/node";
    const psp = ((await import(/* @vite-ignore */ specifier)) as { default: { table(data: ArrayBuffer, o: { index: string }): Promise<EngineTable> } }).default;
    return psp.table(emptyTableBuffer(), { index: "figi" });
  }

  function quotes(rows: readonly { figi: string; iso: string | null; last: number | null }[]): ArrayBuffer {
    return encodeColumns(
      [
        { name: "figi", nullable: false, col: { type: "utf8", values: rows.map((r) => r.figi) } },
        { name: "timestamp_ns", nullable: true, col: { type: "i64", values: rows.map((r) => (r.iso === null ? null : BigInt(Date.parse(r.iso)) * 1_000_000n)) } },
        { name: "last", nullable: true, col: { type: "f64", values: rows.map((r) => r.last ?? Number.NaN) } },
      ],
      rows.length,
    );
  }

  it("§4.5.1 Time vectors, missing values stay missing, and the sort vector keeps missing rows last", async () => {
    const t = await engineTable();
    try {
      await t.update(
        quotes([
          { figi: "a", iso: "2026-12-07T15:44:59Z", last: 2 },
          { figi: "b", iso: "2026-12-04T21:00:00Z", last: null },
          { figi: "c", iso: "2026-12-07T03:00:00Z", last: 5 },
          { figi: "d", iso: "2026-12-07T13:05:00Z", last: 2 },
          { figi: "e", iso: null, last: 1 },
        ]),
      );
      await t.update({
        figi: ["a", "b", "c", "d", "e"],
        symbol: ["A", "B", "C", "D", "E"],
        list_index: [0, 1, 2, 3, 4],
        prev_close: [1, 1, 1, null, null],
        tz_offset_ms: [NY, NY, NY, SP, NY],
        local_day: [day(NY), day(NY), day(NY), day(SP), day(NY)],
        fresh: ["A", "S", null, "L", "*"],
      });
      const cfg = buildViewConfig(base);
      const view = await t.view({ columns: cfg.columns, expressions: cfg.expressions, sort: cfg.sort });
      const cols = await view.to_columns();
      await view.delete();
      expect(cols["Symbol"]).toEqual(["A", "B", "C", "D", "E"]);
      // XNYS 15:44:59Z → 10:44:59; 12/04 21:00Z → 12/04; 12/07 03:00Z → 12/06; BVMF 13:05Z → 10:05:00; null → missing.
      expect(cols["Time"]).toEqual(["10:44:59", "12/04", "12/06", "10:05:00", null]);
      expect(cols["Net"]).toEqual([1, null, 4, null, null]);
      expect(cols[FRESH_COLUMN_NAME]).toEqual(["A", "S", null, "L", "*"]);
      // §4.5.1 vector on Last: a = 2, b = ∅, c = 5, d = 2 → desc c, a, d, b; asc a, d, c, b (e = 1 included).
      for (const [dir, order] of [
        ["desc", ["C", "A", "D", "E", "B"]],
        ["asc", ["E", "A", "D", "C", "B"]],
      ] as const) {
        const s = buildViewConfig({ ...base, sort: { key: "last", dir } });
        const v = await t.view({ columns: s.columns, expressions: s.expressions, sort: s.sort });
        expect((await v.to_columns())["Symbol"], dir).toEqual(order);
        await v.delete();
      }
    } finally {
      await t.delete();
    }
  }, 30_000);
});

describe("#89 shim (qm/perspective-89.ts): SPEC-0020 A6.1 / A6.4 against the pre-M2.1 engine", () => {
  type Rec = RestorableViewer & { readonly log: string[]; connected: boolean };
  function fakeViewer(opts: { loadFails?: boolean } = {}): Rec {
    const log: string[] = [];
    let fails = opts.loadFails === true;
    const v = {
      log,
      connected: true,
      get isConnected() {
        return v.connected;
      },
      load: async (c: unknown) => {
        log.push(`load:${String(c)}`);
        if (fails) {
          fails = false;
          throw new Error("load failed");
        }
      },
      restore: async (cfg: object) => {
        log.push(`restore:${JSON.stringify(cfg)}`);
      },
      flush: async () => {
        log.push("flush");
      },
      resize: async () => {
        log.push("resize");
      },
    };
    return v as unknown as Rec;
  }
  const lease = (client: string): PerspectiveLease => ({ client, release: () => undefined }) as unknown as PerspectiveLease;

  it("stand-in: load(client) once per viewer, then restore, flush, resize in order; never a draw", async () => {
    const v = fakeViewer();
    const l = lease("c1");
    await restoreViewer(v, l, { table: "t" });
    await restoreViewer(v, l, { table: "t", sort: [] });
    expect(v.log).toEqual(["load:c1", 'restore:{"table":"t"}', "flush", "resize", 'restore:{"table":"t","sort":[]}', "flush", "resize"]);
  });

  it("stand-in: an unmounted viewer or another lease's viewer rejects with fixed texts and calls nothing", async () => {
    const v = fakeViewer();
    v.connected = false;
    await expect(restoreViewer(v, lease("c1"), {})).rejects.toThrow("perspective viewer is not mounted");
    expect(v.log).toEqual([]);
    v.connected = true;
    await restoreViewer(v, lease("c1"), {});
    v.log.length = 0;
    await expect(restoreViewer(v, lease("c2"), {})).rejects.toThrow("perspective viewer belongs to another lease");
    expect(v.log).toEqual([]);
  });

  it("stand-in: a rejected load is forgotten, so the next restore loads again", async () => {
    const v = fakeViewer({ loadFails: true });
    await expect(restoreViewer(v, lease("c1"), {})).rejects.toThrow("load failed");
    await restoreViewer(v, lease("c1"), {});
    expect(v.log).toEqual(["load:c1", "load:c1", "restore:{}", "flush", "resize"]);
  });

  it("uses the engine's restorePerspectiveViewer as soon as the module exports it (M2.1)", async () => {
    engine.exportRestore = true;
    const v = fakeViewer();
    (v as unknown as { client?: unknown; applyConfig(c: object): void }).applyConfig = () => undefined;
    const l = lease("c1");
    await restoreViewer(v, l, { table: "t" });
    expect(engine.helperCalls).toHaveLength(1);
    expect(engine.helperCalls[0]?.lease).toBe(l);
    expect(v.log).toEqual([]);
  });

  it("leaseLost returns the lease's `lost` promise, or null on a pre-M2.1 lease", () => {
    const lost = new Promise<never>(() => undefined);
    expect(leaseLost({ ...(lease("c") as object), lost } as unknown as PerspectiveLease)).toBe(lost);
    expect(leaseLost(lease("c"))).toBeNull();
  });
});
