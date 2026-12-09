// @vitest-environment jsdom
// SPEC-0020 §4.15 / §7 (M2): the shared Perspective engine. Every Perspective module and the worker
// are stubbed; the startup order, the single worker, ref-counted idle termination, the bounded start
// and the sticky failure are asserted against those stubs.
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Mode = "answer" | "error" | "silent";

interface FakeClient {
  readonly id: number;
  readonly terminate: ReturnType<typeof vi.fn>;
}

const h = vi.hoisted(() => {
  const state = {
    order: [] as string[],
    mode: "answer" as "answer" | "error" | "silent",
    workers: [] as unknown[],
    workerArgs: [] as unknown[],
    clients: [] as { id: number; terminate: (...a: unknown[]) => unknown }[],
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
        const client = { id: h.state.clients.length + 1, terminate: vi.fn(() => Promise.resolve()) };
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

describe("PERSPECTIVE_THEME (SPEC-0020 §4.15)", () => {
  interface Fs {
    readFileSync(p: URL, enc: string): string;
  }
  const fsName = "node:fs";
  const readText = async (rel: string): Promise<string> =>
    ((await import(/* @vite-ignore */ fsName)) as Fs).readFileSync(new URL(rel, import.meta.url), "utf-8");

  it("maps --psp custom properties to var(--…) UI 2.0 tokens only", async () => {
    const { PERSPECTIVE_THEME } = await loadEngine();
    const entries = Object.entries(PERSPECTIVE_THEME);
    expect(entries.length).toBeGreaterThan(0);
    for (const [key, value] of entries) {
      expect(key).toMatch(/^--psp-/);
      expect(value).toMatch(/^var\(--[a-z0-9-]+\)$/);
    }
    expect(Object.isFrozen(PERSPECTIVE_THEME)).toBe(true);
    // The §4.15 mappings that 5.12.0 exposes as custom properties.
    expect(PERSPECTIVE_THEME).toMatchObject({
      "--psp-datagrid--row--height": "var(--row-h)", // 20px rows
      "--psp-inactive--border-color": "var(--line-soft)", // row rules and header rule
      "--psp-datagrid--border-color": "var(--line-soft)",
      "--psp-inactive--color": "var(--text-faint)", // labels at 40 %
      "--psp-active--background": "var(--accent-dim)", // selection fill
      "--psp-active--color": "var(--accent)",
      "--psp-datagrid--pos-cell--color": "var(--up)",
      "--psp-datagrid--neg-cell--color": "var(--down)",
      "--psp-button--font-family": "var(--font-ui)",
    });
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
    const tokens = await readText("../styles/tokens.css");
    for (const value of Object.values(PERSPECTIVE_THEME)) {
      const name = value.slice("var(".length, -1);
      expect(tokens, name).toMatch(new RegExp(`${name}:`));
    }
  });

  it("the engine source keeps the A3.1 shape: no inline or blob: worker, no no-arg worker(), no agent", async () => {
    const src = (await readText("../ui/engines/perspective.ts")).replace(/\/\*[\s\S]*?\*\/|\/\/.*$/gm, "");
    expect(src).toContain('from "@perspective-dev/client/dist/cdn/perspective-server.worker.js?worker";');
    expect(src).not.toMatch(/\?worker&inline|\?inline|blob:|data:|createObjectURL|get_worker_url/);
    expect(src).not.toMatch(/\.worker\(\s*\)/);
    expect(src).not.toMatch(/agentConfig|agentPrompt|perspective\.server\.memory64|memory64\.wasm/);
    expect(src.match(/\bfetch\s*\(/g)).toHaveLength(2);
  });
});
