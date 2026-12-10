// @vitest-environment jsdom
// SPEC-0020 §4.15 / §7 (M2, M2.1): the shared Perspective engine. Every Perspective module, the worker and the
// viewer are stubbed; the startup order, the single worker, ref-counted idle termination, the bounded start, the
// sticky failure, worker-loss detection (A6.4), the viewer helper (A6.1) and the grid sheet (A6.2) are asserted
// against those stubs with fake timers.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Mode = "answer" | "error" | "silent";

interface FakeClient {
  readonly id: number;
  readonly terminate: ReturnType<typeof vi.fn>;
  readonly get_hosted_table_names: ReturnType<typeof vi.fn>;
}

const h = vi.hoisted(() => {
  const state = {
    order: [] as string[],
    mode: "answer" as "answer" | "error" | "silent",
    workers: [] as unknown[],
    workerArgs: [] as unknown[],
    clients: [] as { id: number; terminate: (...a: unknown[]) => unknown; get_hosted_table_names: (...a: unknown[]) => unknown }[],
    initClientArgs: [] as unknown[][],
    initServerArgs: [] as unknown[][],
    answer: [] as (() => void)[],
  };
  const reset = (): void => {
    state.order = [];
    state.mode = "answer";
    state.workers = [];
    state.workerArgs = [];
    state.clients = [];
    state.initClientArgs = [];
    state.initServerArgs = [];
    state.answer = [];
  };
  return { state, reset };
});

const VIEWER_URL = "/assets/perspective-viewer-test.wasm";
const SERVER_URL = "/assets/perspective-server-test.wasm";
const WORKER_URL = "/assets/perspective-server.worker-test.js";

vi.mock("@perspective-dev/viewer/dist/wasm/perspective-viewer.wasm?url", () => ({ default: VIEWER_URL }));
vi.mock("@perspective-dev/server/dist/wasm/perspective-server.wasm?url", () => ({ default: SERVER_URL }));
vi.mock("@perspective-dev/client/dist/cdn/perspective-server.worker.js?worker", () => ({
  // What Vite emits for `?worker`: a constructor over a same-origin chunk URL.
  default: function PerspectiveServerWorker(): unknown {
    const w = new (globalThis as unknown as { Worker: new (url: string) => unknown }).Worker(WORKER_URL);
    (w as { viaWorkerImport?: boolean }).viaWorkerImport = true; // built by the ?worker constructor, not new Worker()
    return w;
  },
}));
// The four Perspective modules are re-mocked before every test (vi.doMock after vi.resetModules), so each
// factory runs on the engine's own dynamic import() and records the import order.
function mockClient(): Record<string, unknown> {
  h.state.order.push("import:client");
  const worker = vi.fn(async (wp: Promise<unknown>) => {
    const w = (await wp) as EventTarget;
    h.state.workerArgs.push(w);
    return new Promise((resolve) => {
      const answer = (): void => {
        const client = {
          id: h.state.clients.length + 1,
          terminate: vi.fn(() => Promise.resolve()),
          // A6.4 liveness probe: answers by default.
          get_hosted_table_names: vi.fn(() => Promise.resolve([] as string[])),
        };
        h.state.clients.push(client);
        resolve(client);
      };
      h.state.answer.push(answer);
      if (h.state.mode === "answer") queueMicrotask(answer);
      if (h.state.mode === "error") queueMicrotask(() => w.dispatchEvent(new Event("error")));
    });
  });
  const init_server = vi.fn((...args: unknown[]) => {
    h.state.order.push("init_server");
    h.state.initServerArgs.push(args);
  });
  return { worker, init_server };
}
function mockViewer(): Record<string, unknown> {
  h.state.order.push("import:viewer");
  const init_client = vi.fn(async (...args: unknown[]) => {
    h.state.order.push("init_client");
    h.state.initClientArgs.push(args);
  });
  return { init_client };
}
function mockDatagrid(): Record<string, unknown> {
  h.state.order.push("import:viewer-datagrid");
  return {};
}
function mockViewerGlue(): Record<string, unknown> {
  h.state.order.push("import:viewer-glue");
  return { default: () => undefined, GLUE_MARKER: true };
}

class FakeWorker extends EventTarget {
  readonly terminate = vi.fn();
  constructor(readonly url: string) {
    super();
    h.state.workers.push(this);
  }
}

type Engine = typeof import("../ui/engines/perspective");

async function loadEngine(mode: Mode = "answer"): Promise<Engine> {
  h.state.mode = mode;
  return import("../ui/engines/perspective");
}

const fetchSpy = vi.fn((url: string) => Promise.resolve({ url } as unknown as Response));

beforeEach(() => {
  vi.resetModules();
  h.reset();
  vi.doMock("@perspective-dev/client", mockClient);
  vi.doMock("@perspective-dev/viewer", mockViewer);
  vi.doMock("@perspective-dev/viewer-datagrid", mockDatagrid);
  vi.doMock("@perspective-dev/viewer/dist/wasm/perspective-viewer.js", mockViewerGlue);
  fetchSpy.mockClear();
  // A regular function (not an arrow) so `new Worker(url)` constructs through the spy.
  vi.stubGlobal("Worker", vi.fn(function (url: string) {
    return new FakeWorker(url);
  }));
  vi.stubGlobal("fetch", fetchSpy);
  vi.useFakeTimers();
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
});

const START_FAILED = "perspective engine failed to start";
const worker = (i: number): FakeWorker => h.state.workers[i] as FakeWorker;
const client = (i: number): FakeClient => h.state.clients[i] as unknown as FakeClient;

describe("shared Perspective engine (SPEC-0020 §4.15)", () => {
  it("two concurrent acquires start exactly one worker and share one client", async () => {
    const engine = await loadEngine();
    expect(engine.perspectiveWorkerCount()).toBe(0);
    const [a, b] = await Promise.all([engine.acquirePerspective(), engine.acquirePerspective()]);
    expect(h.state.workers).toHaveLength(1);
    expect(engine.perspectiveWorkerCount()).toBe(1);
    expect(a.client).toBe(b.client);
    expect(a.client).toBe(client(0));
  });

  it("releasing both terminates the worker 30 s after the last release; release is idempotent", async () => {
    const engine = await loadEngine();
    const [a, b] = await Promise.all([engine.acquirePerspective(), engine.acquirePerspective()]);
    a.release();
    a.release(); // idempotent: must not count as b's release
    await vi.advanceTimersByTimeAsync(60_000);
    expect(client(0).terminate).not.toHaveBeenCalled();
    b.release();
    await vi.advanceTimersByTimeAsync(29_999);
    expect(client(0).terminate).not.toHaveBeenCalled();
    expect(engine.perspectiveWorkerCount()).toBe(1);
    await vi.advanceTimersByTimeAsync(1);
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
    expect(engine.perspectiveWorkerCount()).toBe(0);
  });

  it("an acquire inside the idle window keeps the worker; one after termination starts a new one", async () => {
    const engine = await loadEngine();
    (await engine.acquirePerspective()).release();
    await vi.advanceTimersByTimeAsync(20_000);
    const again = await engine.acquirePerspective();
    expect(again.client).toBe(client(0));
    await vi.advanceTimersByTimeAsync(60_000);
    expect(client(0).terminate).not.toHaveBeenCalled();
    again.release();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
    const fresh = await engine.acquirePerspective();
    expect(h.state.workers).toHaveLength(2);
    expect(fresh.client).toBe(client(1));
    expect(engine.perspectiveWorkerCount()).toBe(1);
    // The registry keeps both registrations across worker restarts.
    expect(h.state.initClientArgs).toHaveLength(1);
    expect(h.state.initServerArgs).toHaveLength(1);
  });

  it("imports the four Perspective modules before init_client, then registers each binary exactly once", async () => {
    const engine = await loadEngine();
    await Promise.all([engine.acquirePerspective(), engine.acquirePerspective()]);
    const at = (name: string): number => h.state.order.indexOf(name);
    for (const mod of ["import:client", "import:viewer", "import:viewer-datagrid", "import:viewer-glue"]) {
      expect(at(mod), mod).toBeGreaterThanOrEqual(0);
      expect(at(mod), mod).toBeLessThan(at("init_client"));
    }
    expect(at("init_client")).toBeLessThan(at("init_server"));
    expect(h.state.order.filter((s) => s === "init_client")).toHaveLength(1);
    expect(h.state.order.filter((s) => s === "init_server")).toHaveLength(1);

    const [registration, glue] = h.state.initClientArgs[0] ?? [];
    expect(Object.keys(registration as object)).toEqual(["viewer"]);
    expect((glue as { GLUE_MARKER?: boolean }).GLUE_MARKER).toBe(true);
    expect(await (registration as { viewer: Promise<{ url: string }> }).viewer).toEqual({ url: VIEWER_URL });
    expect(h.state.initServerArgs[0]).toHaveLength(1); // wasm32 only, no options, no Memory64 registration
    expect(await (h.state.initServerArgs[0]?.[0] as Promise<{ url: string }>)).toEqual({ url: SERVER_URL });
    expect(fetchSpy.mock.calls.map((c) => c[0])).toEqual([VIEWER_URL, SERVER_URL]);
  });

  // Stub-shape check (A6.6): the mocked ?worker constructor always uses WORKER_URL, so the URL assertions below pass by
  // construction. The real guard against a blob:/data: worker is the source-shape test (exact static import list).
  it("always hands worker() its own same-origin PerspectiveServerWorker; never a blob: or data: URL", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    lease.release();
    await vi.advanceTimersByTimeAsync(30_000);
    await engine.acquirePerspective();
    const psp = await import("@perspective-dev/client");
    const workerFn = psp.worker as unknown as ReturnType<typeof vi.fn>;
    expect(workerFn).toHaveBeenCalledTimes(2);
    for (const call of workerFn.mock.calls) expect(call).toHaveLength(1); // no options, never no-arg
    expect(h.state.workerArgs).toEqual([worker(0), worker(1)]);
    for (const w of h.state.workerArgs) {
      expect(w).toBeInstanceOf(FakeWorker);
      expect((w as { viaWorkerImport?: boolean }).viaWorkerImport).toBe(true);
    }
    const ctor = globalThis.Worker as unknown as ReturnType<typeof vi.fn>;
    const urls = ctor.mock.calls.map((c) => String(c[0]));
    expect(urls).toEqual([WORKER_URL, WORKER_URL]); // only the ?worker chunk URL ever reaches the constructor
    for (const url of urls) expect(url).not.toMatch(/^(blob|data):/);
  });

  it("a worker that fires error before answering rejects with the fixed Error and is terminated once", async () => {
    const engine = await loadEngine("error");
    const pending = [engine.acquirePerspective(), engine.acquirePerspective()];
    const settled = await Promise.allSettled(pending);
    for (const s of settled) {
      expect(s.status).toBe("rejected");
      expect((s as PromiseRejectedResult).reason).toEqual(new Error(START_FAILED));
    }
    expect((settled[0] as PromiseRejectedResult).reason).toBe((settled[1] as PromiseRejectedResult).reason);
    expect(worker(0).terminate).toHaveBeenCalledTimes(1);
    expect(engine.perspectiveWorkerCount()).toBe(0);
  });

  it("a worker that never answers rejects every pending acquire after 30 s; a late handshake is never leased", async () => {
    const engine = await loadEngine("silent");
    const results: PromiseSettledResult<unknown>[] = [];
    const pending = Promise.allSettled([engine.acquirePerspective(), engine.acquirePerspective()]).then((r) => {
      results.push(...r);
    });
    await vi.advanceTimersByTimeAsync(29_999);
    expect(results).toHaveLength(0);
    expect(worker(0).terminate).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1);
    await pending;
    expect(results.map((r) => r.status)).toEqual(["rejected", "rejected"]);
    for (const r of results) expect((r as PromiseRejectedResult).reason).toEqual(new Error(START_FAILED));
    expect(worker(0).terminate).toHaveBeenCalledTimes(1);

    // The handshake arrives after the timeout: that client is terminated at once and never leased.
    h.state.answer[0]?.();
    await vi.advanceTimersByTimeAsync(0);
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
    await expect(engine.acquirePerspective()).rejects.toThrow(START_FAILED);
    expect(h.state.workers).toHaveLength(1);
  });

  it("after a start failure every later acquire rejects with the same error until reload", async () => {
    const engine = await loadEngine("error");
    const first = await engine.acquirePerspective().catch((e: unknown) => e);
    h.state.mode = "answer";
    const second = await engine.acquirePerspective().catch((e: unknown) => e);
    const third = await engine.acquirePerspective().catch((e: unknown) => e);
    expect(first).toBeInstanceOf(Error);
    expect((first as Error).message).toBe(START_FAILED);
    expect(second).toBe(first);
    expect(third).toBe(first);
    expect(h.state.workers).toHaveLength(1);
  });

  it("a registration failure rejects with the same fixed message and carries no vendor text", async () => {
    const engine = await loadEngine();
    const viewer = await import("@perspective-dev/viewer");
    (viewer.init_client as unknown as ReturnType<typeof vi.fn>).mockRejectedValueOnce(
      new Error("viewer wasm was registered, but @perspective-dev/viewer is not loaded"),
    );
    const err = await engine.acquirePerspective().catch((e: unknown) => e);
    expect(err).toEqual(new Error(START_FAILED));
    expect(await engine.acquirePerspective().catch((e: unknown) => e)).toBe(err);
    expect(h.state.workers).toHaveLength(0);
  });
});

const STOPPED = "perspective engine stopped";
const NOT_MOUNTED = "perspective viewer is not mounted";
const OTHER_LEASE = "perspective viewer belongs to another lease";

interface Fs {
  readFileSync(p: URL, enc: string): string;
}
const fsName = "node:fs";
const readText = async (rel: string): Promise<string> =>
  ((await import(/* @vite-ignore */ fsName)) as Fs).readFileSync(new URL(rel, import.meta.url), "utf-8");

/** Records how a lease's `lost` settles; the observer itself keeps the rejection handled. */
function watchLost(lease: { readonly lost: Promise<never> }): { settled: boolean; reason: unknown } {
  const seen = { settled: false, reason: undefined as unknown };
  lease.lost.then(
    () => {
      seen.settled = true;
    },
    (reason: unknown) => {
      seen.settled = true;
      seen.reason = reason;
    },
  );
  return seen;
}

const never = (): Promise<never> => new Promise<never>(() => undefined);

interface Deferred<T> {
  readonly promise: Promise<T>;
  resolve(value: T): void;
  reject(reason: unknown): void;
}
function deferred<T>(): Deferred<T> {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("worker loss after start (SPEC-0020 A6.4)", () => {
  it.each(["error", "messageerror"])(
    "a %s event with two leases rejects both lost with the same fixed Error; the failure is sticky",
    async (type) => {
      const engine = await loadEngine();
      const [a, b] = await Promise.all([engine.acquirePerspective(), engine.acquirePerspective()]);
      const la = watchLost(a);
      const lb = watchLost(b);
      worker(0).dispatchEvent(new Event(type));
      await vi.advanceTimersByTimeAsync(0);
      expect(la.reason).toEqual(new Error(STOPPED));
      expect(lb.reason).toBe(la.reason);
      expect(client(0).terminate).toHaveBeenCalledTimes(1);
      expect(engine.perspectiveWorkerCount()).toBe(0);
      await expect(engine.acquirePerspective()).rejects.toBe(la.reason);
      expect(h.state.workers).toHaveLength(1); // no new worker
    },
  );

  it("an ErrorEvent with a message gives exactly the fixed text and logs no event text; a second event changes nothing", async () => {
    const engine = await loadEngine();
    const { recentLogs } = await import("../telemetry/logger");
    const lease = await engine.acquirePerspective();
    const lost = watchLost(lease);
    const vendor = "Uncaught Error: vendor detail for AAPL";
    worker(0).dispatchEvent(new ErrorEvent("error", { message: vendor }));
    await vi.advanceTimersByTimeAsync(0);
    expect(lost.reason).toBeInstanceOf(Error);
    expect((lost.reason as Error).message).toBe(STOPPED);
    const engineLogs = (): unknown[] =>
      recentLogs()
        .filter((r) => r.scope === "perspective")
        .map((r) => [r.level, r.message, r.fields]);
    expect(engineLogs()).toEqual([["warn", "engine lost", { stage: "running" }]]);
    expect(JSON.stringify(recentLogs())).not.toContain("vendor detail");

    worker(0).dispatchEvent(new ErrorEvent("error", { message: vendor }));
    worker(0).dispatchEvent(new Event("messageerror"));
    await vi.advanceTimersByTimeAsync(0);
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
    expect(engineLogs()).toHaveLength(1);
    await expect(engine.acquirePerspective()).rejects.toBe(lost.reason);
    expect(h.state.workers).toHaveLength(1);
  });

  it("a loss before a pending acquire is leased rejects that acquire with the sticky Error: a lost client is never leased", async () => {
    const engine = await loadEngine();
    const a = await engine.acquirePerspective();
    const la = watchLost(a);
    const pending = engine.acquirePerspective(); // its lease would be created in a later microtask
    worker(0).dispatchEvent(new Event("error")); // synchronously, before that microtask runs
    const err = await pending.catch((e: unknown) => e);
    await vi.advanceTimersByTimeAsync(0);
    expect(la.reason).toEqual(new Error(STOPPED));
    expect(err).toBe(la.reason);
    expect(engine.perspectiveWorkerCount()).toBe(0);
    expect(vi.getTimerCount()).toBe(0); // no heartbeat interval left running
    await expect(engine.acquirePerspective()).rejects.toBe(la.reason);
    expect(h.state.workers).toHaveLength(1);
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
  });
});

describe("liveness probe (SPEC-0020 A6.4)", () => {
  it("a probe that never settles: every held lost rejects after 10 s + 30 s + 30 s (confirmation probe), not before", async () => {
    const engine = await loadEngine();
    const [a, b] = await Promise.all([engine.acquirePerspective(), engine.acquirePerspective()]);
    const probe = client(0).get_hosted_table_names;
    probe.mockImplementation(never);
    const la = watchLost(a);
    const lb = watchLost(b);
    await vi.advanceTimersByTimeAsync(9_999);
    expect(probe).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1); // t = 10 s: the probe
    expect(probe).toHaveBeenCalledTimes(1);
    await vi.advanceTimersByTimeAsync(29_999);
    expect(probe).toHaveBeenCalledTimes(1); // one probe in flight: the 10 s ticks send nothing
    await vi.advanceTimersByTimeAsync(1); // t = 40 s: one confirmation probe
    expect(probe).toHaveBeenCalledTimes(2);
    await vi.advanceTimersByTimeAsync(29_999);
    expect(la.settled).toBe(false);
    expect(lb.settled).toBe(false);
    expect(engine.perspectiveWorkerCount()).toBe(1);
    await vi.advanceTimersByTimeAsync(1); // t = 70 s: the loss
    expect(la.reason).toEqual(new Error(STOPPED));
    expect(lb.reason).toBe(la.reason);
    expect(probe).toHaveBeenCalledTimes(2);
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
    expect(engine.perspectiveWorkerCount()).toBe(0);
    await expect(engine.acquirePerspective()).rejects.toBe(la.reason);
    expect(h.state.workers).toHaveLength(1);
  });

  it("one stall is not a loss: the first probe stalls and the confirmation probe answers", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const probe = client(0).get_hosted_table_names;
    const t0 = Date.now();
    const sentAt: number[] = [];
    probe.mockImplementation(() => {
      sentAt.push(Date.now() - t0);
      return sentAt.length === 1 ? never() : Promise.resolve([]);
    });
    const lost = watchLost(lease);
    await vi.advanceTimersByTimeAsync(39_999);
    expect(sentAt).toEqual([10_000]); // the stalled probe
    await vi.advanceTimersByTimeAsync(1); // t = 40 s
    // Exactly one confirmation at 40 s. It answers, so the regular 10 s tick due at the same instant (it fires after
    // the confirmation timer) finds no probe in flight and sends the next regular probe.
    expect(sentAt).toEqual([10_000, 40_000, 40_000]);
    await vi.advanceTimersByTimeAsync(10_000);
    expect(sentAt).toEqual([10_000, 40_000, 40_000, 50_000]);
    await vi.advanceTimersByTimeAsync(80_000); // t = 120 s
    expect(lost.settled).toBe(false);
    expect(client(0).terminate).not.toHaveBeenCalled();
    expect(engine.perspectiveWorkerCount()).toBe(1);
    expect(probe.mock.calls.length).toBeGreaterThan(2); // probing resumed after the confirmation answered
  });

  it("a late answer to the stalled first probe, after the confirmation was sent, changes nothing: the loss is at 70 s", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const probe = client(0).get_hosted_table_names;
    const first = deferred<string[]>();
    probe.mockImplementationOnce(() => first.promise).mockImplementation(never);
    const lost = watchLost(lease);
    await vi.advanceTimersByTimeAsync(40_000);
    expect(probe).toHaveBeenCalledTimes(2); // the first probe at 10 s, the confirmation at 40 s
    await vi.advanceTimersByTimeAsync(5_000); // t = 45 s
    first.resolve([]);
    await vi.advanceTimersByTimeAsync(0);
    expect(lost.settled).toBe(false);
    await vi.advanceTimersByTimeAsync(24_999); // t = 69.999 s
    expect(lost.settled).toBe(false);
    expect(client(0).terminate).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1); // t = 70 s: the confirmation is still unsettled
    expect(lost.reason).toEqual(new Error(STOPPED));
    expect(probe).toHaveBeenCalledTimes(2);
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
  });

  it("a stalled first probe that rejects after the confirmation was sent is a loss at once", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const probe = client(0).get_hosted_table_names;
    const first = deferred<string[]>();
    probe.mockImplementationOnce(() => first.promise).mockImplementation(never);
    const lost = watchLost(lease);
    await vi.advanceTimersByTimeAsync(45_000);
    expect(probe).toHaveBeenCalledTimes(2);
    expect(lost.settled).toBe(false);
    first.reject(new Error("Transport error: vendor text"));
    await vi.advanceTimersByTimeAsync(0); // t = 45 s
    expect(lost.reason).toEqual(new Error(STOPPED));
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
    expect(engine.perspectiveWorkerCount()).toBe(0);
  });

  it("a confirmation probe that rejects is a loss at once", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const probe = client(0).get_hosted_table_names;
    probe.mockImplementationOnce(never).mockImplementationOnce(() => Promise.reject(new Error("Transport error: vendor text")));
    const lost = watchLost(lease);
    await vi.advanceTimersByTimeAsync(39_999);
    expect(lost.settled).toBe(false);
    await vi.advanceTimersByTimeAsync(1); // t = 40 s: the confirmation is sent and rejects
    expect(probe).toHaveBeenCalledTimes(2);
    expect(lost.reason).toEqual(new Error(STOPPED));
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
    expect(engine.perspectiveWorkerCount()).toBe(0);
  });

  it.each([
    ["rejects", (): Promise<never> => Promise.reject(new Error("Transport error: vendor text"))],
    [
      "throws",
      (): never => {
        throw new Error("vendor text");
      },
    ],
  ])("a probe that %s is a loss at that probe", async (_how, impl) => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    client(0).get_hosted_table_names.mockImplementationOnce(impl);
    const lost = watchLost(lease);
    await vi.advanceTimersByTimeAsync(9_999);
    expect(lost.settled).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    expect(lost.reason).toEqual(new Error(STOPPED));
    expect(client(0).get_hosted_table_names).toHaveBeenCalledTimes(1);
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
    expect(engine.perspectiveWorkerCount()).toBe(0);
  });

  it("a probe in flight at idle termination that rejects after a new worker has started changes nothing", async () => {
    const engine = await loadEngine();
    const first = await engine.acquirePerspective();
    let rejectProbe!: (err: Error) => void;
    client(0).get_hosted_table_names.mockImplementationOnce(
      () =>
        new Promise<never>((_, reject) => {
          rejectProbe = reject;
        }),
    );
    await vi.advanceTimersByTimeAsync(10_000);
    expect(client(0).get_hosted_table_names).toHaveBeenCalledTimes(1); // in flight on the first client
    first.release();
    await vi.advanceTimersByTimeAsync(30_000); // idle termination
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
    const second = await engine.acquirePerspective();
    expect(second.client).toBe(client(1));
    const lost = watchLost(second);
    rejectProbe(new Error("Transport error: terminated"));
    await vi.advanceTimersByTimeAsync(0);
    expect(lost.settled).toBe(false);
    expect(engine.perspectiveWorkerCount()).toBe(1);
    expect(client(1).terminate).not.toHaveBeenCalled();
    expect((await engine.acquirePerspective()).client).toBe(client(1));
  });

  it("a loss with a lease whose lost is never observed raises no unhandled rejection", async () => {
    interface Proc {
      on(event: string, fn: (reason: unknown) => void): unknown;
      off(event: string, fn: (reason: unknown) => void): unknown;
    }
    const proc = (globalThis as unknown as { process: Proc }).process;
    const unhandled: unknown[] = [];
    const onUnhandled = (reason: unknown): void => {
      unhandled.push(reason);
    };
    proc.on("unhandledRejection", onUnhandled);
    try {
      const engine = await loadEngine();
      await engine.acquirePerspective(); // its lost is never observed
      worker(0).dispatchEvent(new Event("error"));
      vi.useRealTimers();
      await new Promise((resolve) => setTimeout(resolve, 20));
      expect(engine.perspectiveWorkerCount()).toBe(0);
      expect(unhandled).toEqual([]);
    } finally {
      proc.off("unhandledRejection", onUnhandled);
    }
  });

  it("a released lease's lost stays unsettled after a loss", async () => {
    const engine = await loadEngine();
    const [a, b] = await Promise.all([engine.acquirePerspective(), engine.acquirePerspective()]);
    const la = watchLost(a);
    const lb = watchLost(b);
    a.release();
    worker(0).dispatchEvent(new Event("error"));
    await vi.advanceTimersByTimeAsync(0);
    expect(lb.reason).toEqual(new Error(STOPPED));
    expect(la.settled).toBe(false);
    await vi.advanceTimersByTimeAsync(120_000);
    expect(la.settled).toBe(false);
  });

  it("while the client answers, lost is unsettled after 120 s (one probe every 10 s)", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const lost = watchLost(lease);
    await vi.advanceTimersByTimeAsync(120_000);
    expect(lost.settled).toBe(false);
    expect(client(0).get_hosted_table_names).toHaveBeenCalledTimes(12);
    expect(client(0).terminate).not.toHaveBeenCalled();
    expect(engine.perspectiveWorkerCount()).toBe(1);
  });

  it("no probe is sent while no lease is held", async () => {
    const engine = await loadEngine();
    (await engine.acquirePerspective()).release();
    await vi.advanceTimersByTimeAsync(29_999); // the idle window
    expect(client(0).get_hosted_table_names).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(60_000); // after idle termination
    expect(client(0).get_hosted_table_names).not.toHaveBeenCalled();
    expect(client(0).terminate).toHaveBeenCalledTimes(1);

    const held = await engine.acquirePerspective();
    await vi.advanceTimersByTimeAsync(15_000);
    expect(client(1).get_hosted_table_names).toHaveBeenCalledTimes(1);
    held.release(); // the last release stops the probe
    await vi.advanceTimersByTimeAsync(25_000);
    expect(client(1).get_hosted_table_names).toHaveBeenCalledTimes(1);
  });
});

describe("idle window (SPEC-0020 A6.4)", () => {
  it("a loss inside the idle window sets no sticky failure; the next acquire starts a new worker", async () => {
    const engine = await loadEngine();
    const { recentLogs } = await import("../telemetry/logger");
    (await engine.acquirePerspective()).release();
    await vi.advanceTimersByTimeAsync(5_000);
    expect(vi.getTimerCount()).toBe(1); // the idle-termination timer
    worker(0).dispatchEvent(new Event("error"));
    await vi.advanceTimersByTimeAsync(0);
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
    expect(engine.perspectiveWorkerCount()).toBe(0);
    expect(vi.getTimerCount()).toBe(0); // the early termination cleared the idle timer
    const fresh = await engine.acquirePerspective();
    expect(fresh.client).toBe(client(1));
    expect(h.state.workers).toHaveLength(2);
    const lost = watchLost(fresh);
    await vi.advanceTimersByTimeAsync(60_000); // the new worker lives on while its lease is held
    expect(client(1).terminate).not.toHaveBeenCalled();
    expect(lost.settled).toBe(false);
    expect(recentLogs().filter((r) => r.message === "engine lost")).toEqual([]);
  });

  it("an event on a worker that was already idle-terminated does nothing", async () => {
    const engine = await loadEngine();
    (await engine.acquirePerspective()).release();
    await vi.advanceTimersByTimeAsync(30_000);
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
    // The first event on the terminated worker arrives only once a new worker is leased.
    const fresh = await engine.acquirePerspective();
    expect(fresh.client).toBe(client(1));
    const lost = watchLost(fresh);
    worker(0).dispatchEvent(new Event("error"));
    worker(0).dispatchEvent(new Event("messageerror"));
    await vi.advanceTimersByTimeAsync(0);
    expect(lost.settled).toBe(false);
    expect(engine.perspectiveWorkerCount()).toBe(1);
    expect(client(0).terminate).toHaveBeenCalledTimes(1);
    expect(client(1).terminate).not.toHaveBeenCalled();
    expect((await engine.acquirePerspective()).client).toBe(client(1));
  });
});

// --- Viewer helper (A6.1) and grid sheet (A6.2): a stub <perspective-viewer> and stub Datagrid children ---

interface FakeViewer extends HTMLElement {
  load: ReturnType<typeof vi.fn>;
  restore: ReturnType<typeof vi.fn>;
  flush: ReturnType<typeof vi.fn>;
  resize: ReturnType<typeof vi.fn>;
}
type Lease = Awaited<ReturnType<Engine["acquirePerspective"]>>;
const CONFIG = { table: "demo", plugin: "Datagrid" };

function makeViewer(calls: string[] = [], mounted = true): FakeViewer {
  const viewer = document.createElement("perspective-viewer") as unknown as FakeViewer;
  const step = (name: string) => vi.fn(async (..._args: unknown[]) => void calls.push(name));
  viewer.load = step("load");
  viewer.restore = step("restore");
  viewer.flush = step("flush");
  viewer.resize = step("resize");
  if (mounted) document.body.append(viewer);
  return viewer;
}

/** A Datagrid child as 5.12.0 builds it: an open shadow root whose own sheet is adopted in the constructor. */
function makeGrid(): { el: HTMLElement; own: CSSStyleSheet; root: ShadowRoot } {
  const el = document.createElement("perspective-viewer-datagrid");
  const root = el.attachShadow({ mode: "open" });
  const own = new CSSStyleSheet();
  root.adoptedStyleSheets = [own];
  return { el, own, root };
}

function restoreViewer(engine: Engine, viewer: FakeViewer, lease: Lease, config: object = CONFIG): Promise<void> {
  type Args = Parameters<Engine["restorePerspectiveViewer"]>;
  return engine.restorePerspectiveViewer(viewer as unknown as Args[0], lease, config as Args[2]);
}

describe("restorePerspectiveViewer (SPEC-0020 A6.1)", () => {
  it("calls load(lease.client), restore(config), flush() and resize() in that order; a second call skips load", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const calls: string[] = [];
    const viewer = makeViewer(calls);
    await restoreViewer(engine, viewer, lease);
    expect(calls).toEqual(["load", "restore", "flush", "resize"]);
    expect(viewer.load).toHaveBeenCalledWith(lease.client);
    expect(viewer.restore).toHaveBeenCalledWith(CONFIG);
    calls.length = 0;
    const update = { sort: [["x", "desc"]] };
    await restoreViewer(engine, viewer, lease, update);
    expect(calls).toEqual(["restore", "flush", "resize"]);
    expect(viewer.load).toHaveBeenCalledTimes(1);
    expect(viewer.restore).toHaveBeenLastCalledWith(update);
  });

  it("awaits each step: flush only after restore settles, resize only after flush settles, resolves after resize", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const calls: string[] = [];
    const viewer = makeViewer(calls);
    const restoreDone = deferred<void>();
    const flushDone = deferred<void>();
    const resizeDone = deferred<void>();
    const step = (name: string, d: Deferred<void>) => (): Promise<void> => {
      calls.push(name);
      return d.promise;
    };
    viewer.restore.mockImplementation(step("restore", restoreDone));
    viewer.flush.mockImplementation(step("flush", flushDone));
    viewer.resize.mockImplementation(step("resize", resizeDone));
    let resolved = false;
    const p = restoreViewer(engine, viewer, lease).then(() => {
      resolved = true;
    });
    await vi.advanceTimersByTimeAsync(0);
    expect(calls).toEqual(["load", "restore"]); // flush not called while restore is pending
    restoreDone.resolve();
    await vi.advanceTimersByTimeAsync(0);
    expect(calls).toEqual(["load", "restore", "flush"]); // resize not called while flush is pending
    flushDone.resolve();
    await vi.advanceTimersByTimeAsync(0);
    expect(calls).toEqual(["load", "restore", "flush", "resize"]);
    expect(resolved).toBe(false); // the helper waits for resize
    resizeDone.resolve();
    await p;
    expect(resolved).toBe(true);
  });

  it("rejects a disconnected viewer with the fixed Error and calls nothing", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const calls: string[] = [];
    const viewer = makeViewer(calls, false);
    await expect(restoreViewer(engine, viewer, lease)).rejects.toEqual(new Error(NOT_MOUNTED));
    expect(calls).toEqual([]);
  });

  it("two concurrent calls on a new viewer call load once; after a rejected load the next call loads again", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const calls: string[] = [];
    const viewer = makeViewer(calls);
    await Promise.all([restoreViewer(engine, viewer, lease), restoreViewer(engine, viewer, lease)]);
    expect(viewer.load).toHaveBeenCalledTimes(1);
    expect(viewer.restore).toHaveBeenCalledTimes(2);

    const failing = makeViewer();
    failing.load.mockRejectedValueOnce(new Error("load failed"));
    const settled = await Promise.allSettled([restoreViewer(engine, failing, lease), restoreViewer(engine, failing, lease)]);
    expect(settled.map((s) => s.status)).toEqual(["rejected", "rejected"]);
    expect(failing.load).toHaveBeenCalledTimes(1);
    expect(failing.restore).not.toHaveBeenCalled();
    await restoreViewer(engine, failing, lease);
    expect(failing.load).toHaveBeenCalledTimes(2);
    expect(failing.restore).toHaveBeenCalledTimes(1);
  });

  it("a viewer used with one lease, then passed with a lease on another client, rejects and calls nothing", async () => {
    const engine = await loadEngine();
    const first = await engine.acquirePerspective();
    const calls: string[] = [];
    const viewer = makeViewer(calls);
    await restoreViewer(engine, viewer, first);
    first.release();
    await vi.advanceTimersByTimeAsync(30_000); // idle termination
    const second = await engine.acquirePerspective();
    expect(second.client).not.toBe(first.client);
    calls.length = 0;
    await expect(restoreViewer(engine, viewer, second)).rejects.toEqual(new Error(OTHER_LEASE));
    expect(calls).toEqual([]);
  });

  it("adopts the grid sheet before load is called", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const grid = makeGrid();
    const viewer = makeViewer();
    viewer.append(grid.el);
    let atLoad: CSSStyleSheet[] = [];
    viewer.load.mockImplementation(async () => {
      atLoad = [...grid.root.adoptedStyleSheets];
    });
    await restoreViewer(engine, viewer, lease);
    expect(viewer.load).toHaveBeenCalledTimes(1);
    expect(atLoad).toHaveLength(2);
    expect(atLoad[0]).toBe(grid.own);
  });
});

describe("grid sheet (SPEC-0020 A6.2)", () => {
  it("is appended once per Datagrid shadow root, after the plugin's own sheet, across repeated calls; one per page", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const a = makeGrid();
    const b = makeGrid();
    const other = document.createElement("perspective-viewer-tab");
    const otherRoot = other.attachShadow({ mode: "open" });
    const viewer = makeViewer();
    viewer.append(a.el, b.el, other);
    for (let i = 0; i < 3; i++) await restoreViewer(engine, viewer, lease);
    expect(a.root.adoptedStyleSheets).toHaveLength(2);
    expect(a.root.adoptedStyleSheets[0]).toBe(a.own);
    const sheet = a.root.adoptedStyleSheets[1];
    expect(sheet).toBeInstanceOf(CSSStyleSheet);
    expect(b.root.adoptedStyleSheets).toHaveLength(2);
    expect(b.root.adoptedStyleSheets[0]).toBe(b.own);
    expect(b.root.adoptedStyleSheets[1]).toBe(sheet);
    expect(otherRoot.adoptedStyleSheets).toHaveLength(0); // only Datagrid shadow roots
    // A second viewer receives the same constructed sheet: one per page.
    const c = makeGrid();
    const second = makeViewer();
    second.append(c.el);
    await restoreViewer(engine, second, lease);
    expect(c.root.adoptedStyleSheets[1]).toBe(sheet);
  });

  it("a Datagrid child added after the first call also receives it, once", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const viewer = makeViewer();
    await restoreViewer(engine, viewer, lease); // no Datagrid child yet
    const late = makeGrid();
    viewer.append(late.el);
    await vi.advanceTimersByTimeAsync(0); // MutationObserver delivery
    expect(late.root.adoptedStyleSheets).toHaveLength(2);
    expect(late.root.adoptedStyleSheets[0]).toBe(late.own);
    await restoreViewer(engine, viewer, lease);
    viewer.append(late.el); // moved again: still adopted once
    await vi.advanceTimersByTimeAsync(0);
    expect(late.root.adoptedStyleSheets).toHaveLength(2);
  });

  it("does nothing where constructable sheets are missing (feature detection)", async () => {
    const engine = await loadEngine();
    const lease = await engine.acquirePerspective();
    const grid = makeGrid();
    vi.stubGlobal("CSSStyleSheet", undefined);
    const calls: string[] = [];
    const viewer = makeViewer(calls);
    viewer.append(grid.el);
    await restoreViewer(engine, viewer, lease);
    expect(calls).toEqual(["load", "restore", "flush", "resize"]);
    expect(grid.root.adoptedStyleSheets).toEqual([grid.own]);
  });

  it("perspective-grid.css, read from disk, holds exactly the A6.2 selectors and declarations (UI v2 head)", async () => {
    const css = (await readText("../ui/engines/perspective-grid.css")).replace(/\/\*[\s\S]*?\*\//g, "");
    const rules = [...css.matchAll(/([^{}]+)\{([^}]*)\}/g)].map((m) => [
      (m[1] ?? "").trim().replace(/\s+/g, " "),
      (m[2] ?? "")
        .split(";")
        .map((d) => d.trim())
        .filter((d) => d !== "")
        .map((d) => [d.slice(0, d.indexOf(":")).trim(), d.slice(d.indexOf(":") + 1).trim()]),
    ]);
    expect(rules).toEqual([
      [
        "regular-table table thead th",
        [
          ["font-size", "var(--fs-label)"],
          ["font-weight", "400"],
          ["text-transform", "none"],
          ["letter-spacing", "0"],
          ["color", "var(--text-muted)"],
          ["background-color", "var(--surface-2)"],
        ],
      ],
      // UI v2 (2026-12-10): column rules and the number font role.
      ["regular-table table thead th + th", [["border-left", "1px solid var(--line)"]]],
      ["regular-table table tbody td", [["font-family", "var(--stack-num)"]]],
      ["regular-table table tbody td + td", [["border-left", "1px solid var(--line-soft)"]]],
      ["regular-table table tbody tr:hover :is(td, th)", [["background-color", "var(--surface-2)"]]],
      [
        "regular-table table tbody :is(td, th).psp-select-region",
        [
          ["--psp--color", "var(--accent-dim)"],
          ["--psp--background-color", "var(--line-soft)"],
          ["-webkit-text-fill-color", "var(--text-strong)"],
        ],
      ],
      ["regular-table table tbody tr > td.psp-select-region:first-of-type", [["position", "relative"]]],
      [
        "regular-table table tbody tr > td.psp-select-region:first-of-type::before",
        [
          ["content", '""'],
          ["position", "absolute"],
          ["top", "0"],
          ["bottom", "0"],
          ["left", "0"],
          ["width", "1px"],
          ["background-color", "var(--accent)"],
        ],
      ],
    ]);
  });
});

describe("PERSPECTIVE_THEME (SPEC-0020 §4.15, A6.2/A6.3)", () => {
  // A6.2: keys with no reader anywhere in 5.12.0.
  const DEAD_KEYS = [
    "--psp-active--background",
    "--psp-select--background-color",
    "--psp-button--font-size",
    "--psp-datagrid--border-color",
  ];
  /** The viewer's status-bar switch (read by 5.12.0 as `display: var(--psp-status-bar--display, flex)`). */
  const STATUS_BAR_KEY = "--psp-status-bar--display";

  it("maps --psp custom properties to var(--…) UI 2.0 tokens only", async () => {
    const { PERSPECTIVE_THEME } = await loadEngine();
    const entries = Object.entries(PERSPECTIVE_THEME);
    expect(entries.length).toBeGreaterThan(0);
    for (const [key, value] of entries) {
      expect(key).toMatch(/^--psp-/);
      // The one non-token value: the engine hides the viewer's own status bar (`#status_bar`).
      if (key === STATUS_BAR_KEY) expect(value).toBe("none");
      else expect(value).toMatch(/^var\(--[a-z0-9-]+\)$/);
    }
    expect(PERSPECTIVE_THEME[STATUS_BAR_KEY]).toBe("none");
    expect(Object.isFrozen(PERSPECTIVE_THEME)).toBe(true);
    // The §4.15 mappings that 5.12.0 exposes as custom properties.
    expect(PERSPECTIVE_THEME).toMatchObject({
      "--psp-datagrid--row--height": "var(--row-h)", // 20px rows
      "--psp-inactive--border-color": "var(--line-soft)", // row rules and header rule
      "--psp-inactive--color": "var(--text-faint)", // labels at 40 %
      "--psp-active--color": "var(--accent)",
      "--psp-datagrid--pos-cell--color": "var(--up)",
      "--psp-datagrid--neg-cell--color": "var(--down)",
      "--psp-button--font-family": "var(--font-ui)",
      "--psp-datagrid--hover--border-color": "var(--line-soft)", // A6.2: a hover fill with no frame
      "--psp-interface-monospace--font-family": "var(--font-ui)", // A6.3: the viewer's interface font is Inter
    });
    for (const key of DEAD_KEYS) expect(Object.keys(PERSPECTIVE_THEME), key).not.toContain(key);
    // No zebra: the zebra fill is the grid background.
    expect(PERSPECTIVE_THEME["--psp-datagrid--zebra--color"]).toBe(PERSPECTIVE_THEME["--psp--background-color"]);
  });

  it("perspective.css declares exactly the PERSPECTIVE_THEME map, and every token it names exists", async () => {
    const { PERSPECTIVE_THEME } = await loadEngine();
    const css = (await readText("../ui/engines/perspective.css")).replace(/\/\*[\s\S]*?\*\//g, "");
    const rules = [...css.matchAll(/([^{}]+)\{([^}]*)\}/g)].map((m) => ({
      selector: (m[1] ?? "").trim(),
      decls: Object.fromEntries(
        [...(m[2] ?? "").matchAll(/(--[a-z0-9-]+)\s*:\s*([^;]+);/g)].map((d) => [d[1] ?? "", (d[2] ?? "").trim()]),
      ),
    }));
    expect(rules.map((r) => r.selector)).toEqual(["perspective-viewer", "perspective-viewer-datagrid::part(regular-table)"]);
    expect(rules[0]?.decls).toEqual({ ...PERSPECTIVE_THEME });
    // The Datagrid's shadow sheet re-declares these two on regular-table; the part rule re-asserts the same tokens.
    expect(rules[1]?.decls).toEqual({
      "--psp-datagrid--hover--border-color": PERSPECTIVE_THEME["--psp-datagrid--hover--border-color"],
      "--psp-datagrid--zebra--color": PERSPECTIVE_THEME["--psp-datagrid--zebra--color"],
    });
    expect(rules[1]?.decls["--psp-datagrid--hover--border-color"]).toBe("var(--line-soft)");
    for (const key of DEAD_KEYS) expect(css, key).not.toContain(key);
    const tokens = await readText("../styles/tokens.css");
    for (const value of Object.values(PERSPECTIVE_THEME)) {
      if (!value.startsWith("var(")) continue; // the status-bar "none" names no token
      const name = value.slice("var(".length, -1);
      expect(tokens, name).toMatch(new RegExp(`${name}:`));
    }
  });

  it("the engine source keeps the A3.1 shape and the exact A6.6 static import list", async () => {
    const src = (await readText("../ui/engines/perspective.ts")).replace(/\/\*[\s\S]*?\*\/|\/\/.*$/gm, "");
    expect(src).toContain('from "@perspective-dev/client/dist/cdn/perspective-server.worker.js?worker";');
    // A6.6: the A3.1 ?inline ban allows exactly one specifier, the grid sheet; everything else stays forbidden.
    const GRID_INLINE = '"./perspective-grid.css?inline"';
    expect(src.split(GRID_INLINE)).toHaveLength(2);
    expect(src.replace(GRID_INLINE, "")).not.toMatch(/\?worker&inline|\?inline|blob:|data:|createObjectURL|get_worker_url/);
    expect(src).not.toMatch(/\.worker\(\s*\)/);
    expect(src).not.toMatch(/agentConfig|agentPrompt|perspective\.server\.memory64|memory64\.wasm/);
    expect(src.match(/\bfetch\s*\(/g)).toHaveLength(2);

    // A6.6: the static import declarations, type-only ones included, equal the §4.15 list exactly.
    const INTL = "@perspective-dev/viewer/dist/css/intl.css";
    const ICONS = "@perspective-dev/viewer/dist/css/icons.css";
    const ENGINE_IMPORTS = [
      "@perspective-dev/client",
      "@perspective-dev/viewer",
      "../../telemetry/logger",
      INTL,
      ICONS,
      "./perspective.css",
      "./perspective-grid.css?inline",
      "@perspective-dev/viewer/dist/wasm/perspective-viewer.wasm?url",
      "@perspective-dev/server/dist/wasm/perspective-server.wasm?url",
      "@perspective-dev/client/dist/cdn/perspective-server.worker.js?worker",
    ];
    const specifiers = [...src.matchAll(/^import\s+(?:type\s+)?(?:[^"';]+\s+from\s+)?"([^"]+)";/gm)].map((m) => m[1] ?? "");
    expect([...specifiers].sort()).toEqual([...ENGINE_IMPORTS].sort());
    expect(specifiers.filter((s) => s.endsWith(".css"))).toEqual([INTL, ICONS, "./perspective.css"]); // relative order
    expect(src).toMatch(/^import type \{ Client \} from "@perspective-dev\/client";$/m);
    expect(src).toMatch(/^import type \{ HTMLPerspectiveViewerElement, ViewerConfigUpdate \} from "@perspective-dev\/viewer";$/m);

    // A6.6: the start-time error listener is attached before the worker is handed to psp.
    const firstErrorListener = src.indexOf('addEventListener("error"');
    expect(firstErrorListener).toBeGreaterThanOrEqual(0);
    expect(src.indexOf(".worker(")).toBeGreaterThan(firstErrorListener);
    // A6.1/A6.4: no manual draw, no auto-pause or auto-size, no vendor error subscription.
    expect(src).not.toMatch(/\.draw\(|setAutoPause|setAutoSize|on_error/);
  });
});
