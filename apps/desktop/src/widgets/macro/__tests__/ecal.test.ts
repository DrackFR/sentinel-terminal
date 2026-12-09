// @vitest-environment jsdom
// ECAL (vertical slice 3, brief §4 PR3 tests): `Released ✓` only with the host's evidence (a past
// date alone stays `Due`), "TBA" for a date-only schedule, actual / prior, grouping by day, the
// window and asOfUtc on the read, the US blocked state and the FRED notice.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AnalyticsArrowQuery, DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { AHEAD_DAYS, BACK_DAYS, US_NOT_YET_LEAD, ecalLines, eventTitle, mountEcal, scheduleCells, statusText, type EcalHandle } from "../ecal/index";
import type { CalendarRow, MonitorRow } from "../model";
import { type StoredEvent, type StoredVintage, fakeMacroHub } from "./fake-store";

const NOW = "2026-12-09T15:00:00Z";

const STORE: StoredVintage[] = [
  { seriesId: "ibge.sidra.1737.63", date: "2026-09-01", knownAt: "2026-10-09T12:00:00Z", value: 0.48, vintageId: "ibge-1737-63-off-202609" },
  { seriesId: "ibge.sidra.1737.63", date: "2026-10-01", knownAt: "2026-11-12T12:00:00Z", value: 0.14, vintageId: "ibge-1737-63-off-202610" },
];

const ev = (o: Partial<StoredEvent> & Pick<StoredEvent, "eventId" | "title" | "scheduledUtc" | "displayState">): StoredEvent => ({
  region: "br",
  precision: "minute",
  localWall: null,
  tz: "America/Sao_Paulo",
  referenceStart: null,
  referenceEnd: null,
  links: [],
  knownAt: "2026-12-01T10:00:00Z",
  actual: null,
  actualKnownAt: null,
  ...o,
});

const EVENTS: StoredEvent[] = [
  ev({
    eventId: "ibge-ipca-202611",
    title: "IPCA",
    scheduledUtc: "2026-12-11T12:00:00Z",
    localWall: "2026-12-11T09:00:00",
    referenceStart: "2026-11-01",
    referenceEnd: "2026-11-30",
    links: ["ibge.sidra.1737.63"],
    displayState: "upcoming",
  }),
  ev({
    eventId: "ibge-ipca-202610",
    title: "IPCA",
    scheduledUtc: "2026-11-12T12:00:00Z",
    localWall: "2026-11-12T09:00:00",
    referenceStart: "2026-10-01",
    referenceEnd: "2026-10-31",
    links: ["ibge.sidra.1737.63"],
    knownAt: "2026-11-01T10:00:00Z",
    displayState: "released",
    actual: 0.14,
    actualKnownAt: "2026-11-12T12:00:00Z",
  }),
  // Past date, no linked first print yet: Due, never Released. Date only: TBA.
  ev({
    eventId: "ibge-pnad-202610",
    title: "PNAD Contínua",
    precision: "day",
    scheduledUtc: "2026-12-05T03:00:00Z",
    localWall: "2026-12-05",
    referenceStart: "2026-10-01",
    referenceEnd: "2026-10-31",
    displayState: "due",
  }),
];

let container: HTMLElement;
const handles: EcalHandle[] = [];

function ctx(hub: DataHubClient, modifier: string | null = "BR", over: Partial<WidgetMountContext> = {}): WidgetMountContext {
  const c: WidgetMountContext = { panelId: "p1", commandCode: "ECAL", invokedCode: "ECAL", tickerGroup: "None", dataHub: hub, onFreshnessChange: vi.fn(), onNavigateSymbol: vi.fn(), ...over };
  if (modifier !== null) c.modifier = modifier;
  return c;
}

async function mount(c: WidgetMountContext): Promise<EcalHandle> {
  const h = mountEcal(container, c);
  handles.push(h);
  await h.ready;
  return h;
}

const q = <T extends HTMLElement = HTMLElement>(sel: string): T | null => container.querySelector<T>(sel);
const cells = (id: string): string[] => [...container.querySelectorAll<HTMLElement>(`[data-key="${id}"] [role=cell]`)].map((c) => c.textContent ?? "");

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date(NOW));
  window.history.replaceState(null, "", "/");
  container = document.createElement("div");
  document.body.append(container);
});

afterEach(() => {
  for (const h of handles.splice(0)) h.unmount();
  container.remove();
  vi.useRealTimers();
});

describe("ECAL status and schedule", () => {
  it("Released ✓ needs the host's evidence: a past date alone shows Due", () => {
    const base = { eventId: "x", region: "BR", authority: "IBGE", title: "t", precision: "minute", scheduledUtc: Date.parse("2026-12-01T12:00:00Z"), localWall: null, tz: null, referenceStart: null, referenceEnd: null, seriesLinks: [], actual: null, actualKnownAt: null, knownAt: 0 } satisfies Omit<CalendarRow, "displayState">;
    expect(statusText({ ...base, displayState: "due" })).toBe("Due");
    expect(statusText({ ...base, displayState: "released" })).toBe("Released ✓");
    expect(statusText({ ...base, displayState: "upcoming" })).toBe("Upcoming");
    expect(statusText({ ...base, displayState: "tentative" })).toBe("Tentative");
    // An unknown literal never upgrades to Released.
    expect(statusText({ ...base, displayState: "bogus" })).toBe("Due");
    expect(scheduleCells({ ...base, displayState: "due", precision: "day", localWall: "2026-12-05", tz: "America/Sao_Paulo" })).toEqual({ day: "2026-12-05", time: "TBA" });
    expect(scheduleCells({ ...base, displayState: "due", localWall: "2026-12-11T09:00:00", tz: "America/Sao_Paulo" })).toEqual({ day: "2026-12-11", time: "09:00 Sao Paulo" });
  });

  it("drops IBGE page anchors from titles and takes actual/prior from the first link in catalog order", () => {
    expect(eventTitle("PIM-PF Brasil#pimpf1")).toBe("PIM-PF Brasil");
    expect(eventTitle("IPCA")).toBe("IPCA");
    const catalog = {
      series: [
        { seriesId: "ibge.sidra.1737.63", region: "BR", label: "IPCA m/m", unit: "% m/m", frequency: "monthly", source: "ibge_sidra", transform: "level", calendarProduct: "IPCA" },
        { seriesId: "ibge.sidra.1737.2265", region: "BR", label: "IPCA 12m", unit: "%", frequency: "monthly", source: "ibge_sidra", transform: "level", calendarProduct: "IPCA" },
      ],
      focusIndicators: [],
      focusReferenceYears: 3,
    };
    const m = (seriesId: string, date: string, value: number): MonitorRow => ({ seriesId, rank: 1, date: Date.parse(`${date}T00:00:00Z`), value, preliminary: false, knownAt: 0, vintageId: "v", firstKnownAt: 0, firstVintageId: "v", revisions: 0 });
    const row: CalendarRow = { eventId: "e", region: "BR", authority: "IBGE", title: "Índice Nacional de Preços ao Consumidor Amplo#ipca", precision: "minute", scheduledUtc: Date.parse("2026-12-11T12:00:00Z"), localWall: "2026-12-11T09:00:00", tz: "America/Sao_Paulo", referenceStart: Date.parse("2026-11-01T00:00:00Z"), referenceEnd: Date.parse("2026-11-30T00:00:00Z"), seriesLinks: ["ibge.sidra.1737.2265", "ibge.sidra.1737.63"], displayState: "upcoming", actual: null, actualKnownAt: null, knownAt: 0 };
    const [line] = ecalLines([row], catalog, [m("ibge.sidra.1737.2265", "2026-10-01", 4.63), m("ibge.sidra.1737.63", "2026-10-01", 0.14)]);
    expect(line?.event).toBe("Índice Nacional de Preços ao Consumidor Amplo");
    expect(line?.prior).toBe("0.14");
  });

  it("renders the window grouped by day: Released with actual, Due for a past date without evidence, TBA, prior", async () => {
    const fake = fakeMacroHub(STORE, EVENTS);
    await mount(ctx(fake.hub));
    expect(q(".ecal")?.dataset["state"]).toBe("table");
    const cal = fake.queries.find((r) => r.kind === "analytics" && r.op === "econ.calendar") as AnalyticsArrowQuery;
    expect(cal.asOfUtc).toBe("2026-12-09T15:00:00.000Z");
    expect(cal.args["regions"]).toEqual(["BR"]);
    expect(Date.parse(NOW) - Date.parse(cal.args["fromUtc"] as string)).toBe(BACK_DAYS * 86_400_000);
    expect(Date.parse(cal.args["toUtc"] as string) - Date.parse(NOW)).toBe(AHEAD_DAYS * 86_400_000);

    // Date · Time · Region · Authority · Event · Ref. period · Status · Actual · Prior
    expect(cells("ibge-ipca-202610")).toEqual(["2026-11-12", "09:00 Sao Paulo", "BR", "IBGE", "IPCA", "Oct 2026", "Released ✓", "0.14", "0.48"]);
    expect(cells("ibge-pnad-202610")).toEqual(["2026-12-05", "TBA", "BR", "IBGE", "PNAD Contínua", "Oct 2026", "Due", "—", "—"]);
    expect(cells("ibge-ipca-202611")).toEqual(["2026-12-11", "09:00 Sao Paulo", "BR", "IBGE", "IPCA", "Nov 2026", "Upcoming", "—", "0.14"]);
    // Grouped by day, schedule order.
    const groups = [...container.querySelectorAll<HTMLElement>(".ui-table__group")].map((g) => g.textContent ?? "");
    expect(groups.map((g) => g.slice(0, 10))).toEqual(["2026-11-12", "2026-12-05", "2026-12-11"]);
    // No FRED row: no notice.
    expect(q('[data-role="fred-notice"]')?.hidden).toBe(true);
    // It synced the calendar and the series that evidence a release.
    expect(fake.syncs.map((s) => `${s.dataset}:${s.region}`)).toEqual(["econ_calendar:BR", "macro_series:BR"]);
  });

  it("ECAL US without the FRED route says US release dates are not available yet", async () => {
    const fake = fakeMacroHub(STORE, EVENTS, (region) => (region === "US" ? { error: { kind: "host", detail: { code: "NO_ROUTE" } } } : { state: "fresh" }));
    await mount(ctx(fake.hub, "US"));
    expect(q(".ecal")?.dataset["state"]).toBe("us-blocked");
    expect(q(".ui-empty")?.textContent).toContain(US_NOT_YET_LEAD);
  });

  it("ECAL with no modifier shows BR and US; a US row shows the FRED® notice", async () => {
    const us = ev({ eventId: "fred-50-20261204", region: "us", title: "Employment Situation", precision: "day", scheduledUtc: "2026-12-04T05:00:00Z", localWall: "2026-12-04", tz: "America/New_York", displayState: "due" });
    const fake = fakeMacroHub(STORE, [...EVENTS, us]);
    await mount(ctx(fake.hub, null));
    expect(q(".ecal")?.dataset["regions"]).toBe("BR,US");
    expect(cells("fred-50-20261204").slice(0, 3)).toEqual(["2026-12-04", "TBA", "US"]);
    expect(q('[data-role="fred-notice"]')?.hidden).toBe(false);
  });
});
