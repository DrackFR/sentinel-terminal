// GC (yield curves) and WIRP (implied policy path), SPEC-0021 A6. Both read `rates.curves` from the
// host (`market.rates`): US Treasuries from FRED (BYOK) with a personal-use TradingView fallback, the
// Brazil curve from DI1 futures (personal use); WIRP from DI1 / fed funds futures (market-implied) and
// the BCB Focus Selic survey. WIRP BR shows the host's Copom-implied Selic path (SPEC-0030 §4.6: implied
// target, move and 25 / 50 bp step odds per meeting, with the model hypotheses); `WIRP PREM` adds the
// premium of the implied target over the Focus median. A missing value shows "—" with its reason; nothing is invented. GC BR also shows the
// B3 swap curves (pré, real DI × IPCA, implied inflation) of `board.swap` key `CURVE` (official, keyless; batch S).
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { DASH, fmtNumber } from "../../ui/format";
import { Segmented } from "../../ui/Segmented";
import { Select } from "../../ui/Select";
import { h } from "../../ui/types";
import { decodeBoard, queryBoard, type BoardAnswer, type BoardRow } from "../board/data";
import { createMonitorFrame, createPoller, hostCode } from "../monitors/shared/panel";
import {
  DATASET_RATES,
  curveRows,
  decodeRates,
  reasonWords,
  stepText,
  wirpRows,
  type CurveRow,
  type Rates,
  type RatesKey,
  type StepGrid,
  type WirpRow,
} from "./model";

export const RATES_POLL_MS = 300_000;
export const RATES_REFRESH_MS = 3_000;
export const RATES_HOST_LEAD = "Rates are unavailable.";
export const RATES_HOST_REST = "The Sentinel host did not answer; the panel asks again on its own.";
export const MARKET_IMPLIED = "Market-implied";

type Region = "US" | "BR";
const COMPARE_LABEL: Record<string, string> = { "1W": "1 week ago", "1M": "1 month ago", "1Y": "1 year ago" };

const pct = (v: number | null, dp = 2): string => (v === null ? DASH : `${fmtNumber(v, { dp })}`);
/** Whole basis points; a move that rounds to zero reads "0", never "−0". */
const bp = (v: number | null): string => {
  if (v === null) return DASH;
  const r = Math.round(v);
  return r === 0 ? "0" : `${r > 0 ? "+" : "−"}${fmtNumber(Math.abs(r), { dp: 0 })}`;
};
const tone = (v: number | null): "up" | "down" | "neutral" => (v === null || Math.round(v) === 0 ? "neutral" : v > 0 ? "up" : "down");

/** A small SVG line chart of the curves (x = years, y = value); `data-points` lists the point counts. */
function curveSvg(series: { id: string; points: { x: number; y: number }[]; dashed: boolean }[]): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  const W = 600;
  const H = 180;
  const pad = 28;
  svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
  svg.setAttribute("class", "mkt-curve");
  svg.setAttribute("preserveAspectRatio", "none");
  const all = series.flatMap((s) => s.points);
  svg.dataset["points"] = series.map((s) => s.points.length).join(",");
  if (all.length === 0) return svg;
  const xs = all.map((p) => Math.sqrt(Math.max(p.x, 0)));
  const ys = all.map((p) => p.y);
  const [x0, x1] = [Math.min(...xs), Math.max(...xs)];
  const [y0, y1] = [Math.min(...ys), Math.max(...ys)];
  const sx = (x: number): number => pad + ((Math.sqrt(Math.max(x, 0)) - x0) / (x1 - x0 || 1)) * (W - 2 * pad);
  const sy = (y: number): number => H - pad - ((y - y0) / (y1 - y0 || 1)) * (H - 2 * pad);
  for (const s of series) {
    if (s.points.length === 0) continue;
    const path = document.createElementNS(ns, "polyline");
    path.setAttribute("points", s.points.map((p) => `${sx(p.x).toFixed(1)},${sy(p.y).toFixed(1)}`).join(" "));
    path.setAttribute("fill", "none");
    path.setAttribute("class", s.dashed ? "mkt-curve__line mkt-curve__line--compare" : "mkt-curve__line");
    path.dataset["id"] = s.id;
    svg.append(path);
  }
  return svg;
}

export function mountRates(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void } {
  const wirp = ctx.commandCode.toUpperCase() === "WIRP" || ctx.invokedCode.toUpperCase() === "WIRP";
  const code = wirp ? "WIRP" : "GC";
  let region: Region = ctx.modifier?.toUpperCase() === "US" ? "US" : ctx.modifier?.toUpperCase() === "BR" ? "BR" : wirp ? "BR" : "US";
  /** `WIRP PREM` (SPEC-0030 §4.6.9): the survey premium column. */
  const premMode = wirp && ctx.modifier?.toUpperCase() === "PREM";
  let grid: StepGrid = 25;
  let compare = "1M";
  let data: Rates | null = null;
  /** GC BR: the B3 swap curves (null when not asked, failed or not a curve answer). */
  let swap: BoardAnswer | null = null;
  let error: string | null = null;
  let unmounted = false;
  let seq = 0;
  const frame = createMonitorFrame(container, ctx, {
    className: `mkt-rates mkt-${code.toLowerCase()}`,
    label: wirp ? "Implied policy rate path" : "Yield curves",
  });
  frame.root.dataset["code"] = code;
  const parts: { destroy(): void }[] = [];

  const seg = Segmented({
    items: [
      { id: "US", label: "US" },
      { id: "BR", label: "BR" },
    ],
    activeId: region,
    size: "sm",
    onSelect: (id) => {
      region = id === "BR" ? "BR" : "US";
      data = null;
      render();
      poller.now();
    },
  });
  seg.el.dataset["role"] = "region";
  parts.push(seg);
  const sel = Select<string>({
    options: Object.entries(COMPARE_LABEL).map(([value, label]) => ({ value, label: `vs ${label}` })),
    value: compare,
    label: "Compare",
    onChange: (v) => {
      compare = v;
      render();
    },
  });
  sel.el.dataset["role"] = "compare";
  parts.push(sel);
  const gridSeg = Segmented({
    items: [
      { id: "25", label: "25 bp" },
      { id: "50", label: "50 bp" },
    ],
    activeId: "25",
    size: "sm",
    onSelect: (id) => {
      grid = id === "50" ? 50 : 25;
      render();
    },
  });
  gridSeg.el.dataset["role"] = "step-grid";
  parts.push(gridSeg);
  frame.setToolbar(wirp ? [seg.el, gridSeg.el] : [seg.el, sel.el]);

  const key = (): RatesKey => `${code}.${region}` as RatesKey;

  let table: { el: HTMLElement; destroy(): void } | null = null;
  let swapTable: { destroy(): void } | null = null;
  const clearTable = (): void => {
    table?.destroy();
    table = null;
    swapTable?.destroy();
    swapTable = null;
  };

  /** The B3 swap section of GC BR: pré / real / breakeven chart and vertex table. */
  function swapSection(a: BoardAnswer): HTMLElement {
    const box = h("div", "mkt-swap");
    box.dataset["role"] = "b3-swap";
    const head = h("div", "mkt-swap__head");
    head.textContent = `B3 swap curves${a.notes["session"] !== undefined ? ` (${a.notes["session"]})` : ""}: pré, real (DI × IPCA), implied inflation, % p.a. 252`;
    const val = (x: BoardRow, k: string): number | null => (typeof x[k] === "number" ? (x[k] as number) : null);
    const line = (id: string, k: string, dashed: boolean): { id: string; dashed: boolean; points: { x: number; y: number }[] } => ({
      id,
      dashed,
      points: a.rows.flatMap((x) => {
        const y = val(x, k);
        const yr = val(x, "years");
        return y === null || yr === null ? [] : [{ x: yr, y }];
      }),
    });
    const svg = curveSvg([line("pre", "pre", false), line("real", "real", false), line("bei", "bei", true)]);
    const cols: Column<BoardRow>[] = [
      { id: "years", header: "Years", align: "right", value: (x) => pct(val(x, "years"), 2) },
      { id: "dc", header: "Days", align: "right", value: (x) => pct(val(x, "dc"), 0) },
      { id: "pre", header: "Pré", align: "right", value: (x) => pct(val(x, "pre"), 3) },
      { id: "real", header: "Real", align: "right", value: (x) => pct(val(x, "real"), 3) },
      { id: "bei", header: "Breakeven", align: "right", value: (x) => pct(val(x, "bei"), 3) },
    ];
    const t = DataTable<BoardRow>({ columns: cols, rows: a.rows, rowKey: (x) => String(x["dc"]), size: "xs" });
    swapTable = t;
    box.append(head, svg, t.el);
    return box;
  }

  function renderGc(r: Rates): void {
    const rows = curveRows(r);
    const latest = r.curves.find((c) => c.id === "latest");
    const b3 = region === "BR" && swap !== null && swap.rows.length > 0 ? swap : null;
    if (rows.length === 0 && b3 !== null) {
      frame.showEmpty(null);
      frame.content.replaceChildren(swapSection(b3));
      frame.setDetail(`DI1 futures: ${reasonWords(latest?.reason ?? null)} · B3 swaps: ${b3.source ?? DASH}`);
      return;
    }
    if (rows.length === 0 && latest?.reason === "NOT_KNOWN_AS_OF") {
      frame.showEmpty({ lead: "Loading…", rest: "The first answer is on its way." });
      return;
    }
    if (rows.length === 0) {
      frame.showEmpty({ lead: region === "US" ? "No Treasury curve." : "No Brazil curve.", rest: `The curve ${reasonWords(latest?.reason ?? null)}.` });
      return;
    }
    frame.showEmpty(null);
    const cmp = r.curves.find((c) => c.id === compare);
    const cols: Column<CurveRow>[] = [
      { id: "tenor", header: region === "BR" ? "Contract" : "Tenor", value: (x) => x.label, width: "minmax(0, 1fr)" },
      { id: "latest", header: latest?.date !== null && latest?.date !== undefined ? `Latest (${latest.date})` : "Latest", align: "right", value: (x) => pct(x.latest, 3) },
      {
        id: "compare",
        header: cmp?.date !== null && cmp?.date !== undefined ? `${COMPARE_LABEL[compare] ?? compare} (${cmp.date})` : (COMPARE_LABEL[compare] ?? compare),
        align: "right",
        value: (x) => pct(x.compares[compare]?.value ?? null, 3),
      },
      { id: "chg", header: "Chg (bp)", align: "right", value: (x) => bp(x.compares[compare]?.changeBp ?? null), tone: (x) => tone(x.compares[compare]?.changeBp ?? null) },
    ];
    const svg = curveSvg([
      { id: "latest", dashed: false, points: rows.filter((x) => x.latest !== null).map((x) => ({ x: x.years, y: x.latest as number })) },
      {
        id: compare,
        dashed: true,
        points: rows.filter((x) => x.compares[compare]?.value != null).map((x) => ({ x: x.years, y: x.compares[compare]?.value as number })),
      },
    ]);
    const t = DataTable<CurveRow>({ columns: cols, rows, rowKey: (x) => x.label, size: "xs" });
    table = t;
    frame.content.replaceChildren(svg, t.el);
    if (b3 !== null) frame.content.append(swapSection(b3));
    const unit = region === "BR" ? `DI1 futures, % p.a.${b3 !== null ? " · B3 swaps" : ""}` : "Treasury yields, %";
    frame.setDetail(`${unit} · ${latest?.source ?? DASH}${cmp !== undefined && cmp.points.length === 0 ? ` · ${COMPARE_LABEL[compare]}: ${reasonWords(cmp.reason)}` : ""}`);
  }

  function renderWirp(r: Rates): void {
    const rows = wirpRows(r);
    const market = r.curves.find((c) => c.id === "market");
    const survey = r.curves.find((c) => c.id === "survey");
    const head = h("div", "mkt-wirp__policy");
    head.textContent = r.policyRate === null ? `${r.policyLabel ?? "Policy rate"}: ${DASH}` : `${r.policyLabel ?? "Policy rate"}: ${fmtNumber(r.policyRate, { dp: 2 })}%`;
    if (rows.length === 0 && market?.reason === "NOT_KNOWN_AS_OF") {
      frame.showEmpty({ lead: "Loading…", rest: "The first answer is on its way." });
      return;
    }
    if (rows.length === 0) {
      frame.content.replaceChildren(head);
      frame.showEmpty({ lead: "No implied path.", rest: `${MARKET_IMPLIED} rates ${reasonWords(market?.reason ?? null)}.` });
      return;
    }
    frame.showEmpty(null);
    const cols: Column<WirpRow>[] = [
      { id: "meeting", header: "Meeting", value: (x) => x.meeting },
      { id: "date", header: "Date", value: (x) => x.date ?? DASH },
      { id: "implied", header: `${MARKET_IMPLIED} (%)`, align: "right", value: (x) => pct(x.implied) },
      { id: "impliedBp", header: "vs now (bp)", align: "right", value: (x) => bp(x.impliedBp), tone: (x) => tone(x.impliedBp) },
    ];
    if (region === "BR") {
      cols.push(
        { id: "move", header: "Move (bp)", align: "right", value: (x) => bp(x.moveBp), tone: (x) => tone(x.moveBp) },
        {
          id: "odds",
          header: `Odds (${grid} bp steps)`,
          align: "right",
          value: (x) => stepText(x.steps[grid], grid) ?? (x.note !== null ? reasonWords(x.note) : DASH),
        },
        { id: "survey", header: "Focus median (%)", align: "right", value: (x) => pct(x.survey) },
        { id: "surveyBp", header: "vs now (bp)", align: "right", value: (x) => bp(x.surveyBp), tone: (x) => tone(x.surveyBp) },
      );
      if (premMode) {
        cols.push({
          id: "prem",
          header: "Premium vs Focus (bp)",
          align: "right",
          value: (x) => (x.premBp !== null ? bp(x.premBp) : x.premNote !== null && x.implied !== null ? reasonWords(x.premNote) : DASH),
          tone: (x) => tone(x.premBp),
        });
      }
    }
    const t = DataTable<WirpRow>({ columns: cols, rows, rowKey: (x) => x.meeting, size: "xs" });
    table = t;
    frame.content.replaceChildren(head, t.el);
    if (region === "BR" && market !== undefined && market.hypotheses.length > 0) {
      const hyp = h("div", "mkt-wirp__hyp");
      hyp.dataset["role"] = "hypotheses";
      const shown = premMode ? market.hypotheses : market.hypotheses.filter((x) => !x.startsWith("H9"));
      hyp.textContent = `Hypotheses: ${shown.join(" · ")}`;
      frame.content.append(hyp);
    }
    const notes = [`${MARKET_IMPLIED}: ${market !== undefined && market.points.length > 0 ? (market.label ?? "") : reasonWords(market?.reason ?? null)}`];
    if (region === "BR" && market?.spreadBp != null) notes.push(`CDI − target ${bp(market.spreadBp)} bp`);
    if (region === "BR") notes.push(`Survey: ${survey !== undefined && survey.points.length > 0 ? survey.label : reasonWords(survey?.reason ?? null)}`);
    frame.setDetail(notes.join(" · "));
  }

  function render(): void {
    if (unmounted) return;
    clearTable();
    frame.root.dataset["region"] = region;
    gridSeg.el.hidden = !wirp || region !== "BR";
    if (data === null) {
      frame.content.replaceChildren();
      if (error !== null) frame.showEmpty({ lead: RATES_HOST_LEAD, rest: RATES_HOST_REST });
      else frame.showEmpty({ lead: "Loading…", rest: "" });
      return;
    }
    if (wirp) renderWirp(data);
    else renderGc(data);
    const shown = data.curves.filter((c) => c.points.some((p) => p.value !== null));
    const known = shown.map((c) => c.knownAtMs).filter((v): v is number => v !== null);
    const official = shown.find((c) => !c.personalUse)?.source ?? null;
    frame.setProvenance({
      demo: false,
      personalUse: data.personalUse,
      knownAtMs: known.length > 0 ? Math.max(...known) : null,
      refreshing: data.refreshing,
      ...(official !== null ? { provider: official.toUpperCase() } : {}),
    });
  }

  const poller = createPoller(
    async () => {
      const mine = ++seq;
      const k = key();
      try {
        const buf = await ctx.dataHub.queryArrowBatch({ kind: "dataset", dataset: DATASET_RATES, key: k, params: {}, asOfUtc: new Date().toISOString() });
        if (unmounted || mine !== seq || k !== key()) return false;
        data = decodeRates(buf);
        error = null;
        swap = null;
        if (!wirp && region === "BR") {
          try {
            const a = decodeBoard(await queryBoard(ctx.dataHub, "swap", "CURVE", "curve", {}, Date.now()));
            if (unmounted || mine !== seq || k !== key()) return false;
            swap = a.table === "curve" && a.columns.includes("pre") ? a : null;
          } catch {
            swap = null;
          }
        }
      } catch (err) {
        if (unmounted || mine !== seq) return false;
        error = hostCode(err);
        data = null;
        render();
        throw err;
      }
      render();
      // D3: a first fetch that landed after this request's cutoff is withheld; re-ask soon with a new one.
      return data.refreshing || data.curves.some((c) => c.reason === "NOT_KNOWN_AS_OF");
    },
    { everyMs: RATES_POLL_MS, refreshMs: RATES_REFRESH_MS, name: code },
  );
  render();
  poller.now();

  return {
    unmount() {
      unmounted = true;
      poller.stop();
      clearTable();
      for (const p of parts) p.destroy();
      frame.destroy();
    },
    setVisible(v: boolean) {
      poller.setVisible(v);
    },
  };
}
