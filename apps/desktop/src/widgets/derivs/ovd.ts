// OVD: option volatility overview (SPEC-0021 A5): put/call ratios, ATM IV term structure and the IV smile of
// a selected expiry, from the host's `opt.overview` (the same Yahoo chains as OMON, personal use, delayed).
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { fmtCompact, fmtNumber } from "../../ui/format";
import { TextInput } from "../../ui/TextInput";
import { h } from "../../ui/types";
import { createMonitorFrame, createPoller, hostCode, HOST_DOWN_REST } from "../monitors/shared/panel";
import { decodeOverview, DS_OPT_OVERVIEW, putCall, queryDataset, type ExpirySummary, type Overview, type SmilePoint } from "./data/datasets";
import { daysTo, hostSymbol, isoDay, pctOf, reasonStatement, symbolOf, unsettled } from "./shared";

export const OVD_POLL_MS = 300_000;
export const OVD_REFRESH_MS = 2_000;
const SVG = "http://www.w3.org/2000/svg";

const ivText = (v: number | null): string => (v === null ? fmtNumber(null) : `${fmtNumber(pctOf(v), { dp: 1 })}%`);

/** Polyline points of a smile series in a `w`×`hgt` box; null values break nothing (skipped). */
export function smilePaths(points: readonly SmilePoint[], w: number, hgt: number): { call: string; put: string; minIv: number; maxIv: number } | null {
  const ivs = points.flatMap((p) => [p.callIv, p.putIv]).filter((v): v is number => v !== null);
  if (points.length < 2 || ivs.length === 0) return null;
  const k0 = points[0]?.strike ?? 0;
  const k1 = points[points.length - 1]?.strike ?? 1;
  let lo = Math.min(...ivs);
  let hi = Math.max(...ivs);
  if (hi - lo < 1e-6) {
    lo -= 0.01;
    hi += 0.01;
  }
  const x = (k: number): number => ((k - k0) / (k1 - k0 || 1)) * w;
  const y = (iv: number): number => hgt - ((iv - lo) / (hi - lo)) * hgt;
  const path = (pick: (p: SmilePoint) => number | null): string =>
    points.flatMap((p) => {
      const v = pick(p);
      return v === null ? [] : [`${x(p.strike).toFixed(1)},${y(v).toFixed(1)}`];
    }).join(" ");
  return { call: path((p) => p.callIv), put: path((p) => p.putIv), minIv: lo, maxIv: hi };
}

export function mountOvd(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const hub = ctx.dataHub;
  const frame = createMonitorFrame(container, ctx, { className: "drv-ovd", label: "Option volatility overview" });
  let symbol = symbolOf(ctx, "SPY");
  let data: Overview | null = null;
  let hostError: string | null = null;
  let selected: number | null = null;
  let unmounted = false;
  let seq = 0;

  const symbolInput = TextInput({
    value: symbol,
    size: "sm",
    label: "Underlying",
    onCommit: (v) => {
      const s = hostSymbol(v);
      if (s === null || s === symbol) return;
      symbol = s;
      data = null;
      selected = null;
      render();
      poller.now();
    },
  });
  frame.setToolbar([symbolInput.el]);

  const text = (f: (r: ExpirySummary) => string) => (r: ExpirySummary) => h("span", "", f(r));
  const columns: Column<ExpirySummary>[] = [
    { id: "exp", header: "Expiry", align: "left", width: "minmax(84px, 1.2fr)", value: (r) => r.expiry, render: text((r) => isoDay(r.expiry)) },
    { id: "days", header: "Days", align: "right", width: "minmax(40px, 0.6fr)", value: (r) => Math.max(0, Math.round(daysTo(r.expiry, Date.now()))) },
    { id: "cv", header: "Call vol", align: "right", width: "minmax(56px, 1fr)", value: (r) => r.callVolume, render: text((r) => fmtCompact(r.callVolume)) },
    { id: "pv", header: "Put vol", align: "right", width: "minmax(56px, 1fr)", value: (r) => r.putVolume, render: text((r) => fmtCompact(r.putVolume)) },
    { id: "pcv", header: "P/C vol", align: "right", width: "minmax(52px, 0.8fr)", value: (r) => putCall(r.putVolume, r.callVolume), render: text((r) => fmtNumber(putCall(r.putVolume, r.callVolume), { dp: 2 })) },
    { id: "coi", header: "Call OI", align: "right", width: "minmax(56px, 1fr)", value: (r) => r.callOpenInterest, render: text((r) => fmtCompact(r.callOpenInterest)) },
    { id: "poi", header: "Put OI", align: "right", width: "minmax(56px, 1fr)", value: (r) => r.putOpenInterest, render: text((r) => fmtCompact(r.putOpenInterest)) },
    { id: "pcoi", header: "P/C OI", align: "right", width: "minmax(52px, 0.8fr)", value: (r) => putCall(r.putOpenInterest, r.callOpenInterest), render: text((r) => fmtNumber(putCall(r.putOpenInterest, r.callOpenInterest), { dp: 2 })) },
    { id: "atm", header: "ATM IV", align: "right", width: "minmax(52px, 0.8fr)", value: (r) => r.atmIv, render: text((r) => ivText(r.atmIv)) },
  ];
  const tableHost = h("div", "mon-table drv-ovd__table");
  const table = DataTable<ExpirySummary>({
    columns,
    rows: [],
    rowKey: (r) => String(r.expiry),
    size: "xs",
    onSelect: (key) => {
      selected = Number(key);
      render();
    },
  });
  tableHost.append(table.el);
  const smileBox = h("div", "drv-smile");
  frame.content.append(tableHost, smileBox);

  function drawSmile(s: ExpirySummary | undefined): void {
    smileBox.replaceChildren();
    if (s === undefined) return;
    const W = 320;
    const H = 120;
    const paths = smilePaths(s.smile, W, H);
    const title = h("div", "drv-smile__title", `IV smile ${isoDay(s.expiry)} · calls (accent) and puts (muted)`);
    if (paths === null) {
      smileBox.append(title, h("div", "drv-smile__empty", "No implied volatilities quoted for this expiry."));
      return;
    }
    const svg = document.createElementNS(SVG, "svg");
    svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
    svg.setAttribute("class", "drv-smile__svg");
    svg.setAttribute("role", "img");
    svg.setAttribute("aria-label", `Implied volatility by strike for ${isoDay(s.expiry)}`);
    for (const [pts, cls] of [
      [paths.call, "drv-smile__call"],
      [paths.put, "drv-smile__put"],
    ] as const) {
      if (pts === "") continue;
      const line = document.createElementNS(SVG, "polyline");
      line.setAttribute("points", pts);
      line.setAttribute("class", cls);
      svg.append(line);
    }
    const k0 = s.smile[0]?.strike ?? null;
    const k1 = s.smile[s.smile.length - 1]?.strike ?? null;
    const axis = h("div", "drv-smile__axis", `strikes ${fmtNumber(k0, { dp: 0 })} – ${fmtNumber(k1, { dp: 0 })} · IV ${ivText(paths.minIv)} – ${ivText(paths.maxIv)}`);
    smileBox.append(title, svg, axis);
  }

  function render(): void {
    if (unmounted) return;
    const d = data;
    const rows = d?.summaries ?? [];
    table.update({ rows, ...(selected !== null ? { selectedKey: String(selected) } : {}) });
    if (d === null) frame.showEmpty(hostError !== null ? { lead: "The volatility overview is unavailable.", rest: HOST_DOWN_REST } : { lead: "Loading the volatility overview…", rest: "" });
    else if (rows.length === 0) frame.showEmpty(reasonStatement(d.reason, "option chains") ?? { lead: "Loading the volatility overview…", rest: "" });
    else frame.showEmpty(null);
    // Default to the first expiry a week or more out: the last days' wings are mostly noise.
    drawSmile(rows.find((r) => r.expiry === selected) ?? rows.find((r) => daysTo(r.expiry, Date.now()) >= 7) ?? rows[0]);
    frame.setProvenance({ demo: false, personalUse: d?.personalUse === true, knownAtMs: rows.length > 0 ? (d?.knownAtMs ?? null) : null, refreshing: d?.refreshing === true, ...(d?.source === "brapi" ? { provider: "brapi", extraTags: ["B3 · brapi Pro · end of day *"] } : {}) });
    if (d !== null && rows.length > 0) {
      const cv = rows.reduce((a, r) => a + r.callVolume, 0);
      const pv = rows.reduce((a, r) => a + r.putVolume, 0);
      frame.setDetail(`${d.underlying.name ?? d.symbol} · ${fmtNumber(d.underlying.price, { dp: 2 })} · P/C volume ${fmtNumber(putCall(pv, cv), { dp: 2 })} over ${rows.length} expiries`);
    }
  }

  const poller = createPoller(
    async () => {
      const mine = ++seq;
      try {
        const buf = await queryDataset(hub, DS_OPT_OVERVIEW, symbol, Date.now());
        if (unmounted || mine !== seq) return false;
        data = decodeOverview(buf);
        hostError = null;
      } catch (err) {
        if (mine === seq) hostError = hostCode(err);
        throw err;
      } finally {
        if (mine === seq) render();
      }
      return data !== null && unsettled(data.state, data.reason, data.refreshing);
    },
    { everyMs: OVD_POLL_MS, refreshMs: OVD_REFRESH_MS, name: "OVD" },
  );

  render();
  poller.now();
  return {
    setVisible: (v) => poller.setVisible(v),
    unmount() {
      if (unmounted) return;
      unmounted = true;
      poller.stop();
      table.destroy();
      symbolInput.destroy();
      frame.destroy();
    },
  };
}
