import { beforeEach, describe, expect, it } from "vitest";
import { bootstrapRegistry, buildRegistry, pickDataHub, pickWidgets, type ModuleMap } from "../registry/bootstrap";
import type { ArrowQueryRequest, DataHubClient, WidgetRegistration } from "../registry/contracts";
import { clearLogs, recentLogs } from "../telemetry/logger";

const fakeWidget: WidgetRegistration = {
  codes: ["G", "GIP", "GIP5"],
  title: "Chart",
  supportedAssetClasses: ["EQ"],
  mount: () => ({ unmount() {}, setVisible() {} }),
};

const fakeHub: DataHubClient = {
  subscribeTopic: () => Promise.resolve(() => Promise.resolve()),
  queryArrowBatch: () => Promise.resolve(new ArrayBuffer(8)),
  executeControlCommand: <T>() => Promise.resolve(undefined as T),
};

// Module maps mirror the shape of Vite's import.meta.glob(..., { eager: true }) result.
const ipcMap = (ns: unknown): ModuleMap => ({ "../ipc/index.ts": ns });
const widgetsMap = (ns: unknown): ModuleMap => ({ "../widgets/index.ts": ns });
const warnings = () => recentLogs().filter((r) => r.level === "warn").map((r) => r.message);

beforeEach(() => clearLogs());

describe("registry bootstrap (A2 discovery, injectable module maps)", () => {
  it("empty maps -> mock DataHubClient and no widgets, no warnings", async () => {
    const reg = buildRegistry({}, {});
    expect(reg.usingMockDataHub).toBe(true);
    expect(reg.widgets).toHaveLength(0);
    expect(reg.findWidget("G")).toBeUndefined();
    expect(warnings()).toEqual([]);
    const q: ArrowQueryRequest = { kind: "macro_pit", seriesId: "CPI", asOfUtc: "2026-01-01T00:00:00Z", includePreliminary: false };
    expect((await reg.dataHub.queryArrowBatch(q)).byteLength).toBe(0);
    const o: ArrowQueryRequest = { kind: "ohlcv", figi: "BBG000000000", startNs: 0n, endNs: 1n, mode: "Raw", asOfUtc: "2026-01-01T00:00:00Z" };
    expect((await reg.dataHub.queryArrowBatch(o)).byteLength).toBe(0);
    let code = "";
    let ts = "";
    const unsub = await reg.dataHub.subscribeTopic("market:quote:BBG000000000", (_b, m) => {
      code = m.code;
      ts = m.updatedAtUtc;
    });
    await Promise.resolve();
    expect(code).toBe("A");
    expect(Date.parse(ts)).toBeGreaterThan(Date.UTC(2000, 0, 1)); // authoritative, plausible stamp
    await unsub();
    await expect(reg.dataHub.executeControlCommand("x", {})).rejects.toThrow();
  });

  it("stub modules with the correct exports are wired (no telemetry)", () => {
    const reg = buildRegistry(ipcMap({ createDataHubClient: () => fakeHub }), widgetsMap({ WIDGET_REGISTRATIONS: [fakeWidget] }));
    expect(reg.usingMockDataHub).toBe(false);
    expect(reg.dataHub).toBe(fakeHub);
    expect(reg.widgets).toEqual([fakeWidget]);
    expect(warnings()).toEqual([]);
  });

  it("findWidget tries codes in order: invoked alias first, then canonical", () => {
    const reg = buildRegistry({}, widgetsMap({ WIDGET_REGISTRATIONS: [fakeWidget] }));
    expect(reg.findWidget("gip5", "GIP")).toBe(fakeWidget);
    expect(reg.findWidget("NOPE", "GIP")).toBe(fakeWidget);
    expect(reg.findWidget("NOPE", "ALSO")).toBeUndefined();
    const other: WidgetRegistration = { ...fakeWidget, codes: ["GIP5"], title: "Alias-only" };
    expect(buildRegistry({}, widgetsMap({ WIDGET_REGISTRATIONS: [fakeWidget, other] })).findWidget("GIP5", "GIP")).toBe(other);
  });

  it("modules with the wrong export names fall back and report through telemetry", () => {
    const reg = buildRegistry(
      ipcMap({ dataHubClient: fakeHub, default: fakeHub, makeClient: () => fakeHub }),
      widgetsMap({ widgetRegistrations: [fakeWidget], widgets: [fakeWidget], default: [fakeWidget] }),
    );
    expect(reg.usingMockDataHub).toBe(true);
    expect(reg.widgets).toHaveLength(0);
    const w = warnings();
    expect(w.some((m) => m.includes("createDataHubClient export is missing"))).toBe(true);
    expect(w.some((m) => m.includes("WIDGET_REGISTRATIONS export is missing"))).toBe(true);
  });

  it("invalid factory results, throwing factories and invalid registrations are reported", () => {
    expect(pickDataHub(ipcMap({ createDataHubClient: () => ({}) }))).toBeUndefined();
    expect(pickDataHub(ipcMap({ createDataHubClient: () => { throw new Error("boom"); } }))).toBeUndefined();
    expect(pickWidgets(widgetsMap({ WIDGET_REGISTRATIONS: [fakeWidget, { bogus: true }, { codes: [1], mount() {} }] }))).toEqual([fakeWidget]);
    expect(pickWidgets(widgetsMap({ WIDGET_REGISTRATIONS: "nope" }))).toEqual([]);
    expect(warnings().length).toBeGreaterThanOrEqual(4);
  });

  it("the real glob-backed bootstrap works whether or not Wave 3/4 modules exist", () => {
    const reg = bootstrapRegistry();
    expect(typeof reg.dataHub.subscribeTopic).toBe("function");
    expect(Array.isArray(reg.widgets)).toBe(true);
    expect(reg.usingMockDataHub).toBe(!recentLogs().some((r) => r.message === "registry bootstrapped" && r.fields["realDataHub"] === true));
  });
});
