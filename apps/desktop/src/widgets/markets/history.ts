// HP (historical prices) and BETA (regression against a benchmark), SPEC-0021 A6. Both read stored
// daily bars through `fetch_ohlcv_arrow` (S3/S4: the host syncs, storage serves; known_at <= asOfUtc,
// D3). An empty store asks the host to sync the listing once, then re-reads. Demo bars come only from
// the DEMO adapter and are badged.
import type { DataHubClient, WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { DASH, fmtCompact, fmtNumber } from "../../ui/format";
import { KeyValue } from "../../ui/KeyValue";
import { Segmented } from "../../ui/Segmented";
import { h } from "../../ui/types";
import { decodeOhlcvArrow, isPersonalUseArrow } from "../core/chart/arrow_ohlcv_adapter";
import type { Bars } from "../core/chart/core/types";
import { withDemoFallback, type DemoHub } from "../core/data/demo-hub";
import { demoSecurityBySymbol } from "../core/data/demo-securities";
import { parseListing, syncDailyBars } from "../core/data/host-sync";
import { createMonitorFrame, hostCode } from "../monitors/shared/panel";
import { BETA_WINDOWS, defaultBenchmark, hpRows, regressBeta, type BetaResult, type BetaWindow, type HpRow } from "./model";

export const NO_SECURITY_LEAD = "Load a security first.";
export const NO_SECURITY_REST = "Type a ticker, then the command (e.g. PETR4 B3 HP).";
export const NO_HISTORY_LEAD = "No stored daily bars.";
export const NO_HISTORY_REST = "Sentinel syncs the listing's history; try again once the sync finishes.";
export const NO_BENCHMARK_LEAD = "The benchmark could not be resolved.";
export const FEW_OBSERVATIONS_LEAD = "Too few common sessions for a regression.";

type HpWindow = "1M" | "3M" | "6M" | "1Y" | "5Y";
const HP_WINDOWS: readonly HpWindow[] = ["1M", "3M", "6M", "1Y", "5Y"];
const HP_DAYS: Record<HpWindow, number> = { "1M": 31, "3M": 92, "6M": 183, "1Y": 366, "5Y": 1827 };

const dateOf = (sec: number): string => (Number.isFinite(sec) ? new Date(sec * 1000).toISOString().slice(0, 10) : DASH);
const px = (v: number | null): string => (v === null ? DASH : fmtNumber(v, { dp: 2 }));
const signed = (v: number | null, dp = 2): string =>
  v === null ? DASH : `${v > 0 ? "+" : v < 0 ? "−" : ""}${fmtNumber(Math.abs(v), { dp })}`;
const toneOf = (v: number | null): "up" | "down" | "neutral" => (v === null || v === 0 ? "neutral" : v > 0 ? "up" : "down");

interface Read {
  readonly bars: Bars;
  readonly demo: boolean;
  readonly personal: boolean;
  /** Why the one host sync could not fill an empty store (vault locked, no source, ...). */
  readonly syncError?: { readonly lead: string; readonly rest: string };
}

/** The empty statement for `read`: the sync's own reason when it failed, else the generic one. */
function emptyStatement(read: Read | undefined): { lead: string; rest: string } {
  return read?.syncError ? { lead: read.syncError.lead, rest: read.syncError.rest } : { lead: NO_HISTORY_LEAD, rest: NO_HISTORY_REST };
}

/** Stored daily bars of `figi` known now; one host sync when the store has none. */
async function readDaily(hub: DemoHub, raw: DataHubClient, figi: string, symbol: string, alive: () => boolean, demoMode: boolean): Promise<Read> {
  const once = async (): Promise<Read> => {
    const now = Date.now();
    const buf = await hub.queryArrowBatch({
      kind: "ohlcv",
      figi,
      startNs: 0n,
      endNs: BigInt(now) * 1_000_000n,
      mode: "Raw",
      asOfUtc: new Date(now).toISOString(),
    });
    return { bars: decodeOhlcvArrow(buf), demo: hub.isDemoBuffer(buf), personal: isPersonalUseArrow(buf) };
  };
  const first = await once();
  if (first.bars.length > 0 || first.demo || demoMode || !alive()) return first;
  const res = await syncDailyBars(raw, figi, symbol, alive);
  if (res.kind === "reload" && alive()) return once();
  return res.kind === "error" ? { ...first, syncError: { lead: res.lead, rest: res.rest } } : first;
}

interface Base {
  readonly frame: ReturnType<typeof createMonitorFrame>;
  readonly hub: DemoHub;
  readonly alive: () => boolean;
  readonly parts: { destroy(): void }[];
  provenance(reads: readonly Read[]): void;
}

function base(container: HTMLElement, ctx: WidgetMountContext, className: string, label: string): Base & { unmounted: { v: boolean } } {
  const frame = createMonitorFrame(container, ctx, { className: `mkt-hist ${className}`, label });
  const unmounted = { v: false };
  const hub = withDemoFallback(ctx.dataHub);
  return {
    frame,
    hub,
    unmounted,
    alive: () => !unmounted.v,
    parts: [],
    provenance(reads) {
      const demo = reads.some((r) => r.demo);
      const times = reads.flatMap((r) => (r.bars.length > 0 ? [r.bars.time[r.bars.length - 1] ?? Number.NaN] : [])).filter(Number.isFinite);
      frame.setProvenance({
        demo,
        personalUse: !demo && reads.some((r) => r.personal),
        knownAtMs: times.length > 0 ? Math.max(...times) * 1000 : null,
        refreshing: false,
        provider: "stored daily bars",
      });
    },
  };
}

// ------------------------------------------------------------------------------------------------ HP

export function mountHp(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const b = base(container, ctx, "mkt-hp", "Historical prices");
  const figi = ctx.canonicalFigi ?? "";
  const symbol = ctx.symbolDisplay ?? "";
  let windowId: HpWindow = "3M";
  let read: Read | null = null;
  let table: { el: HTMLElement; destroy(): void } | null = null;
  const seg = Segmented({
    items: HP_WINDOWS.map((w) => ({ id: w, label: w })),
    activeId: windowId,
    size: "sm",
    onSelect: (id) => {
      windowId = id as HpWindow;
      render();
    },
  });
  seg.el.dataset["role"] = "window";
  b.parts.push(seg);
  b.frame.setToolbar([seg.el]);

  function render(): void {
    if (!b.alive()) return;
    table?.destroy();
    table = null;
    if (read === null) return;
    const all = hpRows(read.bars);
    const last = all[0]?.time ?? Number.NaN;
    const rows = all.filter((r) => r.time >= last - HP_DAYS[windowId] * 86_400);
    if (rows.length === 0) {
      b.frame.showEmpty(emptyStatement(read));
      return;
    }
    b.frame.showEmpty(null);
    const cols: Column<HpRow>[] = [
      { id: "date", header: "Date", value: (r) => dateOf(r.time) },
      { id: "open", header: "Open", align: "right", value: (r) => px(r.open) },
      { id: "high", header: "High", align: "right", value: (r) => px(r.high) },
      { id: "low", header: "Low", align: "right", value: (r) => px(r.low) },
      { id: "close", header: "Close", align: "right", value: (r) => px(r.close) },
      { id: "chg", header: "Chg", align: "right", value: (r) => signed(r.chg), tone: (r) => toneOf(r.chg) },
      { id: "chgPct", header: "% Chg", align: "right", value: (r) => signed(r.chgPct), tone: (r) => toneOf(r.chgPct) },
      { id: "volume", header: "Volume", align: "right", value: (r) => (r.volume === null ? DASH : fmtCompact(r.volume)) },
    ];
    table = DataTable<HpRow>({ columns: cols, rows, rowKey: (r) => String(r.time), size: "xs" });
    b.frame.content.replaceChildren(table.el);
    const highs = rows.map((r) => r.high).filter((v): v is number => v !== null);
    const lows = rows.map((r) => r.low).filter((v): v is number => v !== null);
    const first = rows[rows.length - 1]?.close ?? null;
    const lastClose = rows[0]?.close ?? null;
    const period = first !== null && lastClose !== null && first !== 0 ? ((lastClose - first) / first) * 100 : null;
    b.frame.setDetail(
      `${rows.length} sessions · High ${highs.length > 0 ? px(Math.max(...highs)) : DASH} · Low ${lows.length > 0 ? px(Math.min(...lows)) : DASH} · Period ${signed(period)}%`,
    );
    b.provenance([read]);
  }

  async function load(): Promise<void> {
    if (figi === "") {
      b.frame.showEmpty({ lead: NO_SECURITY_LEAD, rest: NO_SECURITY_REST });
      return;
    }
    b.frame.showEmpty({ lead: "Loading…", rest: "" });
    try {
      read = await readDaily(b.hub, ctx.dataHub, figi, symbol, b.alive, b.hub.mockDetected);
    } catch (err) {
      if (!b.alive()) return;
      b.frame.showEmpty({ lead: NO_HISTORY_LEAD, rest: `History unavailable (${hostCode(err).toLowerCase().replace(/_/g, " ")}).` });
      return;
    }
    render();
  }
  void load();

  return {
    unmount() {
      b.unmounted.v = true;
      table?.destroy();
      for (const p of b.parts) p.destroy();
      b.frame.destroy();
    },
    setVisible() {},
  };
}

// ---------------------------------------------------------------------------------------------- BETA

export function mountBeta(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const b = base(container, ctx, "mkt-beta", "Beta");
  const figi = ctx.canonicalFigi ?? "";
  const symbol = ctx.symbolDisplay ?? "";
  const listing = parseListing(symbol);
  const bench = defaultBenchmark(listing?.exchange ?? null);
  let windowId: BetaWindow = "1Y";
  let reads: { sec: Read; bench: Read } | null = null;
  let kv: { el: HTMLElement; destroy(): void } | null = null;
  const seg = Segmented({
    items: BETA_WINDOWS.map((w) => ({ id: w, label: w })),
    activeId: windowId,
    size: "sm",
    onSelect: (id) => {
      windowId = id as BetaWindow;
      render();
    },
  });
  seg.el.dataset["role"] = "window";
  b.parts.push(seg);
  b.frame.setToolbar([seg.el, h("span", "mkt-beta__bench", `vs ${bench.symbol} ${bench.exchange}`)]);

  function scatter(res: BetaResult): SVGSVGElement {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns, "svg");
    const S = 200;
    svg.setAttribute("viewBox", `0 0 ${S} ${S}`);
    svg.setAttribute("class", "mkt-scatter");
    svg.dataset["points"] = String(res.points.length);
    const lim = Math.max(1e-9, ...res.points.flatMap(([x, y]) => [Math.abs(x), Math.abs(y)]));
    const sc = (v: number): number => S / 2 + (v / lim) * (S / 2 - 6);
    for (const [x, y] of res.points) {
      const c = document.createElementNS(ns, "circle");
      c.setAttribute("cx", sc(x).toFixed(1));
      c.setAttribute("cy", (S - sc(y)).toFixed(1));
      c.setAttribute("r", "1.6");
      svg.append(c);
    }
    const line = document.createElementNS(ns, "line");
    const y = (x: number): number => res.alpha * 100 + res.beta * x;
    line.setAttribute("x1", sc(-lim).toFixed(1));
    line.setAttribute("y1", (S - sc(y(-lim))).toFixed(1));
    line.setAttribute("x2", sc(lim).toFixed(1));
    line.setAttribute("y2", (S - sc(y(lim))).toFixed(1));
    line.setAttribute("class", "mkt-scatter__fit");
    svg.append(line);
    return svg;
  }

  function render(): void {
    if (!b.alive() || reads === null) return;
    kv?.destroy();
    kv = null;
    if (reads.sec.bars.length === 0 || reads.bench.bars.length === 0) {
      b.frame.showEmpty(emptyStatement(reads.sec.bars.length === 0 ? reads.sec : reads.bench));
      return;
    }
    const res = regressBeta(reads.sec.bars, reads.bench.bars, windowId);
    if (res === null) {
      b.frame.showEmpty({ lead: FEW_OBSERVATIONS_LEAD, rest: "Try a longer window once more history is stored." });
      return;
    }
    b.frame.showEmpty(null);
    kv = KeyValue({
      groups: [
        {
          title: `${symbol} vs ${bench.symbol} ${bench.exchange} · daily returns`,
          rows: [
            { key: "Beta", value: fmtNumber(res.beta, { dp: 3 }) },
            { key: "Alpha (daily, %)", value: signed(res.alpha * 100, 3) },
            { key: "R²", value: fmtNumber(res.r2, { dp: 3 }) },
            { key: "Correlation", value: fmtNumber(res.correlation, { dp: 3 }) },
            { key: "Observations", value: String(res.n) },
            { key: "Window", value: `${dateOf(res.from)} → ${dateOf(res.to)} (${windowId})` },
          ],
        },
      ],
    });
    kv.el.dataset["beta"] = res.beta.toFixed(6);
    b.frame.content.replaceChildren(kv.el, scatter(res));
    b.frame.setDetail("OLS of simple daily returns on common sessions; raw stored closes.");
    b.provenance([reads.sec, reads.bench]);
  }

  async function benchmarkFigi(): Promise<string | null> {
    if (b.hub.mockDetected) return demoSecurityBySymbol(bench.symbol)?.figi ?? null;
    if (ctx.resolveIdentity === undefined) return null;
    try {
      const id = await ctx.resolveIdentity({ symbol: bench.symbol, exchange: bench.exchange });
      return id?.figi ?? null;
    } catch {
      return null;
    }
  }

  async function load(): Promise<void> {
    if (figi === "") {
      b.frame.showEmpty({ lead: NO_SECURITY_LEAD, rest: "Type a ticker, then the command (e.g. PETR4 B3 BETA)." });
      return;
    }
    b.frame.showEmpty({ lead: "Loading…", rest: "" });
    try {
      const bFigi = await benchmarkFigi();
      if (!b.alive()) return;
      if (bFigi === null) {
        b.frame.showEmpty({ lead: NO_BENCHMARK_LEAD, rest: `${bench.symbol} ${bench.exchange} has no verified FIGI yet.` });
        return;
      }
      const [sec, bm] = await Promise.all([
        readDaily(b.hub, ctx.dataHub, figi, symbol, b.alive, b.hub.mockDetected),
        readDaily(b.hub, ctx.dataHub, bFigi, `${bench.symbol} ${bench.exchange}`, b.alive, b.hub.mockDetected),
      ]);
      reads = { sec, bench: bm };
    } catch (err) {
      if (!b.alive()) return;
      b.frame.showEmpty({ lead: NO_HISTORY_LEAD, rest: `History unavailable (${hostCode(err).toLowerCase().replace(/_/g, " ")}).` });
      return;
    }
    render();
  }
  void load();

  return {
    unmount() {
      b.unmounted.v = true;
      kv?.destroy();
      for (const p of b.parts) p.destroy();
      b.frame.destroy();
    },
    setVisible() {},
  };
}
