// Client selection (SPEC-0016 §4.15): the real SPEC-0015 client only when its module exists and the
// page is not the demo workspace; otherwise the seeded demo client. A failing real client shows an
// error state and is never replaced by demo data.
import { DEMO_SEED, createDemoSquantClient } from "../demo/client";
import type { SquantClient } from "./squant-client";

/** Optional SPEC-0015 M3 module (absent until it merges). */
const ipcSquant: Readonly<Record<string, unknown>> = import.meta.glob("../../../ipc/squant/index.ts", { eager: true });

const DEMO_MARK = Symbol.for("sentinel.squant.demo-client");

export interface PickOptions {
  readonly modules?: Readonly<Record<string, unknown>>;
  readonly search?: string;
}

export interface PickedClient {
  readonly client: SquantClient;
  readonly demo: boolean;
}

let shared: PickedClient | undefined;

function realFactory(modules: Readonly<Record<string, unknown>>): (() => SquantClient) | undefined {
  for (const mod of Object.values(modules)) {
    if (typeof mod === "object" && mod !== null) {
      const f = (mod as Record<string, unknown>)["createSquantClient"];
      if (typeof f === "function") return f as () => SquantClient;
    }
  }
  return undefined;
}

/** Marks a client as the demo client (used by `isDemoClient`). */
export function markDemo(client: SquantClient): SquantClient {
  Object.defineProperty(client, DEMO_MARK, { value: true, enumerable: false });
  return client;
}

export function isDemoClient(client: SquantClient): boolean {
  return (client as unknown as Record<symbol, unknown>)[DEMO_MARK] === true;
}

/** Picks the client for this page. One instance per page so demo state (added projects) is shared by panels. */
export function pickSquantClient(opts: PickOptions = {}): PickedClient {
  const testing = opts.modules !== undefined || opts.search !== undefined;
  if (!testing && shared !== undefined) return shared;
  const modules = opts.modules ?? ipcSquant;
  const search = opts.search ?? (typeof location !== "undefined" ? location.search : "");
  const demoPage = new URLSearchParams(search).get("demo") === "1";
  const factory = realFactory(modules);
  const picked: PickedClient =
    factory !== undefined && !demoPage
      ? { client: factory(), demo: false }
      : { client: markDemo(createDemoSquantClient({ seed: DEMO_SEED })), demo: true };
  if (!testing) shared = picked;
  return picked;
}

/** Tests: forget the page-wide client. */
export function resetPickedClient(): void {
  shared = undefined;
}
