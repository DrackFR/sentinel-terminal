// SPEC-0006 A4.2 / X-06-A4-3: the daily-history sync trigger shared by G and the DES price card.
import { describe, expect, it } from "vitest";
import type { DataHubClient } from "../../../registry/contracts";
import {
  FRED_KEY_LEAD,
  MAX_RUNNING_RETRIES,
  RAW_PRICES_REFUSED_LEAD,
  RAW_PRICES_REFUSED_REST,
  READY_RETRY_MS,
  READY_WAIT_MS,
  parseListing,
  syncDailyBars,
  syncFailure,
  syncFundamentals,
  syncMacro,
} from "../data/host-sync";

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

describe("macro sync trigger (vertical slice 3)", () => {
  it("sends the closed dataset, region and force, and reloads on completed or fresh", async () => {
    for (const state of ["completed", "fresh"]) {
      const h = hub([{ state }]);
      expect(await syncMacro(h.hub, "macro_series", "BR", false, () => true)).toEqual({ kind: "reload" });
      expect(h.calls).toEqual([{ name: "request_macro_sync", payload: { args: { dataset: "macro_series", region: "BR", force: false } } }]);
    }
    const forced = hub([{ state: "completed" }]);
    await syncMacro(forced.hub, "econ_calendar", "BR", true, () => true);
    expect(forced.calls[0]?.payload).toEqual({ args: { dataset: "econ_calendar", region: "BR", force: true } });
  });

  it("running joins the same job; cold start retries; failures map to macro wording", async () => {
    const h = hub([{ state: "running" }, { state: "completed" }]);
    expect(await syncMacro(h.hub, "macro_series", "BR", false, () => true)).toEqual({ kind: "reload" });
    expect(h.calls.length).toBe(2);
    const sleeps: number[] = [];
    const cold = hub([{ kind: "host", detail: { code: "HOST_UNAVAILABLE" } }, { state: "completed" }]);
    const sleep = (ms: number) => {
      sleeps.push(ms);
      return Promise.resolve();
    };
    expect(await syncMacro(cold.hub, "macro_series", "BR", false, () => true, { sleep })).toEqual({ kind: "reload" });
    expect(sleeps).toEqual([READY_RETRY_MS]);
    const us = hub([{ kind: "host", detail: { code: "MISSING_CREDENTIAL" } }]);
    expect(await syncMacro(us.hub, "macro_series", "US", false, () => true)).toMatchObject({
      kind: "error",
      code: "MISSING_CREDENTIAL",
      lead: FRED_KEY_LEAD,
    });
    expect(syncFailure({ kind: "host", detail: { code: "NO_ROUTE" } }, "macro")).toMatchObject({ lead: "No macro source for this region yet." });
    expect(syncFailure({ kind: "host", detail: { code: "UPSTREAM" } }, "macro")).toMatchObject({ lead: "Macro sync failed." });
    expect(syncFailure({ kind: "vault_locked" }, "macro")).toMatchObject({ rest: "Unlock it in KEYS to fetch US macro data." });
    // A closed panel stops asking.
    const gone = hub([{ state: "completed" }]);
    expect(await syncMacro(gone.hub, "macro_series", "BR", false, () => false)).toEqual({ kind: "none" });
    expect(gone.calls.length).toBe(0);
  });
});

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

  it("a rejected SEC contact names the host's reason and points to KEYS, never a raw code", () => {
    const r = syncFailure({ kind: "credential_rejected", detail: { reason: "contact email is a placeholder" } }, "fundamentals");
    expect(r).toEqual({
      kind: "error",
      code: "INVALID_CREDENTIAL",
      lead: "Your SEC contact was rejected: contact email is a placeholder.",
      rest: "Fix it in KEYS.",
    });
    expect(`${r.kind === "error" ? r.lead : ""}`).not.toContain("INVALID_CREDENTIAL");
  });

  it("maps every host code a user can hit to a plain sentence, never the raw code", () => {
    const host = (code: string) => syncFailure({ kind: "host", detail: { code } });
    const cases: [ReturnType<typeof syncFailure>, string, string, string][] = [
      [host("PRODUCER_BASIS"), "PRODUCER_BASIS", RAW_PRICES_REFUSED_LEAD, RAW_PRICES_REFUSED_REST],
      [host("PROVIDER_PLAN_UNSUPPORTED"), "PROVIDER_PLAN_UNSUPPORTED", RAW_PRICES_REFUSED_LEAD, RAW_PRICES_REFUSED_REST],
      [host("MISSING_CREDENTIAL"), "MISSING_CREDENTIAL", "No API key for this market.", "Add one in KEYS."],
      [syncFailure({ kind: "vault_locked" }), "VAULT_LOCKED", "Vault locked.", "Unlock it in KEYS to fetch history."],
      [host("HOST_UNAVAILABLE"), "HOST_UNAVAILABLE", "Data host offline.", "Showing stored bars only."],
      [host("IDENTITY_UNVERIFIED"), "IDENTITY_UNVERIFIED", "Listing not verified.", "The symbol could not be matched to this instrument."],
    ];
    for (const [r, code, lead, rest] of cases) {
      expect(r).toEqual({ kind: "error", code, lead, rest });
      expect(`${lead} ${rest}`).not.toContain(code);
    }
    expect(`${RAW_PRICES_REFUSED_LEAD} ${RAW_PRICES_REFUSED_REST}`).toBe(
      "Your brapi plan does not include unadjusted prices, so Brazilian price history cannot be stored. Use a plan with raw prices.",
    );
  });

  it("stops when the widget is gone", async () => {
    const h = hub([{ state: "completed" }]);
    expect(await syncDailyBars(h.hub, "F", "X B3", () => false)).toEqual({ kind: "none" });
    expect(h.calls.length).toBe(0);
  });
});

describe("fundamentals sync trigger (vertical slice 2)", () => {
  it("sends request_fundamentals_sync with the typed listing and reloads on completed or fresh", async () => {
    for (const state of ["completed", "fresh"]) {
      const h = hub([{ state }]);
      expect(await syncFundamentals(h.hub, "BBG000000001", "AAPL US", () => true)).toEqual({ kind: "reload" });
      expect(h.calls).toEqual([
        { name: "request_fundamentals_sync", payload: { args: { figi: "BBG000000001", ticker: "AAPL", exchange: "US", force: false } } },
      ]);
    }
  });

  it("maps a missing SEC contact to the KEYS hint, and keeps the shared mapping otherwise", async () => {
    const h = hub([{ kind: "host", detail: { code: "MISSING_CREDENTIAL" } }]);
    expect(await syncFundamentals(h.hub, "F", "AAPL US", () => true)).toMatchObject({
      kind: "error",
      code: "MISSING_CREDENTIAL",
      lead: "Add your SEC contact in KEYS.",
    });
    expect(syncFailure({ kind: "host", detail: { code: "NO_ROUTE" } }, "fundamentals")).toMatchObject({ rest: "Filings are not available here yet." });
    expect(syncFailure({ kind: "host", detail: { code: "IDENTITY_MISMATCH" } }, "fundamentals")).toMatchObject({ lead: "Listing not verified." });
    expect(syncFailure({ kind: "host", detail: { code: "PRODUCER_PARSE" } }, "fundamentals")).toMatchObject({ lead: "Fundamentals sync failed." });
    // Bars keep their own wording.
    expect(syncFailure({ kind: "host", detail: { code: "MISSING_CREDENTIAL" } })).toMatchObject({ lead: "No API key for this market." });
  });

  it("retries a cold start like the bars sync", async () => {
    const h = hub([{ kind: "not_ready", detail: { component: "storage" } }, { state: "completed" }]);
    const r = await syncFundamentals(h.hub, "F", "AAPL US", () => true, { sleep: async () => undefined });
    expect(r).toEqual({ kind: "reload" });
    expect(h.calls.length).toBe(2);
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
