// @vitest-environment jsdom
// DES EPS and analyst-ratings tables (SPEC-0008 §4.3): a header click in the kit DataTable sorts
// ratings chronologically and never reorders the EPS label rows (Date above EPS).
import { afterEach, describe, expect, it, vi } from "vitest";

import type { DataHubClient, WidgetMountContext } from "../../../registry/contracts";
import type { EpsRow, RatingRow } from "../data/datasets";
import { createEps } from "../des/eps";
import { actionTime, createRatings } from "../des/ratings";

const AS_OF = "2026-12-07T15:45:01Z";

function ctx(): WidgetMountContext {
  const hub: DataHubClient = {
    subscribeTopic: () => Promise.reject(new Error("unused")),
    queryArrowBatch: () => Promise.reject(new Error("unused")),
    executeControlCommand: () => Promise.reject(new Error("unused")),
  };
  return {
    panelId: "p1",
    commandCode: "DES",
    invokedCode: "DES",
    tickerGroup: "None",
    dataHub: hub,
    onFreshnessChange: vi.fn(),
    onNavigateSymbol: vi.fn(),
    canonicalFigi: "FIGTEST00001",
    symbolDisplay: "TEST",
  };
}

const parts: { destroy(): void }[] = [];
afterEach(() => {
  for (const p of parts.splice(0)) p.destroy();
});

function clickHeader(root: HTMLElement, text: string): void {
  const th = [...root.querySelectorAll<HTMLElement>(".ui-table__th")].find((e) => e.textContent === text);
  if (th === undefined) throw new Error(`header ${text} missing`);
  th.click();
}

const cellTexts = (root: HTMLElement, col: number): string[] =>
  [...root.querySelectorAll(".ui-table__row")].map((r) => r.children[col]?.textContent ?? "");

describe("DES ratings Date column sorts on the instant", () => {
  const rating = (ts: string, firm: string): RatingRow => ({
    figi: "F",
    firm,
    analyst: null,
    rating: "Buy",
    targetPrev: 100,
    targetNew: 110,
    currency: "USD",
    actionTsUtc: ts,
    source: "demo",
  });

  it("a Date header click orders across a year boundary chronologically, not by text", () => {
    const r = createRatings(ctx());
    parts.push(r);
    document.body.append(r.card.el);
    r.setRows([rating("2026-01-05T15:00:00Z", "B"), rating("2025-12-30T15:00:00Z", "A"), rating("2026-11-20T15:00:00Z", "C")], "UTC");
    clickHeader(r.card.el, "Date");
    expect(cellTexts(r.card.el, 4)).toEqual(["12/30/25 15:00", "01/05/26 15:00", "11/20/26 15:00"]);
    expect(cellTexts(r.card.el, 0)).toEqual(["A", "B", "C"]);
    clickHeader(r.card.el, "Date");
    expect(cellTexts(r.card.el, 0)).toEqual(["C", "B", "A"]);
    expect(actionTime(rating("bad", "X"))).toBeNull();
    expect(actionTime(rating("2026-01-05T15:00:00Z", "X"))).toBe(Date.UTC(2026, 0, 5, 15));
  });
});

describe("DES EPS label rows keep their order", () => {
  const eps = (period: string, periodEnd: string, reportDate: string | null, epsMean: number | null): EpsRow => ({
    figi: "F",
    period,
    periodEnd,
    reportDate,
    epsMean,
    currency: "USD",
    analysts: 10,
    source: "demo",
    knownAtUtc: AS_OF,
  });

  it("header clicks on any column keep Date above EPS", () => {
    const e = createEps();
    parts.push(e);
    document.body.append(e.card.el);
    e.setRows([eps("2026Q4", "2027-01-31", "2027-02-25", 0.8), eps("FY2027", "2027-01-31", "2027-03-14", 2.9), eps("FY2028", "2028-01-31", null, 3.1)], 1, AS_OF);
    const labels = (): string[] => cellTexts(e.card.el, 0);
    expect(labels()).toEqual(["Date", "EPS"]);
    expect(cellTexts(e.card.el, 1)).toEqual(["Feb 27", "0.80"]);
    expect(cellTexts(e.card.el, 3)).toEqual(["—", "3.10"]);
    for (const header of ["Q4", "Q4", "FY27", "FY28", "", ""]) {
      clickHeader(e.card.el, header);
      expect(labels(), header).toEqual(["Date", "EPS"]);
    }
  });
});
