// Test doubles for the QM widget (SPEC-0008 §4.5, SPEC-0020 A6). jsdom has no Perspective: the shared
// engine module is mocked with `fakePerspectiveModule()` (optionally exporting the M2.1 helper
// `restorePerspectiveViewer`, optionally giving leases an A6.4 `lost`), and a fake
// <perspective-viewer> custom element records load / restore / flush / resize / getView / delete.
import { vi } from "vitest";
import type { DataHubClient, UserStateStore, WidgetMountContext } from "../../../../registry/contracts";
import type { FreshnessMeta } from "../../data/types";

export interface FakeViewRecord {
  readonly config: Record<string, unknown> | undefined;
  deleted: boolean;
}

export class FakeView {
  deleted = false;
  constructor(
    private readonly table: FakeTable,
    readonly config: Record<string, unknown> | undefined,
  ) {}
  /** Rows in list order: Symbol = the display label the QM `Symbol` expression yields. */
  private ordered(): { figi: string; symbol: string }[] {
    return [...this.table.rows.values()]
      .sort((a, b) => Number(a["list_index"] ?? 0) - Number(b["list_index"] ?? 0))
      .map((r) => ({ figi: String(r["figi"]), symbol: String(r["symbol"] ?? r["figi"]) }));
  }
  to_csv = vi.fn(async (): Promise<string> => {
    const rows = this.ordered();
    return ["figi,symbol", ...rows.map((r) => `${r.figi},${r.symbol}`)].join("\n");
  });
  to_columns = vi.fn(async (w?: { start_row?: number; end_row?: number }): Promise<object> => {
    const rows = this.ordered().slice(w?.start_row ?? 0, w?.end_row);
    return { Symbol: rows.map((r) => r.symbol) };
  });
  num_rows = vi.fn(async (): Promise<number> => this.table.rows.size);
  delete = vi.fn(async (): Promise<void> => {
    this.deleted = true;
  });
}

export class FakeTable {
  readonly rows = new Map<string, Record<string, unknown>>();
  readonly views: FakeView[] = [];
  deleted = false;
  constructor(
    readonly name: string,
    readonly options: { index: string; name: string },
    readonly initial: ArrayBuffer,
  ) {}
  update = vi.fn(async (data: ArrayBuffer | Record<string, unknown[]>): Promise<void> => {
    if (data instanceof ArrayBuffer) return;
    const figis = data["figi"] ?? [];
    figis.forEach((f, i) => {
      const key = String(f);
      const row = this.rows.get(key) ?? { figi: key };
      for (const [k, col] of Object.entries(data)) row[k] = col[i];
      this.rows.set(key, row);
    });
  });
  remove = vi.fn(async (keys: unknown[]): Promise<void> => {
    for (const k of keys) this.rows.delete(String(k));
  });
  view = vi.fn(async (config?: Record<string, unknown>): Promise<FakeView> => {
    const v = new FakeView(this, config);
    this.views.push(v);
    return v;
  });
  size = vi.fn(async (): Promise<number> => this.rows.size);
  schema = vi.fn(async (): Promise<Record<string, string>> => ({}));
  delete = vi.fn(async (): Promise<void> => {
    this.deleted = true;
  });
}

export class FakeClient {
  readonly tables: FakeTable[] = [];
  table = vi.fn(async (data: ArrayBuffer, options: { index: string; name: string }): Promise<FakeTable> => {
    const t = new FakeTable(options.name, options, data);
    this.tables.push(t);
    return t;
  });
}

/** Every fake viewer created, in order. */
export const viewers: FakeViewer[] = [];

/** One call of the engine's A6.1 helper (`restorePerspectiveViewer`) when the fake engine exports it. */
export interface HelperCall {
  readonly viewer: FakeViewer;
  readonly lease: unknown;
  readonly config: Record<string, unknown>;
}

/**
 * <perspective-viewer> stand-in. `calls` records the lifecycle order (load, restore, flush, resize);
 * `connectedAtRestore` records `isConnected` at each restore. A restore (direct or through the
 * helper) emits "perspective-config-update" like 5.12.0 does, so the pack must ignore its own
 * sort. `plugin.draw` and `getPlugin` exist only to prove the pack never calls them.
 */
/** HTMLElement under jsdom; a placeholder base under the node environment (the class is then never built). */
const ElementBase: typeof HTMLElement = (globalThis as { HTMLElement?: typeof HTMLElement }).HTMLElement ?? (class {} as unknown as typeof HTMLElement);

export class FakeViewer extends ElementBase {
  client: FakeClient | undefined;
  readonly restores: Record<string, unknown>[] = [];
  readonly calls: string[] = [];
  readonly connectedAtRestore: boolean[] = [];
  readonly plugin = { draw: vi.fn(async (_view: unknown): Promise<void> => undefined) };
  deleted = 0;
  view: FakeView | undefined;
  constructor() {
    super();
    viewers.push(this);
  }
  load = vi.fn(async (client: unknown): Promise<void> => {
    this.calls.push("load");
    this.client = client as FakeClient;
  });
  restore = vi.fn(async (config: Record<string, unknown>): Promise<void> => {
    this.calls.push("restore");
    this.applyConfig(config);
  });
  flush = vi.fn(async (): Promise<void> => {
    this.calls.push("flush");
  });
  resize = vi.fn(async (): Promise<void> => {
    this.calls.push("resize");
  });
  getView = vi.fn(async (): Promise<FakeView> => {
    if (this.view !== undefined) return this.view;
    const name = this.restores[this.restores.length - 1]?.["table"];
    const table = this.client?.tables.find((t) => t.name === name);
    if (table === undefined) throw new Error("no table");
    this.view = new FakeView(table, this.restores[this.restores.length - 1]);
    return this.view;
  });
  getPlugin = vi.fn((): unknown => this.plugin);
  delete = vi.fn((): Promise<void> => {
    this.deleted += 1;
    return engine.deleteHangs ? new Promise<void>(() => undefined) : Promise.resolve();
  });
  /** What a restore does to the fake's state (shared by the viewer and the fake helper). */
  applyConfig(config: Record<string, unknown>): void {
    this.connectedAtRestore.push(this.isConnected);
    this.restores.push(config);
    this.view = undefined;
    this.emitConfig(config["sort"]);
  }
  /** Dispatches "perspective-config-update" whose getConfig() reports `sort` (as a Datagrid header click does). */
  emitConfig(sort: unknown): void {
    this.dispatchEvent(new CustomEvent("perspective-config-update", { detail: { getConfig: () => ({ sort }) } }));
  }
  lastConfig(): Record<string, unknown> {
    const c = this.restores[this.restores.length - 1];
    if (c === undefined) throw new Error("no restore yet");
    return c;
  }
}

export function defineFakeViewer(): void {
  if (customElements.get("perspective-viewer") === undefined) customElements.define("perspective-viewer", FakeViewer);
}

/** Shared state of the mocked engine module. */
export const engine = {
  fail: false,
  acquired: 0,
  released: 0,
  clients: [] as FakeClient[],
  /** true: the module exports `restorePerspectiveViewer` (SPEC-0020 M2.1); false: pre-M2.1 engine. */
  exportRestore: false,
  helperCalls: [] as HelperCall[],
  /** true: each lease carries an A6.4 `lost` promise (rejected through `lose()`). */
  withLost: false,
  lostRejects: [] as ((err: Error) => void)[],
  /** true: viewer.delete() never settles (a call on a lost client can hang). */
  deleteHangs: false,
  reset(): void {
    this.fail = false;
    this.acquired = 0;
    this.released = 0;
    this.clients = [];
    this.exportRestore = false;
    this.helperCalls = [];
    this.withLost = false;
    this.lostRejects = [];
    this.deleteHangs = false;
    viewers.length = 0;
  },
  /** Rejects every held lease's `lost` with the engine's fixed A6.4 error. */
  lose(): void {
    const err = new Error("perspective engine stopped");
    for (const r of this.lostRejects.splice(0)) r(err);
  },
};

/** The M2.1 helper as the fake engine exports it: records the call and restores without the viewer's own load/restore. */
async function fakeRestoreHelper(viewer: FakeViewer, lease: { client: unknown }, config: Record<string, unknown>): Promise<void> {
  engine.helperCalls.push({ viewer, lease, config });
  if (!viewer.isConnected) throw new Error("perspective viewer is not mounted");
  viewer.client = lease.client as FakeClient;
  viewer.applyConfig(config);
}

/** Factory for `vi.mock("../../../ui/engines/perspective", ...)`. */
export function fakePerspectiveModule(): Record<string, unknown> {
  return {
    PERSPECTIVE_THEME: {},
    perspectiveWorkerCount: () => 0,
    // A getter: vitest's mock proxy reads it on each access, so tests switch it with engine.exportRestore.
    get restorePerspectiveViewer(): unknown {
      return engine.exportRestore ? fakeRestoreHelper : undefined;
    },
    acquirePerspective: vi.fn(async () => {
      engine.acquired += 1;
      if (engine.fail) throw new Error("perspective engine failed to start");
      const client = new FakeClient();
      engine.clients.push(client);
      let released = false;
      const lease: { client: FakeClient; release(): void; lost?: Promise<never> } = {
        client,
        release() {
          if (released) return;
          released = true;
          engine.released += 1;
        },
      };
      if (engine.withLost) {
        // No engine-side catch here: the test proves the pack attaches its own handler at once.
        lease.lost = new Promise<never>((_, reject) => {
          engine.lostRejects.push(reject);
        });
      }
      return lease;
    }),
  };
}

export interface FakeHub extends DataHubClient {
  readonly topics: string[];
  readonly active: Map<string, (buffer: ArrayBuffer, meta: FreshnessMeta) => void>;
  readonly queries: unknown[];
  emit(topic: string, buffer: ArrayBuffer, meta?: Partial<FreshnessMeta>): void;
}

/** A "real" hub: serves datasets through `serve`, delivers frames only when the test emits them. */
export function createFakeHub(serve: (request: unknown) => Promise<ArrayBuffer>): FakeHub {
  const active = new Map<string, (buffer: ArrayBuffer, meta: FreshnessMeta) => void>();
  const topics: string[] = [];
  const queries: unknown[] = [];
  return {
    topics,
    active,
    queries,
    subscribeTopic(topic, cb) {
      topics.push(topic);
      active.set(topic, cb);
      return Promise.resolve(async () => {
        active.delete(topic);
      });
    },
    queryArrowBatch(request) {
      queries.push(request);
      return serve(request);
    },
    executeControlCommand<T>(): Promise<T> {
      return Promise.reject(new Error("not supported"));
    },
    emit(topic, buffer, meta) {
      active.get(topic)?.(buffer, { code: "A", sourceProvider: "test", updatedAtUtc: new Date().toISOString(), ...meta });
    },
  };
}

/** The SPEC-0006 mock hub shape: 0-byte query results and "mock" frames (the DEMO adapter serves). */
export function createMockHub(): FakeHub {
  const hub = createFakeHub(() => Promise.resolve(new ArrayBuffer(0)));
  const base = hub.subscribeTopic.bind(hub);
  hub.subscribeTopic = async (topic, cb) => {
    const unsub = await base(topic, cb);
    queueMicrotask(() => cb(new ArrayBuffer(0), { code: "A", sourceProvider: "mock", updatedAtUtc: new Date().toISOString() }));
    return unsub;
  };
  return hub;
}

export function makeCtx(hub: DataHubClient, extra: Partial<WidgetMountContext> & { userState?: UserStateStore } = {}): WidgetMountContext {
  return {
    panelId: "qm-1",
    commandCode: "QM",
    invokedCode: "QM",
    tickerGroup: "A",
    dataHub: hub,
    onFreshnessChange: vi.fn(),
    onNavigateSymbol: vi.fn(),
    ...extra,
  };
}

/** Lets pending promise chains (the widget's async start) settle. */
export async function settle(rounds = 200): Promise<void> {
  for (let i = 0; i < rounds; i++) await Promise.resolve();
}
