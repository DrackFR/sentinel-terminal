// `.TECHA` Technical Analysis demo generator (SPEC-0016 §4.13 vi): one demo security, daily OHLCV
// (GBM with volatility regimes), fast/slow SMA overlays (0 = off), Bollinger bands (20, 2σ), RSI and
// MACD (12, 26, 9) lower panes, and a signals table derived from the crosses. SMA crosses are marked
// on the price pane. Point in time (Rule D3): the price path runs on a fixed weekday calendar from
// Jan 2015 with a stream seeded by the security only; every indicator is computed on that whole
// visible history (cut at the last weekday visible at `as_of`, midnight rule) and then the
// `start`…`end` window is sliced out, so a bar's values never depend on the as_of or the window.
import { buildArrow, date, f64, utf8 } from "../arrow";
import { mulberry32, normal, round, uniform } from "../prng";
import { dateWindow, visibleWeekdays } from "./calendar";
import { emptyRun, queryHash, runMeta, sub } from "./meta";
import { ema, isoDate, rollingStd, rsi, seedOf, sma } from "./series";
import { TECHA_SPEC } from "./specs";
import { type DemoAppDef, type DemoOutput, param } from "./types";

const nul = (v: number, dp = 2): number | null => (Number.isFinite(v) ? round(v, dp) : null);
/** Fixed origin of the price path. */
const ORIGIN = Date.UTC(2015, 0, 1);
/** Legend label of the Bollinger envelope (one entry covering both bands). */
export const BOLLINGER_LABEL = "Bollinger band 20, 2σ (upper – lower)";

export const TECHA_APP: DemoAppDef = {
  spec: TECHA_SPEC,
  version: "1.0.0",
  origin: "builtin",
  appIndex: 6,
  templateId: "technical-analysis",
  generate(params, ctx) {
    const security = param(params, "security", "FIGI:DMG00TECH011");
    const startIso = param(params, "start", "2023-12-07");
    const endIso = param(params, "end", "2026-12-07");
    const fast = Math.max(0, Math.round(param(params, "sma_fast", 20)));
    const slow = Math.max(0, Math.round(param(params, "sma_slow", 50)));
    const bollinger = param(params, "bollinger", true);
    const rsiN = Math.max(2, Math.round(param(params, "rsi_period", 14)));
    const macdOn = param(params, "macd", true);
    const qh = queryHash("TECHA", ctx.asOf, [security, startIso, endIso, fast, slow, bollinger, rsiN, macdOn]);
    // The price path depends only on the security and the calendar day, never on the window,
    // the indicator settings or the as_of.
    const rng = mulberry32(ctx.seed + (seedOf(security) % 1_000_000));
    const all = visibleWeekdays(ORIGIN, ctx.asOf);
    const N = all.length;
    const win = dateWindow(all, startIso, endIso);
    if (win.to - win.from < 2) return emptyRun(TECHA_SPEC, runMeta(ctx.asOf, qh), `no trading day of ${startIso} → ${endIso} is visible at this as_of`);
    const close: number[] = [];
    const open: number[] = [];
    const high: number[] = [];
    const low: number[] = [];
    const volume: number[] = [];
    let p = uniform(rng, 40, 160);
    let vol = 0.018;
    let drift = 0.0004;
    for (let i = 0; i < N; i += 1) {
      if (i % 60 === 0) {
        vol = uniform(rng, 0.011, 0.026);
        drift = normal(rng, 0.0004, 0.0012);
      }
      const o = p * Math.exp(normal(rng, 0, vol * 0.3));
      const c = o * Math.exp(drift + normal(rng, 0, vol));
      const h = Math.max(o, c) * Math.exp(Math.abs(normal(rng, 0, vol * 0.45)));
      const l = Math.min(o, c) * Math.exp(-Math.abs(normal(rng, 0, vol * 0.45)));
      open.push(round(o, 2));
      close.push(round(c, 2));
      high.push(round(h, 2));
      low.push(round(l, 2));
      volume.push(Math.round(uniform(rng, 0.6, 1.6) * 1_200_000 * (1 + Math.abs(c / o - 1) * 40)));
      p = c;
    }
    const smaFAll = fast >= 2 ? sma(close, fast) : [];
    const smaSAll = slow >= 2 ? sma(close, slow) : [];
    const mid = sma(close, 20);
    const sd = rollingStd(close, 20);
    const upperAll = mid.map((m, i) => m + 2 * (sd[i] ?? Number.NaN));
    const lowerAll = mid.map((m, i) => m - 2 * (sd[i] ?? Number.NaN));
    const rAll = rsi(close, rsiN);
    const e12 = ema(close, 12);
    const e26 = ema(close, 26);
    const macdAll = e12.map((v, i) => (i >= 25 ? v - (e26[i] ?? v) : Number.NaN));
    const signalAll = ema(
      macdAll.map((v) => (Number.isFinite(v) ? v : 0)),
      9,
    ).map((v, i) => (i >= 33 ? v : Number.NaN));
    const histAll = macdAll.map((v, i) => v - (signalAll[i] ?? Number.NaN));

    // The window: every column is the full-history column sliced.
    const cut = <T,>(xs: readonly T[]): T[] => xs.slice(win.from, win.to);
    const days = cut(all);
    const n = days.length;
    const end = isoDate(days[n - 1] ?? 0);
    const smaF = cut(smaFAll);
    const smaS = cut(smaSAll);
    const upper = cut(upperAll);
    const lower = cut(lowerAll);
    const r = cut(rAll);
    const macd = cut(macdAll);
    const signalLine = cut(signalAll);
    const hist = cut(histAll);
    const wClose = cut(close);

    // Signals table (side: bullish / bearish) and the SMA-cross markers of the price pane.
    const sig: { t: number; signal: string; value: number; side: string }[] = [];
    const crossMark: string[] = new Array<string>(n).fill("");
    for (let i = 1; i < n; i += 1) {
      const t = days[i] ?? 0;
      const cross = (a: readonly number[], b: readonly number[]): number => {
        const a0 = a[i - 1] ?? Number.NaN;
        const b0 = b[i - 1] ?? Number.NaN;
        const a1 = a[i] ?? Number.NaN;
        const b1 = b[i] ?? Number.NaN;
        if (![a0, b0, a1, b1].every(Number.isFinite)) return 0;
        return a0 <= b0 && a1 > b1 ? 1 : a0 >= b0 && a1 < b1 ? -1 : 0;
      };
      if (smaF.length > 0 && smaS.length > 0) {
        const c = cross(smaF, smaS);
        if (c !== 0) {
          sig.push({ t, signal: c > 0 ? `SMA ${fast} crosses above SMA ${slow}` : `SMA ${fast} crosses below SMA ${slow}`, value: wClose[i] ?? 0, side: c > 0 ? "Bullish" : "Bearish" });
          crossMark[i] = c > 0 ? "entry" : "exit";
        }
      }
      const r0 = r[i - 1] ?? Number.NaN;
      const r1 = r[i] ?? Number.NaN;
      if (r0 >= 30 && r1 < 30) sig.push({ t, signal: `RSI ${rsiN} below 30 (oversold)`, value: r1, side: "Bullish" });
      if (r0 <= 70 && r1 > 70) sig.push({ t, signal: `RSI ${rsiN} above 70 (overbought)`, value: r1, side: "Bearish" });
      if (macdOn) {
        const c = cross(macd, signalLine);
        if (c !== 0) sig.push({ t, signal: c > 0 ? "MACD crosses above signal" : "MACD crosses below signal", value: macd[i] ?? 0, side: c > 0 ? "Bullish" : "Bearish" });
      }
      if (bollinger) {
        if ((wClose[i] ?? 0) > (upper[i] ?? Number.POSITIVE_INFINITY) && (wClose[i - 1] ?? 0) <= (upper[i - 1] ?? Number.POSITIVE_INFINITY)) sig.push({ t, signal: "Close above upper band", value: wClose[i] ?? 0, side: "Bearish" });
        if ((wClose[i] ?? 0) < (lower[i] ?? Number.NEGATIVE_INFINITY) && (wClose[i - 1] ?? 0) >= (lower[i - 1] ?? Number.NEGATIVE_INFINITY)) sig.push({ t, signal: "Close below lower band", value: wClose[i] ?? 0, side: "Bullish" });
      }
    }
    sig.sort((a, b) => b.t - a.t);

    const meta = runMeta(ctx.asOf, qh);
    const cols: Record<string, ReturnType<typeof f64> | ReturnType<typeof utf8>> = { open: f64(cut(open)), high: f64(cut(high)), low: f64(cut(low)), close: f64(wClose), volume: f64(cut(volume)) };
    const series: Record<string, unknown>[] = [{ column: "close", label: "Price", type: "candle" }];
    if (smaF.length > 0) {
      cols["sma_fast"] = f64(smaF.map((v) => nul(v)));
      series.push({ column: "sma_fast", label: `SMA ${fast}`, type: "line", color: "series-1" });
    }
    if (smaS.length > 0) {
      cols["sma_slow"] = f64(smaS.map((v) => nul(v)));
      series.push({ column: "sma_slow", label: `SMA ${slow}`, type: "line", color: "series-3" });
    }
    if (bollinger) {
      cols["bb_upper"] = f64(upper.map((v) => nul(v)));
      cols["bb_lower"] = f64(lower.map((v) => nul(v)));
      // One legend entry covers both bands (its value reads "lower – upper").
      series.push({ column: "bb_upper", lower: "bb_lower", label: BOLLINGER_LABEL, type: "band", color: "text-muted" });
    }
    cols["rsi"] = f64(r.map((v) => nul(v, 1)));
    series.push({ column: "rsi", label: `RSI ${rsiN}`, type: "line", pane: 1, color: "series-4", format: "num1" });
    if (macdOn) {
      cols["macd"] = f64(macd.map((v) => nul(v, 3)));
      cols["macd_signal"] = f64(signalLine.map((v) => nul(v, 3)));
      cols["macd_hist"] = f64(hist.map((v) => nul(v, 3)));
      series.push(
        { column: "macd_hist", label: "MACD hist", type: "histogram", pane: 2, signed: true },
        { column: "macd", label: "MACD 12, 26", type: "line", pane: 2, color: "series-1" },
        { column: "macd_signal", label: "Signal 9", type: "line", pane: 2, color: "series-2", dash: "dashed" },
      );
    }
    if (smaF.length > 0 && smaS.length > 0) cols["cross"] = utf8(crossMark);
    const parts = [fast >= 2 ? `SMA ${fast}` : "", slow >= 2 ? `SMA ${slow}` : "", bollinger ? "Bollinger 20, 2σ" : "", `RSI ${rsiN}`, macdOn ? "MACD 12, 26, 9" : ""].filter((x) => x !== "");
    const chart = buildArrow(
      { time: date(days), ...cols },
      {
        ...sub(meta, `daily OHLC · ${parts.join(" · ")} · ▲▼ SMA crosses`),
        render: {
          candle: { open: "open", high: "high", low: "low", close: "close" },
          series,
          ...(cols["cross"] !== undefined ? { markers: { column: "cross" } } : {}),
          guides: [
            { value: 70, label: "overbought", pane: 1 },
            { value: 30, label: "oversold", pane: 1 },
          ],
        },
      },
    );
    const signals = buildArrow(
      { date: date(sig.map((s) => s.t)), signal: utf8(sig.map((s) => s.signal)), side: utf8(sig.map((s) => s.side)), value: f64(sig.map((s) => round(s.value, 2))) },
      {
        ...sub(meta, `${sig.length} signals · newest first · to ${end}`),
        key: "date",
        render: {
          size: "xs",
          columns: {
            date: { label: "Date", format: "date", width: "88px" },
            signal: { width: "minmax(0, 2.6fr)" },
            side: { label: "Side", width: "64px", tones: { Bullish: "up", Bearish: "down" } },
            value: { label: "Value", format: "num2", width: "64px" },
          },
        },
      },
    );
    const outputs: DemoOutput[] = [
      { id: "chart", kind: "TimeSeries", rows: n, arrow: chart },
      { id: "signals", kind: "Table", rows: sig.length, arrow: signals },
    ];
    return { outputs };
  },
};
