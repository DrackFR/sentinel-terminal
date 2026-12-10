// @vitest-environment jsdom
// MECO / ECO (vertical slice 3, brief §4 PR3 tests): monitor rows from an Arrow fixture, the basis
// glyph, the Rev marker, as-of re-queries (older dates show fewer vintages), the empty state
// before the first capture, the Expectations matrix and trajectory, the US blocked state and the
// FRED footer. The hub is a point-in-time fake that filters `known_at <= asOfUtc` like the commands.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("../../core/__tests__/helpers/fake-lwc")).fakeLightweightCharts());

import { lwc } from "../../core/__tests__/helpers/fake-lwc";
import type { AnalyticsArrowQuery, DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import { FRED_KEY_LEAD } from "../../core/data/host-sync";
import { BEFORE_FIRST_LEAD, US_NOT_YET_LEAD, asOfForDate, mountMeco, type MecoHandle } from "../meco/index";
import { CAPTURE_TIP, FRED_NOTICE, OFFICIAL_TIP, basisOf, focusCell, releasedText, revMarker } from "../model";
import { type StoredVintage, fakeMacroHub } from "./fake-store";

const NOW = "2026-12-09T15:00:00Z";

/** BR store: IPCA (official basis), GDP Q3 revised on 5 Dec (capture basis), Selic (capture), Focus. */
const STORE: StoredVintage[] = [
  { seriesId: "ibge.sidra.1737.63", date: "2026-09-01", knownAt: "2026-10-09T12:00:00Z", value: 0.48, vintageId: "ibge-1737-63-off-202609" },
  { seriesId: "ibge.sidra.1737.63", date: "2026-10-01", knownAt: "2026-11-12T12:00:00Z", value: 0.14, vintageId: "ibge-1737-63-off-202610" },
  { seriesId: "ibge.sidra.5932.6564", date: "2026-04-01", knownAt: "2026-09-02T12:00:00Z", value: 0.4, vintageId: "ibge-5932-6564-off-2026q2" },
  { seriesId: "ibge.sidra.5932.6564", date: "2026-07-01", knownAt: "2026-12-02T12:00:00Z", value: -0.5, vintageId: "ibge-5932-6564-off-2026q3a" },
  { seriesId: "ibge.sidra.5932.6564", date: "2026-07-01", knownAt: "2026-12-05T13:41:00Z", value: -0.4, vintageId: "ibge-5932-6564-cap-2026q3b" },
  { seriesId: "bcb.sgs.432", date: "2026-11-04", knownAt: "2026-11-20T13:41:00Z", value: 14.25, vintageId: "bcb-sgs-432-cap-a" },
  { seriesId: "bcb.sgs.432", date: "2026-11-05", knownAt: "2026-11-20T13:41:00Z", value: 13.75, vintageId: "bcb-sgs-432-cap-b" },
  ...(
    [
      ["2026-10-30", 4.6],
      ["2026-11-06", 4.58],
      ["2026-11-13", 4.55],
      ["2026-11-27", 4.5],
      ["2026-12-04", 4.45],
    ] as const
  ).map(([d, v]) => ({ seriesId: "bcb.focus.anuais.IPCA.2026", date: d, knownAt: `${d}T20:00:00Z`, value: v, vintageId: `bcb-focus-cap-${d}` })),
];

const US_STORE: StoredVintage[] = [
  { seriesId: "fred.UNRATE", date: "2026-10-01", knownAt: "2026-11-07T06:00:00Z", value: 4.4, vintageId: "fred-UNRATE-off-20261107" },
  { seriesId: "fred.UNRATE", date: "2026-11-01", knownAt: "2026-12-06T06:00:00Z", value: 4.5, vintageId: "fred-UNRATE-off-20261206" },
];

let container: HTMLElement;
const handles: MecoHandle[] = [];

function ctx(hub: DataHubClient, over: Partial<WidgetMountContext> = {}): WidgetMountContext {
  return {
    panelId: "p1",
    commandCode: "MECO",
    invokedCode: "ECO",
    tickerGroup: "None",
    dataHub: hub,
    onFreshnessChange: vi.fn(),
    onNavigateSymbol: vi.fn(),
    modifier: "BR",
    ...over,
  };
}

async function mount(c: WidgetMountContext): Promise<MecoHandle> {
  const handle = mountMeco(container, c);
  handles.push(handle);
  await handle.ready;
  await handle.idle();
  return handle;
}

const q = <T extends HTMLElement = HTMLElement>(sel: string): T | null => container.querySelector<T>(sel);
const row = (id: string): HTMLElement => q(`.macro__top [data-key="${id}"]`)!;
const cellTexts = (id: string): string[] => [...row(id).querySelectorAll<HTMLElement>("[role=cell]")].map((c) => c.textContent ?? "");
const commitAsOf = (value: string): void => {
  const input = q<HTMLInputElement>('[data-role="as-of"] input')!;
  input.value = value;
  input.dispatchEvent(new Event("input"));
  input.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter" }));
};

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date(NOW));
  window.history.replaceState(null, "", "/");
  lwc.reset();
  container = document.createElement("div");
  document.body.append(container);
});

afterEach(() => {
  for (const h of handles.splice(0)) h.unmount();
  container.remove();
  vi.useRealTimers();
});

describe("ECO monitor", () => {
  it("renders one row per catalog series from the Arrow monitor read, with actual, prior and Δ", async () => {
    const fake = fakeMacroHub(STORE);
    await mount(ctx(fake.hub));
    expect(q(".meco")?.dataset["state"]).toBe("monitor");
    const ids = [...container.querySelectorAll<HTMLElement>(".macro__top [data-key]")].map((r) => r.dataset["key"]);
    expect(ids).toEqual(["ibge.sidra.1737.63", "ibge.sidra.5932.6564", "bcb.sgs.432"]);
    const ipca = cellTexts("ibge.sidra.1737.63");
    expect(ipca.slice(0, 5)).toEqual(["IPCA m/m", "Oct 2026", "0.14", "0.48", "−0.34"]);
    expect(cellTexts("ibge.sidra.5932.6564").slice(1, 4)).toEqual(["Q3 2026", "−0.40", "0.40"]);
    // Every read carries asOfUtc (D3) and the monitor asks for the region's catalog.
    const monitor = fake.queries.find((r) => r.kind === "analytics" && r.op === "macro.monitor") as AnalyticsArrowQuery;
    expect(monitor.args).toEqual({ region: "BR", focus: false });
    expect(Date.parse(monitor.asOfUtc)).toBe(Date.parse(NOW));
  });

  it("basis glyph: an official release time is solid, a capture time reads ≤ with the first-seen tooltip", async () => {
    expect(basisOf("ibge-1737-63-off-202610")).toBe("official");
    expect(basisOf("bcb-sgs-432-cap-a")).toBe("capture");
    const nowMs = Date.parse(NOW);
    expect(releasedText(Date.parse("2026-11-12T12:00:00Z"), "ibge-1737-63-off-202610", "America/Sao_Paulo", nowMs)).toEqual({ text: "12 Nov 09:00", basis: "official", tip: OFFICIAL_TIP });
    expect(releasedText(Date.parse("2026-12-10T13:41:00Z"), "bcb-sgs-432-cap-a", "America/Sao_Paulo", nowMs)).toEqual({ text: "≤ 10 Dec 10:41", basis: "capture", tip: CAPTURE_TIP });
    const fake = fakeMacroHub(STORE);
    await mount(ctx(fake.hub));
    const ipcaRel = row("ibge.sidra.1737.63").querySelector<HTMLElement>(".macro__rel")!;
    expect(ipcaRel.dataset["basis"]).toBe("official");
    expect(ipcaRel.textContent).toBe("12 Nov 09:00");
    const selicRel = row("bcb.sgs.432").querySelector<HTMLElement>(".macro__rel")!;
    expect(selicRel.dataset["basis"]).toBe("capture");
    expect(selicRel.textContent).toBe("≤ 20 Nov 10:41");
    expect(selicRel.dataset["tip"]).toBe(CAPTURE_TIP);
  });

  it("Rev marker: First print, or Revised ×n from the stored count", async () => {
    expect(revMarker(0)).toBe("First print");
    expect(revMarker(2)).toBe("Revised ×2");
    const fake = fakeMacroHub(STORE);
    await mount(ctx(fake.hub));
    expect(row("ibge.sidra.1737.63").querySelector(".macro__rev")?.textContent).toBe("First print");
    const gdp = row("ibge.sidra.5932.6564").querySelector<HTMLElement>(".macro__rev")!;
    expect(gdp.textContent).toBe("Revised ×1");
    expect(gdp.classList.contains("is-revised")).toBe(true);
    // The Released column keeps the first print's official instant, not the revision's capture.
    expect(row("ibge.sidra.5932.6564").querySelector(".macro__rel")?.textContent).toBe("2 Dec 09:00");
  });

  it("an as-of change re-queries at the new instant, and an older date shows fewer vintages", async () => {
    const fake = fakeMacroHub(STORE);
    const handle = await mount(ctx(fake.hub));
    // Select GDP: its Q3 period has two vintages now.
    row("ibge.sidra.5932.6564").click();
    await handle.idle();
    expect(q(".macro__rev-host")?.dataset["count"]).toBe("2");
    const before = fake.queries.length;
    commitAsOf("2026-12-03");
    await handle.idle();
    const asOf = asOfForDate("2026-12-03", "BR");
    expect(asOf).toBe("2026-12-04T02:59:59.999Z"); // end of 3 Dec in São Paulo (UTC−3)
    const after = fake.queries.slice(before) as AnalyticsArrowQuery[];
    expect(after.length).toBeGreaterThan(0);
    for (const r of after) expect(r.asOfUtc).toBe(asOf);
    // At 3 Dec only the first print of Q3 was known: one vintage, value −0.50, First print.
    expect(cellTexts("ibge.sidra.5932.6564")[2]).toBe("−0.50");
    expect(row("ibge.sidra.5932.6564").querySelector(".macro__rev")?.textContent).toBe("First print");
    row("ibge.sidra.5932.6564").click();
    await handle.idle();
    expect(q(".macro__rev-host")?.dataset["count"]).toBe("1");
    expect(q(".meco")?.dataset["asOf"]).toBe("2026-12-03");
  });

  it("an as-of before the first capture says nothing was known, with the first capture", async () => {
    const fake = fakeMacroHub(STORE);
    const handle = await mount(ctx(fake.hub));
    commitAsOf("2020-01-15");
    await handle.idle();
    expect(q(".meco")?.dataset["state"]).toBe("before-first");
    expect(q(".ui-empty")?.textContent).toContain(BEFORE_FIRST_LEAD);
    // The earliest first print held now: GDP Q2, 2 Sep 09:00 São Paulo.
    expect(q(".ui-empty")?.textContent).toContain("first captured 2 Sep 09:00");
  });
});

describe("ECO BR Expectations", () => {
  it("builds the Focus matrix (latest, four weeks earlier, Δ, survey date) and charts a trajectory", async () => {
    const cell = focusCell("IPCA", 2026, {
      dates: ["2026-10-30", "2026-11-06", "2026-11-13", "2026-11-27", "2026-12-04"].map((d) => Date.parse(`${d}T00:00:00Z`)),
      values: [4.6, 4.58, 4.55, 4.5, 4.45],
      knownAt: [0, 0, 0, 0, 0],
      vintageIds: ["a", "b", "c", "d", "e"],
    });
    expect(cell.latest).toBe(4.45);
    expect(cell.fourWeeksAgo).toBe(4.58);
    expect(cell.delta).toBeCloseTo(-0.13, 10);

    const fake = fakeMacroHub(STORE);
    const handle = await mount(ctx(fake.hub));
    q<HTMLButtonElement>('[data-role="tab"] [data-id="expectations"]')!.click();
    await handle.idle();
    expect(q(".meco")?.dataset["state"]).toBe("expectations");
    // 2 indicators × reference years 2026..2028.
    const keys = [...container.querySelectorAll<HTMLElement>(".macro__top [data-key]")].map((r) => r.dataset["key"]);
    expect(keys).toEqual([
      "bcb.focus.anuais.IPCA.2026",
      "bcb.focus.anuais.IPCA.2027",
      "bcb.focus.anuais.IPCA.2028",
      "bcb.focus.anuais.PIB_Total.2026",
      "bcb.focus.anuais.PIB_Total.2027",
      "bcb.focus.anuais.PIB_Total.2028",
    ]);
    expect(cellTexts("bcb.focus.anuais.IPCA.2026")).toEqual(["2026", "4.45", "4.58", "−0.13", "4 Dec 2026"]);
    expect(cellTexts("bcb.focus.anuais.IPCA.2027").slice(1, 3)).toEqual(["—", "—"]);
    // The selected cell's trajectory: every survey known at as-of, one point each.
    expect(q(".meco")?.dataset["trajectory"]).toBe("5");
    const pts = q(".macro-chart")?.dataset["points"];
    expect(pts).toBe("5");
  });

  it("is BR only: the US region falls back to the monitor", async () => {
    const fake = fakeMacroHub([...STORE, ...US_STORE], [], () => ({ state: "fresh" }));
    const handle = await mount(ctx(fake.hub, { modifier: "US" }));
    q<HTMLButtonElement>('[data-role="tab"] [data-id="expectations"]')!.click();
    await handle.idle();
    expect(q(".meco")?.dataset["tab"]).toBe("monitor");
  });
});

describe("FOCUS (BCB Focus screen)", () => {
  it("opens on BR Expectations even with a US modifier: medians by year and the selected history", async () => {
    const fake = fakeMacroHub(STORE);
    const handle = await mount(ctx(fake.hub, { commandCode: "FOCUS", invokedCode: "FOCUS", modifier: "US" }));
    await handle.idle();
    expect(q(".meco")?.dataset["tab"]).toBe("expectations");
    expect(cellTexts("bcb.focus.anuais.IPCA.2026")).toEqual(["2026", "4.45", "4.58", "−0.13", "4 Dec 2026"]);
    expect(q(".meco")?.dataset["trajectory"]).toBe("5");
  });
});

describe("ECO US and the FRED notice", () => {
  it("a missing FRED key shows Add your FRED key in KEYS", async () => {
    const fake = fakeMacroHub(STORE, [], (region) => (region === "US" ? { error: { kind: "host", detail: { code: "MISSING_CREDENTIAL" } } } : { state: "fresh" }));
    await mount(ctx(fake.hub, { modifier: "US", openFunction: vi.fn() }));
    expect(q(".meco")?.dataset["state"]).toBe("us-blocked");
    expect(q(".ui-empty")?.textContent).toContain(FRED_KEY_LEAD);
    expect(q(".ui-empty")?.textContent).toContain("Open KEYS");
    expect(fake.syncs).toEqual([{ dataset: "macro_series", region: "US", force: false }]);
  });

  it("before the US route exists (NO_ROUTE) it says US macro data is not available yet", async () => {
    const fake = fakeMacroHub(STORE, [], (region) => (region === "US" ? { error: { kind: "host", detail: { code: "NO_ROUTE" } } } : { state: "fresh" }));
    await mount(ctx(fake.hub, { modifier: "US" }));
    expect(q(".ui-empty")?.textContent).toContain(US_NOT_YET_LEAD);
  });

  it("the FRED® notice footer appears only while FRED rows are visible", async () => {
    const fake = fakeMacroHub([...STORE, ...US_STORE]);
    const handle = await mount(ctx(fake.hub));
    const footer = q('[data-role="fred-notice"]')!;
    expect(footer.textContent).toBe(FRED_NOTICE);
    expect(footer.hidden).toBe(true); // BR rows only
    q<HTMLButtonElement>('[data-role="region"] [data-id="US"]')!.click();
    await handle.idle();
    expect(q(".meco")?.dataset["region"]).toBe("US");
    expect(container.querySelectorAll(".macro__top [data-key]").length).toBe(1);
    expect(footer.hidden).toBe(false);
    q<HTMLButtonElement>('[data-role="region"] [data-id="BR"]')!.click();
    await handle.idle();
    expect(footer.hidden).toBe(true);
  });

  it("refresh asks the host with force; the badge is * from the latest known_at", async () => {
    const fake = fakeMacroHub(STORE);
    const c = ctx(fake.hub);
    const handle = await mount(c);
    q<HTMLButtonElement>('[data-role="refresh"]')!.click();
    await handle.idle();
    expect(fake.syncs.map((s) => s.force)).toEqual([false, true]);
    expect(c.onFreshnessChange).toHaveBeenLastCalledWith({ code: "*", sourceProvider: "bcb+ibge", updatedAtUtc: "2026-12-05T13:41:00.000Z" });
  });
});
