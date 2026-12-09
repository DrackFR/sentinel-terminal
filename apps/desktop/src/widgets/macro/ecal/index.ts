// ECAL — Economic calendar (vertical slice 3, brief §1). Modifier `BR` / `US` (none = both). The
// window runs from 14 days back to 30 days ahead, grouped by day, in one `DataTable`: Date · Time
// (source wall time + zone, or "TBA" for a date-only schedule) · Region · Authority · Event ·
// Ref. period · Status · Actual (first print) · Prior. Status comes from the host's SPEC-0031 §4.5
// `display_state`: `Released ✓` needs a linked first print visible at as-of; a past date alone is
// `Due`. Every read carries `asOfUtc` (D3); data comes through the DataHub client only (S4).
import "../macro.css";
import type { WidgetMountContext } from "../../../registry/contracts";
import { DataTable, EmptyState, PanelToolbar, Statement, getPanelHost } from "../../../ui";
import type { Column, PanelHelp } from "../../../ui";
import { h } from "../../../ui/types";
import { getLogger } from "../../../telemetry/logger";
import { isDemoFrozen } from "../../core/data/demo-hub";
import { type HostSyncResult, syncMacro } from "../../core/data/host-sync";
import type { FreshnessMeta } from "../../core/data/types";
import {
  FRED_NOTICE,
  REGIONS,
  SOURCE_TZ,
  type CalendarRow,
  type MacroCatalog,
  type MonitorRow,
  type Region,
  calendarQuery,
  decodeCalendar,
  decodeMonitor,
  errorKind,
  fmtPeriod,
  fmtValue,
  isNotReady,
  loadCatalog,
  monitorQuery,
} from "../model";

const log = getLogger("widgets.macro");

export const ECAL_HELP: PanelHelp = {
  summary: "Scheduled macro releases from 14 days back to 30 days ahead: Brazil from the IBGE release calendar, the US from FRED release dates (with your key).",
  sections: [
    { title: "Status", body: "Released ✓ only once Sentinel holds the first print of that release's period; a past date alone shows Due. Tentative marks a provisional date." },
    { title: "Time", body: "The source's own wall time and zone; TBA when the source gives a date only." },
  ],
};

export const BACK_DAYS = 14;
export const AHEAD_DAYS = 30;
const DAY_MS = 86_400_000;

export const STATUS_TEXT: Readonly<Record<string, string>> = {
  upcoming: "Upcoming",
  due: "Due",
  released: "Released ✓",
  tentative: "Tentative",
  rescheduled: "Rescheduled",
  cancelled: "Cancelled",
  withdrawn: "Withdrawn",
};

export const EMPTY_LEAD = "No releases in this window.";
export const EMPTY_REST = "The calendar shows 14 days back to 30 days ahead.";
export const SYNCING_LEAD = "Fetching the release calendar.";
export const SYNCING_REST = "The data host is syncing release dates.";
export const OFFLINE_LEAD = "Data host offline.";
export const OFFLINE_REST = "The calendar needs the data host.";
export const US_NOT_YET_LEAD = "US release dates are not available yet.";
export const US_NOT_YET_REST = "They will use your own FRED API key, added in KEYS.";
export const DEMO_LEAD = "Demo workspace.";
export const DEMO_REST = "The calendar comes from the data host; open ECAL BR in the app.";

export interface EcalLine {
  readonly row: CalendarRow;
  /** The event title for display (an IBGE page anchor such as `#pimpf1` dropped). */
  readonly event: string;
  /** Source-zone calendar date `YYYY-MM-DD` (the group). */
  readonly day: string;
  readonly time: string;
  readonly refPeriod: string;
  readonly status: string;
  readonly actual: string;
  readonly prior: string;
}

function wall(ms: number, tz: string): { date: string; time: string } {
  const parts = new Intl.DateTimeFormat("en-CA", { timeZone: tz, year: "numeric", month: "2-digit", day: "2-digit", hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).formatToParts(new Date(ms));
  const get = (t: string): string => parts.find((p) => p.type === t)?.value ?? "00";
  return { date: `${get("year")}-${get("month")}-${get("day")}`, time: `${get("hour")}:${get("minute")}` };
}

/** `Sao Paulo` from `America/Sao_Paulo`. */
export function zoneLabel(tz: string): string {
  return (tz.split("/").pop() ?? tz).replace(/_/g, " ");
}

/** Date and time cells: the source wall time and zone, or "TBA" for a date-only schedule. */
export function scheduleCells(row: CalendarRow): { day: string; time: string } {
  const tz = row.tz ?? SOURCE_TZ[row.region === "US" ? "US" : "BR"];
  const w = wall(row.scheduledUtc, tz);
  const day = row.localWall !== null && /^\d{4}-\d{2}-\d{2}/.test(row.localWall) ? row.localWall.slice(0, 10) : w.date;
  if (row.precision === "day") return { day, time: "TBA" };
  const t = row.localWall !== null && /T\d{2}:\d{2}/.test(row.localWall) ? row.localWall.slice(11, 16) : w.time;
  return { day, time: `${t} ${zoneLabel(tz)}` };
}

/** Display title: IBGE product names can carry a page anchor (`PIM-PF Brasil#pimpf1`). */
export function eventTitle(title: string): string {
  const cut = title.split("#")[0]?.trim() ?? "";
  return cut === "" ? title : cut;
}

/** The status text; `Released ✓` only with the host's evidence (`display_state = released`). */
export function statusText(row: CalendarRow): string {
  return STATUS_TEXT[row.displayState] ?? "Due";
}

/** Builds the table lines: actual from the evidencing first print, prior from the monitor at as-of. */
export function ecalLines(rows: readonly CalendarRow[], catalog: MacroCatalog | null, monitor: readonly MonitorRow[]): EcalLine[] {
  const series = new Map((catalog?.series ?? []).map((s) => [s.seriesId, s]));
  return [...rows]
    // Schedule order; a date-only row leads its instant (SPEC-0031 §4.2).
    .sort((a, b) => a.scheduledUtc - b.scheduledUtc || (a.precision === "day" ? 0 : 1) - (b.precision === "day" ? 0 : 1) || a.title.localeCompare(b.title))
    .map((row) => {
      const released = row.displayState === "released";
      // Actual, Prior and unit MUST come from the same series: use `actualSeriesId` when
      // released, otherwise the first linked series in catalog order (IPCA: m/m before 12m).
      const link =
        (released && row.actualSeriesId !== null ? row.actualSeriesId : undefined) ??
        (catalog?.series ?? []).find((s) => row.seriesLinks.includes(s.seriesId))?.seriesId ??
        row.seriesLinks[0];
      const spec = link === undefined ? undefined : series.get(link);
      const unit = spec?.unit ?? "";
      const { day, time } = scheduleCells(row);
      let prior: number | null = null;
      if (link !== undefined && row.referenceStart !== null) {
        const mine = monitor.filter((m) => m.seriesId === link).sort((a, b) => b.date - a.date);
        prior = mine.find((m) => m.date < (row.referenceStart as number))?.value ?? null;
      }
      return {
        row,
        event: eventTitle(row.title),
        day,
        time,
        refPeriod: row.referenceStart === null ? "—" : fmtPeriod(row.referenceStart, spec?.frequency ?? "monthly"),
        status: statusText(row),
        actual: released ? fmtValue(row.actual, unit) : "—",
        prior: fmtValue(prior, unit),
      };
    });
}

export interface EcalHandle {
  unmount(): void;
  setVisible(visible: boolean): void;
  readonly ready: Promise<void>;
}

export function mountEcal(container: HTMLElement, ctx: WidgetMountContext): EcalHandle {
  const host = getPanelHost(container);
  host?.setHelp(ECAL_HELP);
  const hub = ctx.dataHub;
  const root = h("div", "macro ecal");
  container.append(root);
  const mod = ctx.modifier?.toUpperCase();
  const regions: readonly Region[] = mod === "BR" ? ["BR"] : mod === "US" ? ["US"] : REGIONS;
  root.dataset["regions"] = regions.join(",");

  let disposed = false;
  let catalog: MacroCatalog | null = null;
  let lines: EcalLine[] = [];
  let readErr: unknown = null;
  let syncing = false;
  const fails = new Map<Region, Extract<HostSyncResult, { kind: "error" }>>();
  let reportedKey = "";
  let busy = 0;
  let seq = 0;
  const setBusy = (d: number): void => {
    busy += d;
    host?.setBusy(busy > 0);
  };

  const caption = h("span", "macro__lbl", `${regions.join(" + ")} · ${BACK_DAYS} days back to ${AHEAD_DAYS} ahead`);
  const toolbar = PanelToolbar({ left: [caption] });
  const note = h("div", "macro__note");
  note.hidden = true;
  const body = h("div", "macro__body");
  const footer = h("div", "macro__notice", FRED_NOTICE);
  footer.hidden = true;
  footer.dataset["role"] = "fred-notice";
  root.append(toolbar.el, note, body, footer);

  let grid: ReturnType<typeof DataTable<EcalLine>> | null = null;
  let empty: { destroy(): void } | null = null;
  let noteSt: { destroy(): void } | null = null;
  const clearBody = (): void => {
    grid?.destroy();
    grid = null;
    empty?.destroy();
    empty = null;
    body.replaceChildren();
  };
  const showEmpty = (state: string, lead: string, rest: string, actions?: { label: string; onClick: () => void }[]): void => {
    clearBody();
    footer.hidden = true;
    const st = EmptyState({ lead, rest, ...(actions !== undefined ? { actions } : {}) });
    empty = st;
    body.append(st.el);
    root.dataset["state"] = state;
  };
  const setNote = (lead: string | null, rest = ""): void => {
    noteSt?.destroy();
    noteSt = null;
    note.hidden = lead === null;
    if (lead === null) return;
    const st = Statement({ lead, rest, size: "sm" });
    noteSt = st;
    note.replaceChildren(st.el);
  };

  const columns: Column<EcalLine>[] = [
    { id: "date", header: "Date", width: "minmax(72px, 0.8fr)", value: (l) => l.day, render: (l) => h("span", "macro__dim", l.day) },
    { id: "time", header: "Time", width: "minmax(88px, 0.9fr)", value: (l) => l.time, render: (l) => h("span", l.time === "TBA" ? "macro__dim" : "macro__v", l.time) },
    { id: "region", header: "Region", width: "minmax(40px, 0.4fr)", value: (l) => l.row.region },
    { id: "authority", header: "Authority", width: "minmax(56px, 0.6fr)", value: (l) => l.row.authority, render: (l) => h("span", "macro__dim", l.row.authority) },
    { id: "event", header: "Event", width: "minmax(140px, 2fr)", value: (l) => l.event, render: (l) => h("span", "macro__ind", l.event) },
    { id: "ref", header: "Ref. period", width: "minmax(64px, 0.7fr)", value: (l) => l.refPeriod, render: (l) => h("span", "macro__dim", l.refPeriod) },
    {
      id: "status",
      header: "Status",
      width: "minmax(80px, 0.8fr)",
      value: (l) => l.status,
      render: (l) => {
        const el = h("span", `macro__status is-${l.row.displayState}`, l.status);
        el.dataset["state"] = l.row.displayState;
        return el;
      },
    },
    { id: "actual", header: "Actual", align: "right", width: "minmax(56px, 0.6fr)", value: (l) => l.actual, render: (l) => h("span", "macro__v", l.actual) },
    { id: "prior", header: "Prior", align: "right", width: "minmax(56px, 0.6fr)", value: (l) => l.prior, render: (l) => h("span", "macro__dim", l.prior) },
  ];

  function blockedUs(): Extract<HostSyncResult, { kind: "error" }> | undefined {
    const f = fails.get("US");
    return f !== undefined && ["NO_ROUTE", "MISSING_CREDENTIAL", "VAULT_LOCKED"].includes(f.code) ? f : undefined;
  }

  function render(): void {
    if (disposed) return;
    const usBlocked = blockedUs();
    const usText = usBlocked === undefined ? null : usBlocked.code === "NO_ROUTE" ? { lead: US_NOT_YET_LEAD, rest: US_NOT_YET_REST } : { lead: usBlocked.lead, rest: usBlocked.rest };
    const other = [...fails.entries()].find(([r, f]) => !(r === "US" && f === usBlocked))?.[1];
    if (lines.length > 0) {
      if (grid === null) {
        clearBody();
        grid = DataTable<EcalLine>({ columns, rows: lines, rowKey: (l) => l.row.eventId, groupBy: (l) => l.day, size: "xs" });
        // Rows keep the schedule order: header clicks never sort.
        grid.el.addEventListener("click", (ev) => {
          if ((ev.target as HTMLElement).closest(".ui-table__head") !== null) ev.stopPropagation();
        }, true);
        body.replaceChildren(grid.el);
      } else {
        grid.update({ rows: lines });
      }
      footer.hidden = !lines.some((l) => l.row.region === "US");
      const n = other ?? (usText === null ? undefined : { lead: usText.lead, rest: usText.rest });
      setNote(n === undefined ? null : n.lead, n?.rest ?? "");
      root.dataset["state"] = "table";
      return;
    }
    setNote(null);
    if (isDemoFrozen()) return showEmpty("demo", DEMO_LEAD, DEMO_REST);
    const keys = ctx.openFunction === undefined ? undefined : [{ label: "Open KEYS", onClick: () => ctx.openFunction?.("KEYS") }];
    if (usText !== null && regions.length === 1) return showEmpty("us-blocked", usText.lead, usText.rest, keys);
    if (other !== undefined) return showEmpty("sync-error", other.lead, other.rest);
    if (syncing) return showEmpty("syncing", SYNCING_LEAD, SYNCING_REST);
    if (readErr !== null && !isNotReady(readErr)) return showEmpty("offline", OFFLINE_LEAD, OFFLINE_REST);
    return showEmpty("empty", EMPTY_LEAD, EMPTY_REST);
  }

  async function read(): Promise<void> {
    const my = ++seq;
    const now = Date.now();
    const asOf = new Date(now).toISOString();
    setBusy(1);
    try {
      if (catalog === null) catalog = await loadCatalog(hub).catch(() => null);
      const [cal, ...mons] = await Promise.all([
        hub.queryArrowBatch(calendarQuery(new Date(now - BACK_DAYS * DAY_MS).toISOString(), new Date(now + AHEAD_DAYS * DAY_MS).toISOString(), regions, asOf)),
        ...regions.map((r) => hub.queryArrowBatch(monitorQuery(r, false, asOf)).catch(() => new ArrayBuffer(0))),
      ]);
      if (disposed || my !== seq) return;
      const rows = decodeCalendar(cal as ArrayBuffer);
      const monitor = mons.flatMap((b) => decodeMonitor(b));
      lines = ecalLines(rows, catalog, monitor);
      readErr = null;
      if (rows.length > 0) {
        const latest = new Date(Math.max(...rows.map((r) => Math.max(r.knownAt, r.actualKnownAt ?? 0)))).toISOString();
        const meta: FreshnessMeta = { code: "*", sourceProvider: regions.includes("US") && !regions.includes("BR") ? "fred_alfred" : "ibge", updatedAtUtc: latest };
        const key = `${meta.sourceProvider}|${meta.updatedAtUtc}`;
        if (key !== reportedKey) {
          reportedKey = key;
          ctx.onFreshnessChange(meta);
        }
      }
    } catch (err) {
      if (disposed || my !== seq) return;
      lines = [];
      readErr = err;
      if (!isNotReady(err)) log.warn("ecal read failed", { kind: errorKind(err).kind });
    } finally {
      setBusy(-1);
    }
    render();
  }

  /** Reads, syncs each region's calendar and series (Released needs the first prints), re-reads. */
  async function refresh(): Promise<void> {
    await read();
    if (disposed || isDemoFrozen()) return;
    syncing = true;
    if (lines.length === 0) render();
    setBusy(1);
    let reload = false;
    try {
      for (const r of regions) {
        for (const dataset of ["econ_calendar", "macro_series"] as const) {
          const res = await syncMacro(hub, dataset, r, false, () => !disposed);
          if (disposed) return;
          if (res.kind === "reload") reload = true;
          if (res.kind === "error") {
            log.info("ecal host sync unavailable", { code: res.code });
            fails.set(r, res);
            break;
          }
        }
      }
    } finally {
      setBusy(-1);
    }
    syncing = false;
    if (reload) await read();
    else render();
  }

  const ready = refresh().catch(() => undefined);

  return {
    ready,
    setVisible() {
      /* no timers */
    },
    unmount() {
      if (disposed) return;
      disposed = true;
      clearBody();
      noteSt?.destroy();
      toolbar.destroy();
      root.remove();
      if (host !== undefined) {
        host.setHelp(undefined);
        host.setBusy(false);
      }
    },
  };
}
