// @vitest-environment jsdom
// SPEC-0020 §4.13 status bar and the counting DataHub decorator.
import { afterEach, describe, expect, it } from "vitest";
import { buildRegistry } from "../registry/bootstrap";
import type { DataHubClient } from "../registry/contracts";
import type { FreshnessMeta } from "../shell/FreshnessBadge";
import { DEMO_METRICS } from "../shell/demo/demo-workspace";
import { CHART_CREDIT_NOTICE, CHART_CREDIT_TEXT, readHeapMb } from "../shell/StatusBar";
import { countingDataHub } from "../shell/throughput";
import { clearLogs, getLogger } from "../telemetry/logger";
import { type Harness, makeShell } from "./ui-helpers";

const META: FreshnessMeta = { code: "A", sourceProvider: "stub", updatedAtUtc: "2026-12-07T15:45:00Z" };

interface StubHub {
  hub: DataHubClient;
  emit(buf: ArrayBuffer): void;
  unsubscribed: number;
  queries: unknown[];
  controls: unknown[];
}

function stubHub(): StubHub {
  const listeners: ((b: ArrayBuffer, m: FreshnessMeta) => void)[] = [];
  const s: StubHub = {
    unsubscribed: 0,
    queries: [],
    controls: [],
    emit(buf) {
      for (const l of listeners) l(buf, META);
    },
    hub: {
      subscribeTopic(_topic, cb) {
        listeners.push(cb);
        return Promise.resolve(() => {
          s.unsubscribed += 1;
          return Promise.resolve();
        });
      },
      queryArrowBatch(req) {
        s.queries.push(req);
        return Promise.resolve(new ArrayBuffer(4));
      },
      executeControlCommand<T>(name: string, payload: unknown) {
        s.controls.push([name, payload]);
        return Promise.resolve("ok" as T);
      },
    },
  };
  return s;
}

let h: Harness | undefined;
afterEach(() => {
  h?.destroy();
  h = undefined;
  clearLogs();
});

const segs = (x: Harness): string[] => [...x.root.querySelectorAll(".statusbar .seg-i")].map((e) => e.textContent ?? "");

describe("countingDataHub", () => {
  it("hands the same ArrayBuffer to the widget, forwards unsubscribe and delegates the rest", async () => {
    const s = stubHub();
    let t = 0;
    const c = countingDataHub(s.hub, () => t);
    const got: ArrayBuffer[] = [];
    const unsub = await c.client.subscribeTopic("market:quote:X", (b) => got.push(b));
    const buf = new ArrayBuffer(16);
    s.emit(buf);
    expect(got[0]).toBe(buf);
    await unsub();
    expect(s.unsubscribed).toBe(1);
    await c.client.queryArrowBatch({ topic: "q" } as never);
    expect(s.queries).toEqual([{ topic: "q" }]);
    expect(await c.client.executeControlCommand("ping", { a: 1 })).toBe("ok");
    expect(s.controls).toEqual([["ping", { a: 1 }]]);
    // 30 batches within one second read 30; they age out after the window.
    for (let i = 0; i < 29; i += 1) {
      t = 10 + i * 30;
      s.emit(buf);
    }
    t = 990;
    expect(c.ratePerSecond()).toBe(30);
    t = 2_500;
    expect(c.ratePerSecond()).toBe(0);
    c.dispose();
  });
});

describe("status bar", () => {
  it("shows panels, layout, DataHub upd/s, Mem and No errors, then the last warning", async () => {
    const s = stubHub();
    const received: ArrayBuffer[] = [];
    h = makeShell("16:9", {
      registry: buildRegistry(
        { "../ipc/index.ts": { createDataHubClient: () => s.hub } },
        {
          w: {
            WIDGET_REGISTRATIONS: [
              {
                codes: ["DES"],
                title: "Probe",
                supportedAssetClasses: ["EQ"],
                mount(c: HTMLElement, ctx: { dataHub: DataHubClient }) {
                  c.textContent = "probe";
                  void ctx.dataHub.subscribeTopic("market:quote:probe", (b) => received.push(b));
                  return { unmount() {}, setVisible() {} };
                },
              },
            ],
          },
        },
      ),
    });
    h.open("AAPL DES");
    await Promise.resolve();
    const buf = new ArrayBuffer(8);
    for (let i = 0; i < 30; i += 1) s.emit(buf);
    expect(received[29]).toBe(buf);
    h.shell.tick();
    const t = segs(h);
    expect(t[0]).toBe("1 panels");
    expect(t[1]).toBe(`Layout ${h.shell.layout.preset.label}`);
    expect(t[2]).toBe("DataHub 30 upd/s");
    expect(t[3]).toMatch(/^Mem (\d[\d,]* MB|—)$/);
    expect(h.root.querySelector(".statusbar .err")?.textContent).toBe("No errors");
    getLogger("probe").warn("synthetic warning");
    h.shell.tick();
    expect(h.root.querySelector(".statusbar .err")?.textContent).toBe("synthetic warning");
  });

  it("carries the TradingView chart credit between the spacer and the issue slot (SPEC-0020 A7)", () => {
    h = makeShell("16:9", { demo: { screen: "01", frozenWallClockUtc: "2026-12-07T15:45:01Z" } });
    h.shell.tick();
    const bar = h.root.querySelector(".statusbar");
    const credit = bar?.querySelector(".statusbar__credit");
    expect(credit?.textContent).toBe(CHART_CREDIT_TEXT);
    expect(credit?.textContent).toContain("TradingView Lightweight Charts");
    expect(credit?.textContent).toContain("2025 TradingView, Inc.");
    expect(credit?.textContent).toContain("tradingview.com");
    expect(credit?.getAttribute("title")).toBe(CHART_CREDIT_NOTICE);
    expect(credit?.getAttribute("title")).toContain("Copyright (c) 2025 TradingView, Inc.");
    // Exactly one credit, after the spacer and before the issue button, and not counted as a metric segment.
    expect(bar?.querySelectorAll(".statusbar__credit")).toHaveLength(1);
    expect(credit?.previousElementSibling?.classList.contains("sp")).toBe(true);
    expect(credit?.nextElementSibling?.classList.contains("err")).toBe(true);
    expect(credit?.classList.contains("seg-i")).toBe(false);
  });

  it("Mem reads performance.memory through a typed guard", () => {
    expect(readHeapMb({ memory: { usedJSHeapSize: 64 * 1024 * 1024 } })).toBe(64);
    expect(readHeapMb({})).toBeUndefined();
    expect(readHeapMb(undefined)).toBeUndefined();
  });

  it("demo mode shows the fixed constants", () => {
    h = makeShell("16:9", { demo: { screen: "01", frozenWallClockUtc: "2026-12-07T15:45:01Z" } });
    h.shell.tick();
    const t = segs(h);
    expect(t[2]).toBe(`DataHub ${DEMO_METRICS["01"].rate.toLocaleString("en-US")} upd/s`);
    expect(t[3]).toBe(`Mem ${DEMO_METRICS["01"].memMb} MB`);
    expect(h.root.querySelector(".statusbar .err")?.textContent).toBe("No errors");
  });
});
