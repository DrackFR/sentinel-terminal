// Wave-2 mock DataHubClient. Deterministic, offline, no networking. Replaced
// automatically by src/ipc/index.ts (SPEC-0006) once that module exists.
import type { FreshnessMeta } from "../shell/FreshnessBadge";
import type { ArrowQueryRequest, DataHubClient } from "./contracts";

export function mockFreshness(code: FreshnessMeta["code"] = "A"): FreshnessMeta {
  return { code, sourceProvider: "mock", updatedAtUtc: new Date(0).toISOString() };
}

export function createMockDataHubClient(): DataHubClient {
  return {
    subscribeTopic(_topic, onArrowBatch) {
      // Single synchronous-ish tick so placeholder panels show a live badge.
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
