// SPEC-0011 Amendment A2 (unit A2-a): Wave 4 pre-flight desktop contract types and
// not-served-yet Arrow query rejections (§4.8.2, §4.8.5, §4.8.7).
import { beforeEach, describe, expect, it, vi } from "vitest";

const core = vi.hoisted(() => ({
  invoke: vi.fn<(cmd: string, args?: unknown) => Promise<unknown>>(),
}));
vi.mock("@tauri-apps/api/core", () => core);

import { queryArrowBatch } from "../ipc/arrow_client";
import type { IpcError } from "../ipc/bindings";
import type {
  AnalyticsArrowQuery,
  ArrowQueryRequest,
  DatasetArrowQuery,
  MacroPitArrowQuery,
  OhlcvArrowQuery,
  OhlcvInterval,
  OpenFunctionTarget,
  QuoteListDocV1,
  SquantOpArrowQuery,
  UserStateStore,
  WidgetMountContext,
} from "../registry/contracts";
import { createMockDataHubClient } from "../registry/mock-datahub";

const SAMPLE_FIGI = "BBG000B9XRY4";
const SAMPLE_AS_OF = "2026-12-07T15:45:01Z";

beforeEach(() => {
  core.invoke.mockReset();
});

describe("SPEC-0011 A2-a contract shapes", () => {
  it("constructs one value of every new and extended contract type with satisfies", () => {
    const intervals = ["1m", "5m", "15m", "30m", "1h", "4h", "1d", "1w", "1mo"] as const satisfies readonly OhlcvInterval[];
    const interval = "1d" satisfies OhlcvInterval;

    const ohlcvNoInterval = {
      kind: "ohlcv",
      figi: SAMPLE_FIGI,
      startNs: 1_767_225_600_000_000_000n,
      endNs: 1_767_312_000_000_000_000n,
      mode: "SplitAdjusted",
      asOfUtc: SAMPLE_AS_OF,
    } satisfies OhlcvArrowQuery;

    const ohlcvWithInterval = {
      kind: "ohlcv",
      figi: SAMPLE_FIGI,
      startNs: 1_767_225_600_000_000_000n,
      endNs: 1_767_312_000_000_000_000n,
      mode: "Raw",
      asOfUtc: SAMPLE_AS_OF,
      interval: "1m",
    } satisfies OhlcvArrowQuery;

    const macroPit = {
      kind: "macro_pit",
      seriesId: "US.CPI.M",
      asOfUtc: SAMPLE_AS_OF,
      includePreliminary: false,
    } satisfies MacroPitArrowQuery;

    const dataset = {
      kind: "dataset",
      dataset: "ref.profile",
      key: SAMPLE_FIGI,
      params: { fields: "all" },
      asOfUtc: SAMPLE_AS_OF,
    } satisfies DatasetArrowQuery;

    const analytics = {
      kind: "analytics",
      op: "xa.ratio.v1",
      args: { yFigi: SAMPLE_FIGI, xFigi: "BBG000BBJQV0", corrWindow: 120 },
      asOfUtc: SAMPLE_AS_OF,
    } satisfies AnalyticsArrowQuery;

    const squantOp = {
      kind: "squant_op",
      op: "port.risk.securities",
      payloadJson: JSON.stringify({ portfolio: "MAIN", asOf: SAMPLE_AS_OF }),
    } satisfies SquantOpArrowQuery;

    const allRequests = [
      ohlcvNoInterval,
      ohlcvWithInterval,
      macroPit,
      dataset,
      analytics,
      squantOp,
    ] satisfies readonly ArrowQueryRequest[];

    const openTarget = {
      figi: SAMPLE_FIGI,
      symbolDisplay: "AAPL",
      modifier: "RISK",
    } satisfies OpenFunctionTarget;

    const store = new Map<string, string>();
    const userState = {
      get: (ns, key) => Promise.resolve(store.get(`${ns}:${key}`)),
      put: (ns, key, json) => {
        store.set(`${ns}:${key}`, json);
        return Promise.resolve();
      },
      delete: (ns, key) => {
        store.delete(`${ns}:${key}`);
        return Promise.resolve();
      },
    } satisfies UserStateStore;

    const dataHub = createMockDataHubClient();

    const minimalCtx = {
      panelId: "p-1",
      commandCode: "DES",
      invokedCode: "DES",
      tickerGroup: "A",
      dataHub,
      onFreshnessChange: () => {},
      onNavigateSymbol: () => {},
    } satisfies WidgetMountContext;

    const fullCtx = {
      ...minimalCtx,
      openFunction: (_code, _target) => {},
      userState,
      resolveIdentity: () => Promise.resolve(undefined),
      openExternalUrl: (_url) => {},
      requestMaximize: () => {},
    } satisfies WidgetMountContext;

    const quoteList = {
      v: 1,
      name: "MAIN",
      items: [{ figi: SAMPLE_FIGI, symbol: "AAPL" }],
      cols: ["symbol", "last", "pct"],
    } satisfies QuoteListDocV1;

    const quoteListDefaultCols = {
      v: 1,
      name: "DEFAULT",
      items: [],
      cols: null,
    } satisfies QuoteListDocV1;

    expect(intervals).toHaveLength(9);
    expect(interval).toBe("1d");
    expect(allRequests).toHaveLength(6);
    expect(openTarget.figi).toBe(SAMPLE_FIGI);
    expect(fullCtx.userState).toBe(userState);
    expect(quoteList.v).toBe(1);
    expect(quoteListDefaultCols.cols).toBeNull();
  });

  it("mock DataHub resolves a 0-byte ArrayBuffer for every ArrowQueryRequest kind", async () => {
    const hub = createMockDataHubClient();
    const requests: readonly ArrowQueryRequest[] = [
      {
        kind: "ohlcv",
        figi: SAMPLE_FIGI,
        startNs: 0n,
        endNs: 1n,
        mode: "Raw",
        asOfUtc: SAMPLE_AS_OF,
        interval: "15m",
      },
      {
        kind: "macro_pit",
        seriesId: "US.CPI.M",
        asOfUtc: SAMPLE_AS_OF,
        includePreliminary: false,
      },
      {
        kind: "dataset",
        dataset: "ref.profile",
        key: SAMPLE_FIGI,
        params: {},
        asOfUtc: SAMPLE_AS_OF,
      },
      {
        kind: "analytics",
        op: "xa.ratio.v1",
        args: {},
        asOfUtc: SAMPLE_AS_OF,
      },
      {
        kind: "squant_op",
        op: "port.risk.securities",
        payloadJson: "{}",
      },
    ];

    for (const req of requests) {
      const buf = await hub.queryArrowBatch(req);
      expect(buf).toBeInstanceOf(ArrayBuffer);
      expect(buf.byteLength).toBe(0);
    }
  });
});

describe("queryArrowBatch A2-a not-served-yet rejections and ohlcv compatibility", () => {
  async function expectNotReady(request: ArrowQueryRequest, expectedComponent: string): Promise<void> {
    const expected: IpcError = {
      kind: "not_ready",
      detail: { component: expectedComponent },
    };
    let caught: unknown;
    try {
      await queryArrowBatch(request);
    } catch (err) {
      caught = err;
    }
    expect(caught).toEqual(expected);
    expect(caught).not.toBeInstanceOf(Error);
    expect(core.invoke).not.toHaveBeenCalled();
  }

  it("rejects dataset requests with IpcError not_ready (fetch_dataset_arrow)", async () => {
    // `ref.profile`, `ref.snapshot` and `fa.statements` are served since vertical slice 2;
    // every other dataset id is still refused locally.
    await expectNotReady(
      {
        kind: "dataset",
        dataset: "est.eps",
        key: SAMPLE_FIGI,
        params: {},
        asOfUtc: SAMPLE_AS_OF,
      },
      "fetch_dataset_arrow",
    );
  });

  it("rejects analytics requests with IpcError not_ready (fetch_analytics_arrow)", async () => {
    await expectNotReady(
      {
        kind: "analytics",
        op: "xa.ratio.v1",
        args: { yFigi: SAMPLE_FIGI },
        asOfUtc: SAMPLE_AS_OF,
      },
      "fetch_analytics_arrow",
    );
  });

  it("rejects squant_op requests with IpcError not_ready (squant_arrow)", async () => {
    await expectNotReady(
      {
        kind: "squant_op",
        op: "port.risk.securities",
        payloadJson: "{}",
      },
      "squant_arrow",
    );
  });

  it.each(["1m", "5m", "15m", "30m", "1h", "4h", "1w", "1mo"] as const satisfies readonly OhlcvInterval[])(
    "rejects ohlcv request with interval %j using IpcError not_ready (fetch_ohlcv_arrow.interval)",
    async (interval) => {
      await expectNotReady(
        {
          kind: "ohlcv",
          figi: SAMPLE_FIGI,
          startNs: 1_767_225_600_000_000_000n,
          endNs: 1_767_312_000_000_000_000n,
          mode: "Raw",
          asOfUtc: SAMPLE_AS_OF,
          interval,
        },
        "fetch_ohlcv_arrow.interval",
      );
    },
  );

  it("forwards ohlcv with interval '1d' to fetch_ohlcv_arrow with exact existing arguments", async () => {
    const payload = new ArrayBuffer(32);
    core.invoke.mockResolvedValue(payload);

    const out = await queryArrowBatch({
      kind: "ohlcv",
      figi: SAMPLE_FIGI,
      startNs: 1_767_225_600_000_000_000n,
      endNs: 1_767_312_000_000_000_000n,
      mode: "SplitAdjusted",
      asOfUtc: SAMPLE_AS_OF,
      interval: "1d",
    });

    expect(out).toBe(payload);
    expect(core.invoke).toHaveBeenCalledTimes(1);
    expect(core.invoke).toHaveBeenCalledWith("fetch_ohlcv_arrow", {
      args: {
        figi: SAMPLE_FIGI,
        startNs: "1767225600000000000",
        endNs: "1767312000000000000",
        mode: "SplitAdjusted",
        asOfUtc: SAMPLE_AS_OF,
      },
    });
  });

  it("forwards ohlcv with no interval to fetch_ohlcv_arrow with exact existing arguments", async () => {
    const payload = new ArrayBuffer(64);
    core.invoke.mockResolvedValue(payload);

    const out = await queryArrowBatch({
      kind: "ohlcv",
      figi: SAMPLE_FIGI,
      startNs: 1_767_225_600_000_000_000n,
      endNs: 1_767_312_000_000_000_000n,
      mode: "Raw",
      asOfUtc: SAMPLE_AS_OF,
    });

    expect(out).toBe(payload);
    expect(core.invoke).toHaveBeenCalledTimes(1);
    expect(core.invoke).toHaveBeenCalledWith("fetch_ohlcv_arrow", {
      args: {
        figi: SAMPLE_FIGI,
        startNs: "1767225600000000000",
        endNs: "1767312000000000000",
        mode: "Raw",
        asOfUtc: SAMPLE_AS_OF,
      },
    });
  });
});
