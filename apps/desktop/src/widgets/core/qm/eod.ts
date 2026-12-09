// Live end-of-day QM rows (v0.1): outside demo mode, a row shows the last stored daily session the
// composition host persisted (last close, 1-day change and %, volume) with the `*` badge. Pure
// helpers plus a bounded host-sync pool; QM owns no cache (S4): every value is re-read from storage
// through `fetch_ohlcv_arrow` with `as_of = now` (D3).
import type { DataHubClient, OhlcvArrowQuery, PriceAdjustmentMode } from "../../../registry/contracts";
import { decodeOhlcvArrow, isPersonalUseArrow } from "../chart/arrow_ohlcv_adapter";
import type { Bars } from "../chart/core/types";
import { encodeQuotes } from "../data/arrow";
import { PERSONAL_USE_NOTE, PERSONAL_USE_SOURCE, type FreshnessMeta } from "../data/types";

const DAY_MS = 86_400_000;
/** History window read per row: enough sessions to find the one before the last across holidays. */
export const EOD_WINDOW_DAYS = 30;
/** Host syncs in flight at once from one QM panel (each may wait on a host job; never a flood). */
export const MAX_SYNC_CONCURRENCY = 2;

export interface EodRow {
  readonly figi: string;
  /** Close of the last stored session at or before `now`. */
  readonly last: number;
  /** Close of the stored session just before it (never a later bar); null when none. */
  readonly prevClose: number | null;
  readonly volume: number | null;
  /** The last session's bar time, UTC nanoseconds. */
  readonly tsNs: number;
  /** Served (in part) by a personal-use source: labelled in the panel (D5). */
  readonly personalUse?: boolean;
}

const finite = (v: number | undefined): v is number => v !== undefined && Number.isFinite(v);

/**
 * The last stored session at or before `nowMs` and the session just before it. A bar stamped after
 * `nowMs` is ignored (D3: storage already filters by `as_of`; this is the second guard), and the
 * previous close is the bar immediately before the last one, so no later bar can stand in for it.
 */
export function eodFromBars(figi: string, bars: Bars, nowMs: number): EodRow | null {
  let i = bars.length - 1;
  while (i >= 0 && !(finite(bars.time[i]) && (bars.time[i] as number) * 1000 <= nowMs)) i--;
  if (i < 0) return null;
  const last = bars.close[i];
  if (!finite(last)) return null;
  const prev = i > 0 ? bars.close[i - 1] : undefined;
  const vol = bars.volume[i];
  return {
    figi,
    last,
    prevClose: finite(prev) && prev !== 0 ? prev : null,
    volume: finite(vol) ? vol : null,
    tsNs: Math.round((bars.time[i] as number) * 1e9),
  };
}

/** The `*` (end-of-day) freshness of a row drawn from stored daily bars. */
export function eodMeta(row: EodRow): FreshnessMeta {
  const updatedAtUtc = new Date(row.tsNs / 1e6).toISOString();
  if (row.personalUse === true) return { code: "*", sourceProvider: PERSONAL_USE_SOURCE, updatedAtUtc, entitlementNote: PERSONAL_USE_NOTE };
  return { code: "*", sourceProvider: "datahub", updatedAtUtc };
}

/** A daily bar is labelled by its session date at 00:00 UTC; QM's `Time` column shows that instant in
 *  the exchange zone, which would be the evening before west of UTC. The EOD row is stamped at noon
 *  UTC of the session date instead, so `Time` shows the session's calendar day (MM/DD) in every zone
 *  from UTC-12 to UTC+11. The freshness `updatedAtUtc` keeps the bar's own time. */
export function sessionDisplayNs(tsNs: number): number {
  const day = Math.floor(tsNs / 1e9 / 86_400);
  return (day * 86_400 + 43_200) * 1e9;
}

/** A quote-snapshot buffer carrying the EOD values (no bid/ask), written like a live quote. */
export function eodQuoteBuffer(rows: readonly EodRow[]): ArrayBuffer {
  return encodeQuotes(
    rows.map((r) => ({
      figi: r.figi,
      tsNs: sessionDisplayNs(r.tsNs),
      bid: Number.NaN,
      ask: Number.NaN,
      last: r.last,
      bidSize: Number.NaN,
      askSize: Number.NaN,
      volume: r.volume ?? Number.NaN,
    })),
  );
}

function errKind(err: unknown): string | null {
  return typeof err === "object" && err !== null && typeof (err as { kind?: unknown }).kind === "string" ? (err as { kind: string }).kind : null;
}

/**
 * Reads `figi`'s recent daily bars from storage as of `nowMs` (split-adjusted, so a split between
 * the two sessions does not show as a price move; raw when the hub serves no adjustment) and
 * returns its EOD row, or null when nothing is stored. Rejects on any other hub failure.
 */
export async function readEod(hub: DataHubClient, figi: string, nowMs: number): Promise<EodRow | null> {
  const endNs = BigInt(Math.floor(nowMs)) * 1_000_000n;
  const startNs = endNs - BigInt(EOD_WINDOW_DAYS) * BigInt(DAY_MS) * 1_000_000n;
  const query = (mode: PriceAdjustmentMode): OhlcvArrowQuery => ({
    kind: "ohlcv",
    figi,
    startNs,
    endNs,
    mode,
    asOfUtc: new Date(nowMs).toISOString(),
  });
  let buf: ArrayBuffer;
  try {
    buf = await hub.queryArrowBatch(query("SplitAdjusted"));
  } catch (err) {
    if (errKind(err) !== "adjustment_unavailable") throw err;
    buf = await hub.queryArrowBatch(query("Raw"));
  }
  if (buf.byteLength === 0) return null;
  const row = eodFromBars(figi, decodeOhlcvArrow(buf), nowMs);
  return row !== null && isPersonalUseArrow(buf) ? { ...row, personalUse: true } : row;
}

/** A FIFO of async jobs with at most `limit` running at once. */
export function createPool(limit: number): { run<T>(job: () => Promise<T>): Promise<T>; readonly active: number } {
  let active = 0;
  const waiting: (() => void)[] = [];
  const next = (): void => {
    if (active >= limit) return;
    const go = waiting.shift();
    if (go !== undefined) go();
  };
  return {
    get active() {
      return active;
    },
    run<T>(job: () => Promise<T>): Promise<T> {
      return new Promise<T>((resolve, reject) => {
        waiting.push(() => {
          active++;
          job()
            .then(resolve, reject)
            .finally(() => {
              active--;
              next();
            });
        });
        next();
      });
    },
  };
}
