// Wave-2 mock DataHubClient. Deterministic, offline, no networking. Replaced
// automatically by src/ipc/index.ts (SPEC-0006) once that module exists.
import type { FreshnessMeta } from "../shell/FreshnessBadge";
import type { ArrowQueryRequest, DataHubClient } from "./contracts";

/** Authoritative mock freshness: stamped with the current time so it is plausible. */
export function mockFreshness(code: FreshnessMeta["code"] = "A", nowMs: number = Date.now()): FreshnessMeta {
  return { code, sourceProvider: "mock", updatedAtUtc: new Date(nowMs).toISOString() };
}

export function createMockDataHubClient(): DataHubClient {
  return {
    subscribeTopic(_topic, onArrowBatch) {
      // One microtask later a (mock) batch arrives and carries the authoritative freshness.
      queueMicrotask(() => onArrowBatch(new ArrayBuffer(0), mockFreshness("A")));
      return Promise.resolve(() => Promise.resolve());
    },
    queryArrowBatch(_request: ArrowQueryRequest) {
      return Promise.resolve(new ArrayBuffer(0));
    },
    executeControlCommand<TRes>(name: string, _payload: unknown) {
      return Promise.reject<TRes>(new Error(`mock DataHub: control command ${name} not implemented`));
    },
  };
}
