// Views of the security-scoped equity panels: each draws one decoded `eq.*` answer with the UI kit
// (KeyValue, DataTable, Sparkline). Values are as the source recorded them at capture; a missing value
// is `—`, never 0. Estimates of past quarters come from the source's own record of the consensus at the
// time (earnings history), never from today's consensus.
import type { WidgetMountContext } from "../../registry/contracts";
import { DataTable, type Column } from "../../ui/DataTable";
import { fmtCompact, fmtDate, fmtNumber, fmtPct, fmtSigned, toneOf } from "../../ui/format";
import { KeyValue, type KeyValueRow } from "../../ui/KeyValue";
import { Sparkline } from "../../ui/Sparkline";
import {
  annualDividends,
  DATASET_ANALYST,
  DATASET_DIVIDENDS,
  DATASET_EARNINGS,
  DATASET_ESTIMATES,
  DATASET_HOLDERS,
  DATASET_SHORT,
  decodeAnalyst,
  decodeDividends,
  decodeEarnings,
  decodeEstimates,
  decodeHolders,
  decodeShort,
  isB3,
  listingOf,
  type Dividend,
  type EarningsPeriod,
  type EarningsReport,
  type Estimate,
  type Holder,
  type RatingAction,
  type RecTrend,
} from "./data";
import { block, mountSection, orDash } from "./shared";
import { createCompanyApi, type CompanyApi } from "../company/api";
import { mountCompanyWith, type CompanySpec } from "../company/panel";

type Mounted = { unmount(): void; setVisible(visible: boolean): void };

const num = (v: number | null, dp = 2): string => fmtNumber(v, { dp });
/** A fraction as a percent ("0.051" → "5.10%"). */
export const frac = (v: number | null, dp = 2): string => fmtPct(v === null ? null : v * 100, dp);
const fracSigned = (v: number | null, dp = 2): string => (v === null ? fmtPct(null) : `${fmtSigned(v * 100, dp)}%`);
const date = (v: string | null): string => fmtDate(v, "date");

/** Owns the UI components of one render, destroyed together. */
function parts(): { add<T extends { el: HTMLElement; destroy(): void }>(c: T): T; destroy(): void } {
  const list: { destroy(): void }[] = [];
  return {
    add(c) {
      list.push(c);
      return c;
    },
    destroy() {
      for (const c of list) c.destroy();
    },
  };
}

/** `0q` → Current quarter, `+1y` → Next fiscal year. */
export function periodLabel(p: string): string {
  const known: Record<string, string> = { "0q": "Current quarter", "+1q": "Next quarter", "0y": "Current year", "+1y": "Next year", "+5y": "Next 5 years", "-5y": "Past 5 years" };
  return known[p] ?? p;
}

/** `0m` → Now, `-1m` → 1 month ago. */
export function trendLabel(p: string): string {
  const m = /^-?(\d+)m$/.exec(p);
  if (m === null) return p;
  const n = Number(m[1]);
  return n === 0 ? "Now" : `${n} month${n === 1 ? "" : "s"} ago`;
}

// ---- ANR -------------------------------------------------------------------------------------------------

export function mountAnr(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  return mountSection(container, ctx, {
    className: "eq-anr",
    noun: "Analyst recommendations",
    dataset: DATASET_ANALYST,
    decode: decodeAnalyst,
    hasData: (d) => d.analyst !== null,
    detail: (d) => (d.analyst?.analysts != null ? `${d.analyst.analysts} analysts` : ""),
    render(d, el) {
      const a = d.analyst;
      const p = parts();
      if (a === null) return () => undefined;
      const upside = a.targetMean !== null && a.price !== null && a.price > 0 ? a.targetMean / a.price - 1 : null;
      const kv = p.add(
        KeyValue({
          dense: true,
          groups: [
            {
              title: "Price target",
              rows: [
                { key: "Last price", value: num(a.price) },
                { key: "Mean", value: num(a.targetMean) },
                { key: "Median", value: num(a.targetMedian) },
                { key: "High", value: num(a.targetHigh) },
                { key: "Low", value: num(a.targetLow) },
                { key: "Upside to mean", value: fracSigned(upside, 1), tone: toneOf(upside) },
              ],
            },
            {
              title: "Consensus",
              rows: [
                { key: "Rating", value: orDash(a.recKey?.replace(/_/g, " ").toUpperCase()) },
                { key: "Mean score (1 buy … 5 sell)", value: num(a.recMean) },
                { key: "Analysts", value: a.analysts === null ? orDash(null) : String(a.analysts) },
              ],
            },
          ],
        }),
      );
      const total = (t: RecTrend): number => t.strongBuy + t.buy + t.hold + t.sell + t.strongSell;
      const trendCols: Column<RecTrend>[] = [
        { id: "period", header: "Period", value: (t) => trendLabel(t.period) },
        { id: "sb", header: "Strong buy", align: "right", value: (t) => t.strongBuy, tone: () => "up" },
        { id: "b", header: "Buy", align: "right", value: (t) => t.buy },
        { id: "h", header: "Hold", align: "right", value: (t) => t.hold },
        { id: "s", header: "Sell", align: "right", value: (t) => t.sell },
        { id: "ss", header: "Strong sell", align: "right", value: (t) => t.strongSell, tone: () => "down" },
        { id: "n", header: "Total", align: "right", value: (t) => total(t) },
      ];
      const trend = p.add(DataTable({ columns: trendCols, rows: a.trend, rowKey: (t) => t.period, size: "xs" }));
      const actionCols: Column<RatingAction>[] = [
        { id: "date", header: "Date", width: "88px", value: (r) => date(r.date) },
        { id: "firm", header: "Firm", value: (r) => r.firm },
        { id: "action", header: "Action", value: (r) => orDash(r.action) },
        { id: "from", header: "From", value: (r) => orDash(r.fromGrade) },
        { id: "to", header: "To", value: (r) => orDash(r.toGrade) },
        { id: "pt", header: "Target", align: "right", value: (r) => r.priceTarget, render: (r) => text(num(r.priceTarget)) },
        { id: "ppt", header: "Prior", align: "right", value: (r) => r.priorPriceTarget, render: (r) => text(num(r.priorPriceTarget)) },
      ];
      const actions = p.add(DataTable({ columns: actionCols, rows: a.actions, rowKey: (r) => `${r.date}|${r.firm}`, size: "xs" }));
      const top = div("eq-row");
      top.append(block("Targets and consensus", kv.el), block("Recommendation trend", trend.el));
      el.append(top, block(`Rating changes (${a.actions.length})`, actions.el));
      return () => p.destroy();
    },
  });
}

// ---- EE --------------------------------------------------------------------------------------------------

export function mountEe(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  return mountSection(container, ctx, {
    className: "eq-ee",
    noun: "Earnings estimates",
    dataset: DATASET_ESTIMATES,
    decode: decodeEstimates,
    hasData: (d) => d.estimates.length > 0,
    render(d, el) {
      const p = parts();
      const periodCols: Column<Estimate>[] = [
        { id: "period", header: "Period", value: (e) => periodLabel(e.period) },
        { id: "end", header: "Ends", width: "88px", value: (e) => date(e.endDate) },
      ];
      const eps: Column<Estimate>[] = [
        ...periodCols,
        { id: "avg", header: "EPS est.", align: "right", value: (e) => e.epsAvg, render: (e) => text(num(e.epsAvg)) },
        { id: "low", header: "Low", align: "right", value: (e) => e.epsLow, render: (e) => text(num(e.epsLow)) },
        { id: "high", header: "High", align: "right", value: (e) => e.epsHigh, render: (e) => text(num(e.epsHigh)) },
        { id: "ago", header: "Year ago", align: "right", value: (e) => e.epsYearAgo, render: (e) => text(num(e.epsYearAgo)) },
        { id: "g", header: "Growth", align: "right", value: (e) => e.epsGrowth ?? e.growth, render: (e) => text(fracSigned(e.epsGrowth ?? e.growth, 1)), tone: (e) => toneOf(e.epsGrowth ?? e.growth) },
        { id: "n", header: "Analysts", align: "right", value: (e) => e.epsAnalysts },
      ];
      const rev: Column<Estimate>[] = [
        ...periodCols,
        { id: "avg", header: "Revenue est.", align: "right", value: (e) => e.revAvg, render: (e) => text(fmtCompact(e.revAvg)) },
        { id: "low", header: "Low", align: "right", value: (e) => e.revLow, render: (e) => text(fmtCompact(e.revLow)) },
        { id: "high", header: "High", align: "right", value: (e) => e.revHigh, render: (e) => text(fmtCompact(e.revHigh)) },
        { id: "ago", header: "Year ago", align: "right", value: (e) => e.revYearAgo, render: (e) => text(fmtCompact(e.revYearAgo)) },
        { id: "g", header: "Growth", align: "right", value: (e) => e.revGrowth, render: (e) => text(fracSigned(e.revGrowth, 1)), tone: (e) => toneOf(e.revGrowth) },
        { id: "n", header: "Analysts", align: "right", value: (e) => e.revAnalysts },
      ];
      const withRev = d.estimates.filter((e) => e.revAvg !== null || e.revAnalysts !== null);
      const epsT = p.add(DataTable({ columns: eps, rows: d.estimates, rowKey: (e) => e.period, size: "xs" }));
      const revT = p.add(DataTable({ columns: rev, rows: withRev, rowKey: (e) => e.period, size: "xs" }));
      el.append(block("EPS consensus", epsT.el), block("Revenue consensus", revT.el), note("Consensus as captured now; past quarters' estimates are in ERN."));
      return () => p.destroy();
    },
  });
}

// ---- EEG -------------------------------------------------------------------------------------------------

/** EPS consensus change over 30 days (fraction), or null. */
export function revision30d(e: Estimate): number | null {
  const now = e.epsTrend[4] ?? null;
  const then = e.epsTrend[2] ?? null;
  return now === null || then === null || then === 0 ? null : now / then - 1;
}

export function mountEeg(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  return mountSection(container, ctx, {
    className: "eq-eeg",
    noun: "Estimate revisions",
    dataset: DATASET_ESTIMATES,
    decode: decodeEstimates,
    hasData: (d) => d.estimates.some((e) => e.epsTrend.some((v) => v !== null)),
    render(d, el) {
      const p = parts();
      const rows = d.estimates.filter((e) => e.epsTrend.some((v) => v !== null));
      const spark = (e: Estimate): HTMLElement => {
        const values = e.epsTrend.filter((v): v is number => v !== null);
        const r = revision30d(e);
        return p.add(Sparkline({ values, width: 72, height: 16, tone: r === null || r === 0 ? "neutral" : r > 0 ? "up" : "down" })).el;
      };
      const cols: Column<Estimate>[] = [
        { id: "period", header: "Period", value: (e) => periodLabel(e.period) },
        { id: "spark", header: "90 days", width: "84px", value: () => null, render: spark },
        { id: "d90", header: "90d ago", align: "right", value: (e) => e.epsTrend[0] ?? null, render: (e) => text(num(e.epsTrend[0] ?? null)) },
        { id: "d60", header: "60d ago", align: "right", value: (e) => e.epsTrend[1] ?? null, render: (e) => text(num(e.epsTrend[1] ?? null)) },
        { id: "d30", header: "30d ago", align: "right", value: (e) => e.epsTrend[2] ?? null, render: (e) => text(num(e.epsTrend[2] ?? null)) },
        { id: "d7", header: "7d ago", align: "right", value: (e) => e.epsTrend[3] ?? null, render: (e) => text(num(e.epsTrend[3] ?? null)) },
        { id: "now", header: "Now", align: "right", value: (e) => e.epsTrend[4] ?? null, render: (e) => text(num(e.epsTrend[4] ?? null)) },
        { id: "r30", header: "30d chg", align: "right", value: (e) => revision30d(e), render: (e) => text(fracSigned(revision30d(e), 1)), tone: (e) => toneOf(revision30d(e)) },
        { id: "u7", header: "Up 7d", align: "right", value: (e) => e.up7d },
        { id: "u30", header: "Up 30d", align: "right", value: (e) => e.up30d, tone: (e) => ((e.up30d ?? 0) > 0 ? "up" : "neutral") },
        { id: "dn7", header: "Down 7d", align: "right", value: (e) => e.down7d },
        { id: "dn30", header: "Down 30d", align: "right", value: (e) => e.down30d, tone: (e) => ((e.down30d ?? 0) > 0 ? "down" : "neutral") },
      ];
      const t = p.add(DataTable({ columns: cols, rows, rowKey: (e) => e.period, size: "xs" }));
      el.append(block("EPS consensus trend and revisions", t.el), note("The trend points are the source's record of the consensus 90, 60, 30 and 7 days before capture."));
      return () => p.destroy();
    },
  });
}

// ---- ERN -------------------------------------------------------------------------------------------------

export function mountErn(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  return mountSection(container, ctx, {
    className: "eq-ern",
    noun: "Earnings",
    dataset: DATASET_EARNINGS,
    decode: decodeEarnings,
    hasData: (d) => d.earnings.next !== null || d.earnings.history.length > 0 || d.earnings.periods.length > 0,
    detail: (d) => (d.earnings.next?.date != null ? `next ${date(d.earnings.next.date)}` : ""),
    render(d, el) {
      const p = parts();
      const e = d.earnings;
      const n = e.next;
      const range = (lo: number | null, hi: number | null, f: (v: number | null) => string): string => (lo === null && hi === null ? f(null) : `${f(lo)} – ${f(hi)}`);
      const nextRows: KeyValueRow[] =
        n === null
          ? [{ key: "Date", value: orDash(null) }]
          : [
              { key: "Date", value: n.dateEnd !== null && n.dateEnd !== n.date ? `${date(n.date)} – ${date(n.dateEnd)}` : date(n.date) },
              { key: "Status", value: n.estimated ? "Estimated" : "Confirmed" },
              { key: "EPS est.", value: num(n.epsAvg) },
              { key: "EPS range", value: range(n.epsLow, n.epsHigh, (v) => num(v)) },
              { key: "Revenue est.", value: fmtCompact(n.revAvg) },
              { key: "Revenue range", value: range(n.revLow, n.revHigh, fmtCompact) },
            ];
      const kv = p.add(KeyValue({ dense: true, groups: [{ title: "Next report", rows: nextRows }] }));
      const histCols: Column<EarningsReport>[] = [
        { id: "q", header: "Quarter end", value: (r) => date(r.quarterEnd) },
        { id: "act", header: "EPS actual", align: "right", value: (r) => r.epsActual, render: (r) => text(num(r.epsActual)) },
        { id: "est", header: "Estimate then", align: "right", value: (r) => r.epsEstimate, render: (r) => text(num(r.epsEstimate)) },
        { id: "diff", header: "Difference", align: "right", value: (r) => r.epsDifference, render: (r) => text(fmtSigned(r.epsDifference)), tone: (r) => toneOf(r.epsDifference) },
        { id: "sur", header: "Surprise", align: "right", value: (r) => r.surprisePct, render: (r) => text(fracSigned(r.surprisePct, 1)), tone: (r) => toneOf(r.surprisePct) },
      ];
      const hist = p.add(DataTable({ columns: histCols, rows: [...e.history].reverse(), rowKey: (r) => r.quarterEnd, size: "xs" }));
      const perCols: Column<EarningsPeriod>[] = [
        { id: "l", header: "Period", value: (r) => r.label },
        { id: "rev", header: "Revenue", align: "right", value: (r) => r.revenue, render: (r) => text(fmtCompact(r.revenue)) },
        { id: "earn", header: "Earnings", align: "right", value: (r) => r.earnings, render: (r) => text(fmtCompact(r.earnings)), tone: (r) => toneOf(r.earnings) },
        { id: "m", header: "Margin", align: "right", value: (r) => margin(r), render: (r) => text(frac(margin(r), 1)) },
      ];
      const per = p.add(
        DataTable({ columns: perCols, rows: e.periods, rowKey: (r) => `${r.freq}|${r.label}`, groupBy: (r) => (r.freq === "yearly" ? "Fiscal years" : "Quarters"), size: "xs" }),
      );
      const top = div("eq-row");
      top.append(block("Next report", kv.el), block("Revenue and earnings", per.el));
      el.append(top, block("Reported EPS vs the estimate at the time", hist.el));
      return () => p.destroy();
    },
  });
}

const margin = (r: EarningsPeriod): number | null => (r.revenue === null || r.earnings === null || r.revenue === 0 ? null : r.earnings / r.revenue);

// ---- DVD -------------------------------------------------------------------------------------------------

export function mountDvd(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  return mountSection(container, ctx, {
    className: "eq-dvd",
    noun: "Dividends",
    dataset: DATASET_DIVIDENDS,
    decode: decodeDividends,
    hasData: (d) => d.dividends !== null && (d.dividends.history.length > 0 || d.dividends.rateFwd !== null || d.dividends.rateTtm !== null),
    detail: (d) => (d.dividends === null ? "" : `${d.dividends.history.length} payments`),
    render(d, el) {
      const p = parts();
      const v = d.dividends;
      if (v === null) return () => undefined;
      const kv = p.add(
        KeyValue({
          dense: true,
          groups: [
            {
              title: "Yield",
              rows: [
                { key: "Last price", value: num(v.price) },
                { key: "Forward rate", value: num(v.rateFwd, 4) },
                { key: "Forward yield", value: frac(v.yieldFwd) },
                { key: "Trailing rate", value: num(v.rateTtm, 4) },
                { key: "Trailing yield", value: frac(v.yieldTtm) },
                { key: "Payout ratio", value: frac(v.payoutRatio, 1) },
                { key: "5-year avg yield", value: fmtPct(v.yield5yAvgPct) },
              ],
            },
            { title: "Next", rows: [{ key: "Ex-date", value: date(v.nextExDate) }, { key: "Pay date", value: date(v.nextPayDate) }] },
          ],
        }),
      );
      const years = annualDividends(v.history);
      const spark = p.add(Sparkline({ values: years.map((y) => y.total), width: 220, height: 36, tone: "accent", area: true }));
      type Year = (typeof years)[number];
      const yearCols: Column<Year>[] = [
        { id: "y", header: "Year", value: (y) => y.year },
        { id: "t", header: "Total", align: "right", value: (y) => y.total, render: (y) => text(num(y.total, 4)) },
        { id: "n", header: "Payments", align: "right", value: (y) => y.count },
      ];
      const yearT = p.add(DataTable({ columns: yearCols, rows: [...years].reverse(), rowKey: (y) => y.year, size: "xs" }));
      const payCols: Column<Dividend>[] = [
        { id: "ex", header: "Ex-date", value: (r) => date(r.exDate) },
        { id: "amt", header: "Amount", align: "right", value: (r) => r.amount, render: (r) => text(num(r.amount, 4)) },
      ];
      const payT = p.add(DataTable({ columns: payCols, rows: [...v.history].reverse(), rowKey: (r) => `${r.exDate}|${r.amount}`, size: "xs" }));
      const left = div("eq-col");
      left.append(block("Yield and payout", kv.el), block("Cash per share by year", spark.el, yearT.el));
      const top = div("eq-row");
      top.append(left, block(`Payments as traded (${v.history.length})`, payT.el));
      el.append(top, note("Amounts per share as paid at the time (not restated for later splits)."));
      return () => p.destroy();
    },
  });
}

// ---- HDS -------------------------------------------------------------------------------------------------

const KIND_LABEL: Record<Holder["kind"], string> = { institution: "Institutions", fund: "Funds", insider: "Insiders" };

/** The CVM section of HDS (batch M): controllers and 5%+ holders from the issuer's Reference Form. */
export const HDS_CVM_SPEC: CompanySpec = { kind: "holders", noun: "Controllers and 5% holders (CVM)", input: "one", placeholder: "PETR4" };

/**
 * HDS: the source's holders and, for a B3 listing, the CVM Reference Form's controllers and 5%+ holders
 * below them (official data, shown even with personal-use sources off).
 */
export function mountHds(container: HTMLElement, ctx: WidgetMountContext, api?: CompanyApi): Mounted {
  const listing = listingOf(ctx.symbolDisplay);
  if (listing === null || !isB3(listing) || ctx.canonicalFigi === undefined || ctx.canonicalFigi === "") return mountHdsSection(container, ctx);
  const wrap = div("eq-hds-split");
  const top = div("eq-hds-split__part");
  const bottom = div("eq-hds-split__part");
  wrap.append(top, bottom);
  container.append(wrap);
  const a = mountHdsSection(top, ctx);
  const b = mountCompanyWith(bottom, ctx, api ?? createCompanyApi(), HDS_CVM_SPEC, { symbol: listing.ticker, embedded: true });
  return {
    unmount: () => {
      a.unmount();
      b.unmount();
      wrap.remove();
    },
    setVisible: (v) => {
      a.setVisible(v);
      b.setVisible(v);
    },
  };
}

function mountHdsSection(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  return mountSection(container, ctx, {
    className: "eq-hds",
    noun: "Holders",
    dataset: DATASET_HOLDERS,
    decode: decodeHolders,
    hasData: (d) => d.holders !== null && (d.holders.rows.length > 0 || d.holders.institutionsPct !== null || d.holders.insidersPct !== null),
    detail: (d) => (d.holders?.institutionsCount != null ? `${d.holders.institutionsCount.toLocaleString("en-US")} institutions` : ""),
    render(d, el) {
      const p = parts();
      const hs = d.holders;
      if (hs === null) return () => undefined;
      const kv = p.add(
        KeyValue({
          dense: true,
          groups: [
            {
              title: "Breakdown",
              rows: [
                { key: "Insiders", value: frac(hs.insidersPct) },
                { key: "Institutions", value: frac(hs.institutionsPct) },
                { key: "Institutions (of float)", value: frac(hs.institutionsFloatPct) },
                { key: "Institutions count", value: hs.institutionsCount === null ? orDash(null) : hs.institutionsCount.toLocaleString("en-US") },
              ],
            },
          ],
        }),
      );
      const cols: Column<Holder>[] = [
        { id: "name", header: "Holder", value: (r) => r.name },
        { id: "rel", header: "Role / last trade", value: (r) => (r.kind === "insider" ? [r.relation, r.transaction].filter((s) => s !== null).join(" · ") : null) },
        { id: "pct", header: "% held", align: "right", value: (r) => r.pctHeld, render: (r) => text(frac(r.pctHeld)) },
        { id: "pos", header: "Shares", align: "right", value: (r) => r.position, render: (r) => text(fmtCompact(r.position)) },
        { id: "val", header: "Value", align: "right", value: (r) => r.value, render: (r) => text(fmtCompact(r.value)) },
        { id: "chg", header: "Change", align: "right", value: (r) => r.pctChange, render: (r) => text(fracSigned(r.pctChange, 1)), tone: (r) => toneOf(r.pctChange) },
        { id: "date", header: "Reported", width: "88px", value: (r) => date(r.reportDate) },
      ];
      const t = p.add(DataTable({ columns: cols, rows: hs.rows, rowKey: (r) => `${r.kind}|${r.name}`, groupBy: (r) => KIND_LABEL[r.kind], size: "xs" }));
      el.append(block("Ownership", kv.el), block("Top holders", t.el), note("Filed positions as of each report date, as the source recorded them."));
      return () => p.destroy();
    },
  });
}

// ---- SI --------------------------------------------------------------------------------------------------

export function mountSi(container: HTMLElement, ctx: WidgetMountContext): Mounted {
  return mountSection(container, ctx, {
    className: "eq-si",
    noun: "Short interest",
    dataset: DATASET_SHORT,
    decode: decodeShort,
    hasData: (d) => d.short !== null && (d.short.sharesShort !== null || d.short.shortPctFloat !== null),
    notCoveredRest: "Short interest is published for US listings only (exchange settlement reports).",
    render(d, el) {
      const p = parts();
      const s = d.short;
      if (s === null) return () => undefined;
      const chg = s.sharesShort !== null && s.sharesShortPrior !== null && s.sharesShortPrior > 0 ? s.sharesShort / s.sharesShortPrior - 1 : null;
      const kv = p.add(
        KeyValue({
          groups: [
            {
              title: `Settlement ${date(s.settlementDate)}`,
              rows: [
                { key: "Shares short", value: fmtCompact(s.sharesShort) },
                { key: `Prior (${date(s.priorDate)})`, value: fmtCompact(s.sharesShortPrior) },
                { key: "Change", value: fracSigned(chg, 1), tone: toneOf(chg === null ? null : -chg) },
                { key: "% of float", value: frac(s.shortPctFloat) },
                { key: "% of shares out", value: frac(s.shortPctOut) },
                { key: "Days to cover", value: num(s.shortRatio) },
              ],
            },
            { title: "Shares", rows: [{ key: "Float", value: fmtCompact(s.floatShares) }, { key: "Outstanding", value: fmtCompact(s.sharesOut) }] },
          ],
        }),
      );
      el.append(block("Short interest", kv.el), note("Reported twice a month by the exchanges; the source publishes it about two weeks after settlement."));
      return () => p.destroy();
    },
  });
}

// ---- helpers ---------------------------------------------------------------------------------------------

function div(className: string): HTMLDivElement {
  const el = document.createElement("div");
  el.className = className;
  return el;
}

function text(s: string): HTMLElement {
  const el = document.createElement("span");
  el.textContent = s;
  return el;
}

function note(s: string): HTMLElement {
  const el = div("eq-note");
  el.textContent = s;
  return el;
}
