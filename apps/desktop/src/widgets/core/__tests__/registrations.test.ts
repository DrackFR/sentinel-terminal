// @vitest-environment jsdom
// SPEC-0008 §7 item 1: the pack registrations and the absence of a shared widgets index.
import { describe, expect, it, vi } from "vitest";

vi.mock("lightweight-charts", async () => (await import("./helpers/fake-lwc")).fakeLightweightCharts());

describe("core pack registrations (§4.2)", () => {
  it("exports exactly DES, G, GIP, GIP5, QM and FA, each conforming to WidgetRegistration", async () => {
    const { WIDGET_REGISTRATIONS, PRICED, ANY } = await import("../index");
    expect(WIDGET_REGISTRATIONS.flatMap((r) => [...r.codes])).toEqual(["DES", "G", "GIP", "GIP5", "QM", "FA"]);
    expect(WIDGET_REGISTRATIONS.map((r) => r.title)).toEqual(["Security description", "Chart", "Quote monitor", "Financial statements"]);
    for (const r of WIDGET_REGISTRATIONS) {
      expect(typeof r.mount).toBe("function");
      expect(r.supportedAssetClasses.length).toBeGreaterThan(0);
    }
    expect(WIDGET_REGISTRATIONS[0]?.supportedAssetClasses).toBe(PRICED);
    expect(WIDGET_REGISTRATIONS[1]?.supportedAssetClasses).toBe(ANY);
    expect(WIDGET_REGISTRATIONS[2]?.supportedAssetClasses).toBe(PRICED);
    // Vertical slice 2: FA is an equities-only function.
    expect(WIDGET_REGISTRATIONS[3]?.supportedAssetClasses).toEqual(["EQ"]);
  });

  it("mirrors the catalog's PRICED and ANY sets without importing command-bar", async () => {
    const { PRICED, ANY } = await import("../index");
    expect([...PRICED]).toEqual(["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "CC", "PERP", "OPT"]);
    expect([...ANY]).toEqual(["EQ", "ETF", "IDX", "CUR", "CMD", "FUT", "BND", "CC", "PERP", "OPT", "PM", "MAC"]);
  });

  it("apps/desktop/src/widgets/index.ts does not exist", async () => {
    const fs = await import("node:fs");
    const url = new URL("../../index.ts", import.meta.url);
    expect(fs.existsSync(url)).toBe(false);
  });
});
