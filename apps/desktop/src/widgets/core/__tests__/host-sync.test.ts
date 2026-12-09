// SPEC-0006 A4.2 / X-06-A4-3: the daily-history sync trigger shared by G and the DES price card.
import { describe, expect, it } from "vitest";
import type { DataHubClient } from "../../../registry/contracts";
import { MAX_RUNNING_RETRIES, READY_RETRY_MS, READY_WAIT_MS, parseListing, syncDailyBars, syncFailure } from "../data/host-sync";

function hub(answers: unknown[]): { hub: DataHubClient; calls: { name: string; payload: unknown }[] } {
  const calls: { name: string; payload: unknown }[] = [];
  return {
    calls,
    hub: {
      subscribeTopic: () => Promise.reject(new Error("unused")),
      queryArrowBatch: () => Promise.reject(new Error("unused")),
      executeControlCommand: <T>(name: string, payload: unknown): Promise<T> => {
        calls.push({ name, payload });
        const next = answers.shift();
        return next instanceof Error || (typeof next === "object" && next !== null && "kind" in next)
          ? Promise.reject(next)
          : Promise.resolve(next as T);
      },
    },
  };
}

describe("host sync trigger", () => {
  it("parses a qualified listing", () => {
    expect(parseListing("PETR4 B3")).toEqual({ ticker: "PETR4", exchange: "B3" });
    expect(parseListing("aapl us")).toEqual({ ticker: "AAPL", exchange: "US" });
    expect(parseListing("AAPL")).toEqual({ ticker: "AAPL", exchange: null });
    expect(parseListing("")).toBeNull();
  });

  it("completed and fresh reload; the command carries the typed listing", async () => {
    for (const state of ["completed", "fresh"]) {
      const h = hub([{ state }]);
      expect(await syncDailyBars(h.hub, "BBG000000001", "PETR4 B3", () => true)).toEqual({ kind: "reload" });
      expect(h.calls).toEqual([
        {
          name: "request_ohlcv_sync",
          payload: { args: { figi: "BBG000000001", ticker: "PETR4", exchange: "B3", startDate: null, endDate: null, force: false } },
        },
      ]);
    }
  });

  it("running asks again, joining the same job, then gives up", async () => {
    const h = hub([{ state: "running" }, { state: "completed" }]);
    expect(await syncDailyBars(h.hub, "F", "X B3", () => true)).toEqual({ kind: "reload" });
    expect(h.calls.length).toBe(2);
    const always = hub(Array.from({ length: 10 }, () => ({ state: "running" })));
    expect(await syncDailyBars(always.hub, "F", "X B3", () => true)).toEqual({ kind: "none" });
    expect(always.calls.length).toBe(MAX_RUNNING_RETRIES + 1);
  });

  it("an unqualified symbol and host errors become typed empty states", async () => {
    const h = hub([{ kind: "invalid_argument", detail: { field: "exchange", reason: "x" } }]);
    const r = await syncDailyBars(h.hub, "F", "AAPL", () => true);
    expect(r).toMatchObject({ kind: "error", code: "EXCHANGE_REQUIRED" });
    expect(syncFailure({ kind: "vault_locked" })).toMatchObject({ code: "VAULT_LOCKED" });
    expect(syncFailure({ kind: "host", detail: { code: "MISSING_CREDENTIAL" } })).toMatchObject({ lead: "No API key for this market." });
    expect(syncFailure({ kind: "host", detail: { code: "HOST_UNAVAILABLE" } })).toMatchObject({ code: "HOST_UNAVAILABLE" });
  });

  it("stops when the widget is gone", async () => {
    const h = hub([{ state: "completed" }]);
    expect(await syncDailyBars(h.hub, "F", "X B3", () => false)).toEqual({ kind: "none" });
    expect(h.calls.length).toBe(0);
  });
});

describe("host sync trigger at cold start", () => {
  it("asks again while storage or the host is starting, then reloads", async () => {
    const h = hub([
      { kind: "not_ready", detail: { component: "storage" } },
      { kind: "host", detail: { code: "HOST_UNAVAILABLE" } },
      { state: "completed" },
    ]);
    const waits: number[] = [];
    const r = await syncDailyBars(h.hub, "F", "X B3", () => true, { sleep: async (ms) => void waits.push(ms) });
    expect(r).toEqual({ kind: "reload" });
    expect(h.calls.length).toBe(3);
    expect(waits).toEqual([READY_RETRY_MS, READY_RETRY_MS]);
  });

  it("gives up after the bounded wait with the typed state", async () => {
    const h = hub(Array.from({ length: 100 }, () => ({ kind: "host", detail: { code: "HOST_UNAVAILABLE" } })));
    const r = await syncDailyBars(h.hub, "F", "X B3", () => true, { sleep: async () => undefined });
    expect(r).toMatchObject({ kind: "error", code: "HOST_UNAVAILABLE" });
    expect(h.calls.length).toBe(READY_WAIT_MS / READY_RETRY_MS + 1);
  });
});
