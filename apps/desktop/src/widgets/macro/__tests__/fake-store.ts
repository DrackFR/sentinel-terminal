// Test double for the macro reads: a tiny point-in-time store over stored vintages that answers the
// `analytics` ops exactly like the desktop commands (every read filters `known_at <= asOfUtc`
// before ranking, D3) and encodes the same Arrow schemas, plus `macro_catalog` and
// `request_macro_sync` control commands.
import { Bool, DateDay, Field, Float64, Int32, List, Table, TimestampNanosecond, Utf8, type Vector, tableToIPC, vectorFromArray } from "apache-arrow";
import type { ArrowQueryRequest, DataHubClient } from "../../../registry/contracts";
import type { MacroCatalog } from "../model";

export interface StoredVintage {
  readonly seriesId: string;
  readonly date: string;
  readonly knownAt: string;
  readonly value: number;
  readonly vintageId: string;
  readonly preliminary?: boolean;
}

export interface StoredEvent {
  readonly eventId: string;
  readonly region: "br" | "us";
  readonly title: string;
  readonly precision: "instant" | "minute" | "day";
  readonly scheduledUtc: string;
  readonly localWall: string | null;
  readonly tz: string | null;
  readonly referenceStart: string | null;
  readonly referenceEnd: string | null;
  readonly links: readonly string[];
  readonly knownAt: string;
  readonly displayState: string;
  readonly actual: number | null;
  readonly actualKnownAt: string | null;
  readonly actualSeriesId?: string | null;
}

export const CATALOG: MacroCatalog = {
  series: [
    { seriesId: "ibge.sidra.1737.63", region: "BR", label: "IPCA m/m", unit: "% m/m", frequency: "monthly", source: "ibge_sidra", transform: "level", calendarProduct: "IPCA" },
    { seriesId: "ibge.sidra.5932.6564", region: "BR", label: "GDP q/q (SA)", unit: "% q/q", frequency: "quarterly", source: "ibge_sidra", transform: "level", calendarProduct: null },
    { seriesId: "bcb.sgs.432", region: "BR", label: "Selic target", unit: "% p.a.", frequency: "daily", source: "bcb_sgs", transform: "level", calendarProduct: null },
    { seriesId: "fred.UNRATE", region: "US", label: "Unemployment rate", unit: "%", frequency: "monthly", source: "fred_alfred", transform: "level", calendarProduct: null },
  ],
  focusIndicators: [
    { token: "IPCA", label: "IPCA", unit: "%" },
    { token: "PIB_Total", label: "GDP", unit: "%" },
  ],
  focusReferenceYears: 3,
};

const ms = (iso: string): number => Date.parse(iso.length === 10 ? `${iso}T00:00:00Z` : iso);

/** Every PIT-latest vintage per observation date known at `asOf`. */
function pit(rows: readonly StoredVintage[], asOf: number): StoredVintage[] {
  const best = new Map<string, StoredVintage>();
  for (const r of rows) {
    if (ms(r.knownAt) > asOf) continue;
    const cur = best.get(r.date);
    if (cur === undefined || ms(r.knownAt) > ms(cur.knownAt) || (ms(r.knownAt) === ms(cur.knownAt) && r.vintageId > cur.vintageId)) best.set(r.date, r);
  }
  return [...best.values()].sort((a, b) => ms(a.date) - ms(b.date));
}

const utf8 = (v: (string | null)[]) => vectorFromArray(v, new Utf8());
const day = (v: (string | null)[]) => vectorFromArray(v.map((d) => (d === null ? null : new Date(ms(d)))), new DateDay());
const ts = (v: (string | null)[]) => vectorFromArray(v.map((d) => (d === null ? null : ms(d))), new TimestampNanosecond("UTC"));
const f64 = (v: (number | null)[]) => vectorFromArray(v, new Float64());
const i32 = (v: number[]) => vectorFromArray(v, new Int32());
const bool = (v: boolean[]) => vectorFromArray(v, new Bool());

// eslint-disable-next-line @typescript-eslint/no-explicit-any
function ipc(columns: Record<string, Vector<any>>): ArrayBuffer {
  const bytes = tableToIPC(new Table(columns), "stream");
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

/** `macro_pit_arrow_schema` (also the vintages read). */
export function encodePit(rows: readonly StoredVintage[]): ArrayBuffer {
  return ipc({
    series_id: utf8(rows.map((r) => r.seriesId)),
    observation_date: day(rows.map((r) => r.date)),
    known_at: ts(rows.map((r) => r.knownAt)),
    realtime_end: ts(rows.map(() => null)),
    vintage_id: utf8(rows.map((r) => r.vintageId)),
    value: f64(rows.map((r) => r.value)),
    is_preliminary: bool(rows.map((r) => r.preliminary === true)),
    source_provider: utf8(rows.map((r) => (r.seriesId.startsWith("fred.") ? "fred_alfred" : r.seriesId.startsWith("ibge.") ? "ibge" : "bcb"))),
  });
}

/** `macro_monitor_arrow_schema`: the last two dates per series known at `asOf`. */
export function encodeMonitor(store: readonly StoredVintage[], ids: readonly string[], asOf: number): ArrayBuffer {
  const out: { r: StoredVintage; rank: number; first: StoredVintage; revisions: number }[] = [];
  for (const id of ids) {
    const mine = store.filter((v) => v.seriesId === id);
    const latest = pit(mine, asOf).reverse().slice(0, 2);
    latest.forEach((r, i) => {
      const all = mine.filter((v) => v.date === r.date && ms(v.knownAt) <= asOf).sort((a, b) => ms(a.knownAt) - ms(b.knownAt));
      let revisions = 0;
      for (let k = 1; k < all.length; k++) if (all[k]!.value !== all[k - 1]!.value) revisions++;
      out.push({ r, rank: i + 1, first: all[0]!, revisions });
    });
  }
  return ipc({
    series_id: utf8(out.map((o) => o.r.seriesId)),
    rank: i32(out.map((o) => o.rank)),
    observation_date: day(out.map((o) => o.r.date)),
    value: f64(out.map((o) => o.r.value)),
    is_preliminary: bool(out.map((o) => o.r.preliminary === true)),
    known_at: ts(out.map((o) => o.r.knownAt)),
    vintage_id: utf8(out.map((o) => o.r.vintageId)),
    first_known_at: ts(out.map((o) => o.first.knownAt)),
    first_vintage_id: utf8(out.map((o) => o.first.vintageId)),
    revisions: i32(out.map((o) => o.revisions)),
  });
}

/** `econ_calendar_view_schema` (the columns ECAL reads). */
export function encodeCalendar(rows: readonly StoredEvent[]): ArrayBuffer {
  return ipc({
    event_id: utf8(rows.map((r) => r.eventId)),
    source_provider: utf8(rows.map((r) => (r.region === "us" ? "fred_alfred" : "ibge"))),
    scope: utf8(rows.map(() => "release_calendar")),
    key_strength: utf8(rows.map(() => "derived")),
    region: utf8(rows.map((r) => r.region)),
    authority: utf8(rows.map((r) => (r.region === "us" ? "BLS" : "IBGE"))),
    kind: utf8(rows.map(() => "other")),
    title: utf8(rows.map((r) => r.title)),
    precision: utf8(rows.map((r) => r.precision)),
    scheduled_utc: ts(rows.map((r) => r.scheduledUtc)),
    local_wall: utf8(rows.map((r) => r.localWall)),
    tz: utf8(rows.map((r) => r.tz)),
    reference_start: day(rows.map((r) => r.referenceStart)),
    reference_end: day(rows.map((r) => r.referenceEnd)),
    series_links: vectorFromArray(
      rows.map((r) => [...r.links]),
      new List(new Field("item", new Utf8(), true)),
    ),
    known_at: ts(rows.map((r) => r.knownAt)),
    display_state: utf8(rows.map((r) => r.displayState)),
    actual: f64(rows.map((r) => r.actual)),
    actual_known_at: ts(rows.map((r) => r.actualKnownAt)),
    actual_series_id: utf8(rows.map((r) => r.actualSeriesId ?? null)),
  });
}

export interface FakeMacroHub {
  readonly hub: DataHubClient;
  readonly queries: ArrowQueryRequest[];
  readonly syncs: { dataset: string; region: string; force: boolean }[];
}

/** `sync(region, dataset)` returns the sync DTO state or throws the given IPC error. */
export function fakeMacroHub(
  store: readonly StoredVintage[],
  events: readonly StoredEvent[] = [],
  sync: (region: string, dataset: string) => { state: string } | { error: unknown } = () => ({ state: "fresh" }),
): FakeMacroHub {
  const queries: ArrowQueryRequest[] = [];
  const syncs: { dataset: string; region: string; force: boolean }[] = [];
  const hub: DataHubClient = {
    subscribeTopic: async () => async () => undefined,
    async queryArrowBatch(r) {
      queries.push(r);
      if (r.kind !== "analytics") throw { kind: "not_ready", detail: { component: "test" } };
      const asOf = Date.parse(r.asOfUtc);
      const a = r.args;
      switch (r.op) {
        case "macro.monitor": {
          const ids = CATALOG.series.filter((s) => s.region === a["region"]).map((s) => s.seriesId);
          return encodeMonitor(store, ids, asOf);
        }
        case "macro.pit": {
          const start = typeof a["startDate"] === "string" ? ms(a["startDate"]) : -Infinity;
          return encodePit(pit(store.filter((v) => v.seriesId === a["seriesId"]), asOf).filter((v) => ms(v.date) >= start));
        }
        case "macro.vintages": {
          const from = typeof a["obsFrom"] === "string" ? ms(a["obsFrom"]) : -Infinity;
          const to = typeof a["obsTo"] === "string" ? ms(a["obsTo"]) : Infinity;
          return encodePit(store.filter((v) => v.seriesId === a["seriesId"] && ms(v.knownAt) <= asOf && ms(v.date) >= from && ms(v.date) <= to));
        }
        case "econ.calendar": {
          const regions = (a["regions"] as string[]).map((x) => x.toLowerCase());
          return encodeCalendar(events.filter((e) => regions.includes(e.region) && ms(e.knownAt) <= asOf));
        }
        default:
          throw { kind: "not_ready", detail: { component: "fetch_analytics_arrow" } };
      }
    },
    async executeControlCommand<T>(name: string, payload: unknown): Promise<T> {
      if (name === "macro_catalog") return CATALOG as T;
      if (name === "request_macro_sync") {
        const args = (payload as { args: { dataset: string; region: string; force: boolean } }).args;
        syncs.push(args);
        const res = sync(args.region, args.dataset);
        if ("error" in res) throw res.error;
        return { state: res.state, jobId: "j", providerId: null, rowsWritten: 0, completedAtUtc: null, freshness: "*" } as T;
      }
      throw new Error(`unexpected ${name}`);
    },
  };
  return { hub, queries, syncs };
}
