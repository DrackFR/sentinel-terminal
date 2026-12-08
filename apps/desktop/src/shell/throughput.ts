// Counting DataHubClient decorator for the status bar (SPEC-0020 §4.13). Pass-through: the same
// ArrayBuffer object reaches the widget (no copy), unsubscribe is forwarded and queryArrowBatch /
// executeControlCommand are delegated untouched. The rate is batches delivered per second.
import type { DataHubClient } from "../registry/contracts";

export const RATE_WINDOW_MS = 1000;

export function countingDataHub(
  inner: DataHubClient,
  now: () => number = () => performance.now(),
): { client: DataHubClient; ratePerSecond(): number; dispose(): void } {
  let stamps: number[] = [];
  let disposed = false;
  const prune = (t: number): void => {
    let i = 0;
    while (i < stamps.length && (stamps[i] as number) <= t - RATE_WINDOW_MS) i += 1;
    if (i > 0) stamps = stamps.slice(i);
  };
  const client: DataHubClient = {
    subscribeTopic(topic, onArrowBatch) {
      return inner.subscribeTopic(topic, (buffer, meta) => {
        if (!disposed) {
          const t = now();
          stamps.push(t);
          if (stamps.length > 4096) prune(t);
        }
        onArrowBatch(buffer, meta);
      });
    },
    queryArrowBatch(request) {
      return inner.queryArrowBatch(request);
    },
    executeControlCommand(name, payload) {
      return inner.executeControlCommand(name, payload);
    },
  };
  return {
    client,
    ratePerSecond() {
      prune(now());
      return stamps.length;
    },
    dispose() {
      disposed = true;
      stamps = [];
    },
  };
}
