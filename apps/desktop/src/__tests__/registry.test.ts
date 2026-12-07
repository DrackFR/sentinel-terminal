import { describe, expect, it } from "vitest";
import { bootstrapRegistry, buildRegistry, pickDataHub, pickWidgets } from "../registry/bootstrap";
import type { DataHubClient, WidgetRegistration } from "../registry/contracts";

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

describe("registry bootstrap", () => {
  it("falls back to the mock DataHubClient and no widgets when ipc/widgets are absent", async () => {
    const reg = bootstrapRegistry();
    expect(reg.usingMockDataHub).toBe(true);
    expect(reg.widgets).toHaveLength(0);
    expect(reg.findWidget("G")).toBeUndefined();
    const batch = await reg.dataHub.queryArrowBatch({ topic: "market:quote:BBG000000000" });
    expect(batch.byteLength).toBe(0);
    let meta = "";
    const unsub = await reg.dataHub.subscribeTopic("market:quote:BBG000000000", (_b, m) => {
      meta = m.code;
    });
    await Promise.resolve();
    expect(meta).toBe("A");
    await unsub();
    await expect(reg.dataHub.executeControlCommand("x", {})).rejects.toThrow();
  });

  it("auto-wires a DataHubClient and widgets from discovered modules (factory, named, default)", () => {
    expect(pickDataHub({ a: { createDataHubClient: () => fakeHub } })).toBe(fakeHub);
    expect(pickDataHub({ a: { dataHubClient: fakeHub } })).toBe(fakeHub);
    expect(pickDataHub({ a: { default: fakeHub } })).toBe(fakeHub);
    expect(pickDataHub({ a: { nothing: 1 } })).toBeUndefined();
    expect(pickWidgets({ a: { widgetRegistrations: [fakeWidget, { bogus: true }] } })).toEqual([fakeWidget]);
    const reg = buildRegistry({ a: { createDataHubClient: () => fakeHub } }, { w: { widgets: [fakeWidget] } });
    expect(reg.usingMockDataHub).toBe(false);
    expect(reg.dataHub).toBe(fakeHub);
    expect(reg.findWidget("gip5")).toBe(fakeWidget);
  });
});
