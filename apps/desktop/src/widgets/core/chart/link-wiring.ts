// Linked-chart wiring (SPEC-0008 §4.4.3 "Wiring", "On mount"): joins the pack-local link hub, publishes
// the hovered bar's shared-axis second and user-initiated visible ranges, and applies what the other
// charts of the link group publish. Only seconds and ranges travel on the bus (S4).
import type { IChartApi, ISeriesApi, MouseEventParams, SeriesType, Time } from "lightweight-charts";
import type { Bars, ScopeClass } from "./core/types";
import type { LinkHandle, LinkHub } from "./link/hub";
import { linkHub } from "./link/hub";
import type { LinkRange } from "./link/logic";
import { barTolerance, clampRange, dayMid, floorIndex, linkSec, mountAction, nearestIndex, nearestWithin, sameRange } from "./link/logic";

/** The receiver's bar period: D, W or M bars, or intraday (`I`). */
export type LinkPeriod = "D" | "W" | "M" | "I";

export interface LinkWiringOptions {
  readonly chart: IChartApi;
  /** The main price series (crosshair target); null before the first load. */
  getSeries(): ISeriesApi<SeriesType> | null;
  /** The bars currently displayed; null before the first load. */
  getBars(): Bars | null;
  getScope(): ScopeClass;
  /** W/M receivers resolve an incoming day to the week/month holding it (floor), never to the
   *  nearest period start, which would be the next period for its second half. Defaults to `D`. */
  getPeriod?(): LinkPeriod;
  /** Read on every message (`ctx.tickerGroup`). */
  getGroup(): string;
  /** The per-panel Link toggle. */
  isEnabled(): boolean;
  /** The widget's setVisible state (§4.2): a hidden chart neither repaints for nor publishes to its
   *  group; ranges received meanwhile are applied on show. Defaults to always visible. */
  isVisible?(): boolean;
  /** Defaults to the pack's module-level hub. */
  readonly hub?: LinkHub;
}

export interface LinkWiring {
  /** After a load or a range/interval change: follows `mountAction(prevKey, key, group range)`. */
  afterLoad(key: string): void;
  /** The next `afterLoad` counts as part of the mount again (e.g. a settings-restored interval right
   *  after the first load): it applies the group's range instead of publishing its own. */
  resetMount(): void;
  /** Runs a visible-range change made by the widget itself: it is never published as user input. */
  programmatic(fn: () => void): void;
  /** Re-applies the group's last range (e.g. when the Link toggle is turned back on). */
  applyGroupRange(): void;
  /** After the widget re-applied its local range outside a load (first layout of the plot): repeats
   *  the last `afterLoad` decision, so a group range applied on mount ('apply') wins over the local
   *  default and a range changed in this panel ('publish') reaches the group. */
  resync(): void;
  /** Publishes the current visible range as user input (e.g. drawing tool 8 "Reset zoom", run through
   *  `programmatic`); the chart's own delayed range event for it is not published again. `key`, when
   *  given, becomes the mount key compared by the next `afterLoad`. */
  publishCurrent(key?: string): void;
  /** Mirrors the widget's setVisible: on show, applies the group range received while hidden. */
  setVisible(visible: boolean): void;
  dispose(): void;
}

function timeNumber(t: Time | undefined): number | null {
  return typeof t === "number" && Number.isFinite(t) ? t : null;
}

export function wireLink(opts: LinkWiringOptions): LinkWiring {
  const hub = opts.hub ?? linkHub;
  const { chart } = opts;
  const ts = chart.timeScale();
  let disposed = false;
  let prevKey: string | undefined;
  let depth = 0;
  let lastProgrammatic: LinkRange | null = null;
  let lastRemoteTime: number | null = null;
  let suppressLeave = false;
  let cache: { times: Float64Array; scope: ScopeClass; link: Float64Array } | null = null;
  let lastAction: "publish" | "apply" | "none" | null = null;
  /** A range received (or due on mount) while hidden; applied on show. */
  let pending: LinkRange | null = null;
  let shownState = true;
  const isVisible = (): boolean => shownState && (opts.isVisible?.() ?? true);
  const coarse = (): boolean => {
    const p = opts.getPeriod?.();
    return p === "W" || p === "M";
  };

  const linkTimes = (bars: Bars): Float64Array => {
    const scope = opts.getScope();
    if (cache !== null && cache.times === bars.time && cache.scope === scope && cache.link.length === bars.length) return cache.link;
    const link = new Float64Array(bars.length);
    for (let i = 0; i < bars.length; i++) link[i] = linkSec(bars.time[i] ?? Number.NaN, scope);
    cache = { times: bars.time, scope, link };
    return link;
  };

  const toLink = (r: { from: Time; to: Time } | null): LinkRange | null => {
    if (r === null) return null;
    const from = timeNumber(r.from);
    const to = timeNumber(r.to);
    if (from === null || to === null) return null;
    const scope = opts.getScope();
    return { from: linkSec(from, scope), to: linkSec(to, scope) };
  };

  const currentRange = (): LinkRange | null => toLink(ts.getVisibleRange());

  const clearCrosshair = (): void => {
    suppressLeave = true;
    lastRemoteTime = null;
    chart.clearCrosshairPosition();
  };

  const applyRange = (range: LinkRange): void => {
    const bars = opts.getBars();
    if (bars === null || bars.length < 2) return;
    const L = linkTimes(bars);
    const c = clampRange(L, range, coarse() ? "floor" : "nearest");
    if (c === null) return;
    if (sameRange(c, currentRange(), barTolerance(L))) return;
    const i0 = nearestIndex(L, c.from);
    const i1 = nearestIndex(L, c.to);
    const from = bars.time[i0];
    const to = bars.time[i1];
    if (from === undefined || to === undefined) return;
    run(() => ts.setVisibleRange({ from: from as Time, to: to as Time }));
  };

  const member = {
    getGroup: (): string => opts.getGroup(),
    isEnabled: (): boolean => !disposed && opts.isEnabled(),
    onCrosshair(sec: number | null): void {
      // A hidden chart does not repaint for a peer's pointer (§4.2); a stale remote crosshair is
      // cleared on show.
      if (disposed || !isVisible()) return;
      const bars = opts.getBars();
      const series = opts.getSeries();
      if (sec === null || bars === null || series === null) {
        clearCrosshair();
        return;
      }
      const i =
        opts.getScope() !== "D"
          ? nearestWithin(bars.time, sec)
          : coarse()
            ? floorIndex(linkTimes(bars), dayMid(sec))
            : nearestIndex(linkTimes(bars), dayMid(sec));
      const close = i < 0 ? Number.NaN : (bars.close[i] ?? Number.NaN);
      const t = i < 0 ? Number.NaN : (bars.time[i] ?? Number.NaN);
      if (!Number.isFinite(close) || !Number.isFinite(t)) {
        clearCrosshair();
        return;
      }
      lastRemoteTime = t;
      suppressLeave = false;
      chart.setCrosshairPosition(close, t as Time, series);
    },
    onRange(range: LinkRange): void {
      if (disposed) return;
      if (!isVisible()) {
        pending = { from: range.from, to: range.to };
        return;
      }
      applyRange(range);
    },
  };
  const handle: LinkHandle = hub.join(member);

  function run(fn: () => void): void {
    depth++;
    try {
      fn();
    } finally {
      depth--;
    }
    lastProgrammatic = currentRange();
  }

  const onCrosshairMove = (param: MouseEventParams): void => {
    if (disposed || !isVisible()) return;
    const t = timeNumber(param.time);
    if (t === null || param.point === undefined) {
      if (suppressLeave) {
        suppressLeave = false;
        return;
      }
      handle.publishCrosshair(null);
      return;
    }
    if (lastRemoteTime !== null && t === lastRemoteTime) return;
    lastRemoteTime = null;
    suppressLeave = false;
    handle.publishCrosshair(linkSec(t, opts.getScope()));
  };

  const onRangeChange = (r: { from: Time; to: Time } | null): void => {
    if (disposed || depth > 0 || !isVisible()) return;
    const lr = toLink(r);
    const bars = opts.getBars();
    if (lr === null || bars === null) return;
    if (lastProgrammatic !== null && sameRange(lr, lastProgrammatic, barTolerance(linkTimes(bars)))) return;
    lastProgrammatic = null;
    handle.publishRange(lr);
  };

  chart.subscribeCrosshairMove(onCrosshairMove);
  ts.subscribeVisibleTimeRangeChange(onRangeChange as never);

  const publishCurrentRange = (): void => {
    if (!isVisible()) return;
    const cur = currentRange();
    if (cur === null) return;
    // The chart's own (possibly delayed) range event for this range is then recognised and dropped.
    lastProgrammatic = cur;
    handle.publishRange(cur);
  };

  const applyGroup = (): void => {
    if (disposed || !opts.isEnabled()) return;
    const r = hub.lastRange(opts.getGroup());
    if (r === undefined) return;
    if (!isVisible()) {
      pending = { from: r.from, to: r.to };
      return;
    }
    pending = null;
    applyRange(r);
  };

  return {
    afterLoad(key) {
      if (disposed) return;
      const group = opts.getGroup();
      const action = mountAction(prevKey, key, hub.lastRange(group));
      prevKey = key;
      lastAction = action;
      if (action === "publish") publishCurrentRange();
      else if (action === "apply") applyGroup();
    },
    resetMount() {
      prevKey = undefined;
      lastAction = null;
    },
    programmatic(fn) {
      run(fn);
    },
    applyGroupRange() {
      applyGroup();
    },
    resync() {
      if (disposed) return;
      if (lastAction === "publish") publishCurrentRange();
      else applyGroup();
    },
    publishCurrent(key) {
      if (disposed) return;
      if (key !== undefined) prevKey = key;
      publishCurrentRange();
    },
    setVisible(visible) {
      if (disposed || visible === shownState) return;
      shownState = visible;
      if (!visible) return;
      if (lastRemoteTime !== null) clearCrosshair();
      if (pending !== null) {
        const r = hub.lastRange(opts.getGroup()) ?? pending;
        pending = null;
        if (opts.isEnabled()) applyRange(r);
      }
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      handle.leave();
      chart.unsubscribeCrosshairMove(onCrosshairMove);
      ts.unsubscribeVisibleTimeRangeChange(onRangeChange as never);
      cache = null;
    },
  };
}
