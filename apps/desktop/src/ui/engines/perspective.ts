// Shared Perspective engine (SPEC-0020 §4.15, M2; A3.1 Perspective 5.12.0). One worker per app,
// ref-counted, started lazily on the first acquire and terminated 30 s after the last release.
// Imported only by widget packs; the shell never acquires it. Packs never call init, init_client,
// init_server, worker or get_worker_url, never touch the viewer's agentConfig / agentPrompt, and
// create a <perspective-viewer> only after acquirePerspective() resolves.
import type { Client } from "@perspective-dev/client";
import { getLogger } from "../../telemetry/logger";
import "./perspective.css";

// Static imports: two same-origin asset URLs and the worker constructor only (A3.1). The worker
// is a separate same-origin chunk (never ?worker&inline, never a blob: or data: URL).
import VIEWER_WASM_URL from "@perspective-dev/viewer/dist/wasm/perspective-viewer.wasm?url";
import SERVER_WASM_URL from "@perspective-dev/server/dist/wasm/perspective-server.wasm?url";
import PerspectiveServerWorker from "@perspective-dev/client/dist/cdn/perspective-server.worker.js?worker";

export interface PerspectiveLease {
  readonly client: Client;
  /** Idempotent: only the first call gives the lease back. */
  release(): void;
}

/** perspective-viewer CSS custom properties mapped to UI 2.0 tokens. Mirrors `perspective.css`
 *  (parity-tested); packs may also apply it through CSSOM `style.setProperty`. */
export const PERSPECTIVE_THEME: Readonly<Record<`--${string}`, `var(--${string})`>> = Object.freeze({
  "--psp--background-color": "var(--surface)",
  "--psp--color": "var(--text)",
  "--psp-inactive--color": "var(--text-faint)",
  "--psp-inactive--border-color": "var(--line-soft)",
  "--psp-active--color": "var(--accent)",
  "--psp-active--background": "var(--accent-dim)",
  "--psp-datagrid--row--height": "var(--row-h)",
  "--psp-datagrid--border-color": "var(--line-soft)",
  "--psp-datagrid--hover--border-color": "var(--line-strong)",
  "--psp-datagrid--zebra--color": "var(--surface)",
  "--psp-datagrid--pos-cell--color": "var(--up)",
  "--psp-datagrid--neg-cell--color": "var(--down)",
  "--psp-select--background-color": "var(--surface-2)",
  "--psp-button--font-family": "var(--font-ui)",
  "--psp-button--font-size": "var(--fs-label)",
  "--psp-column-selector--font-size": "var(--fs-label)",
  "--psp-warning--color": "var(--warn)",
  "--psp-error--color": "var(--down)",
});

/** Bounded worker start (round 2): a worker that never answers is a failure, not a slow machine. */
const ENGINE_START_TIMEOUT_MS = 30_000;
/** Idle window after the last release before the worker is terminated. */
const IDLE_TERMINATE_MS = 30_000;
const START_FAILED = "perspective engine failed to start";

const log = getLogger("perspective");

type Psp = typeof import("@perspective-dev/client");

let registration: Promise<Psp> | null = null;
let starting: Promise<Client> | null = null;
let client: Client | null = null;
let failure: Error | null = null;
let refs = 0;
let idleTimer: ReturnType<typeof setTimeout> | null = null;

/** Once per page: load the modules in order, then register both binaries (A3.1 load order). */
async function register(): Promise<Psp> {
  const [psp, viewer] = await Promise.all([import("@perspective-dev/client"), import("@perspective-dev/viewer")]);
  await import("@perspective-dev/viewer-datagrid"); // registers the Datagrid plugin
  const viewerGlue = await import("@perspective-dev/viewer/dist/wasm/perspective-viewer.js");
  await viewer.init_client({ viewer: fetch(VIEWER_WASM_URL) }, viewerGlue); // glue passed: no blob: import()
  psp.init_server(fetch(SERVER_WASM_URL)); // wasm32 only; Memory64 not registered
  return psp;
}

/** On every worker start: the engine creates the worker and races the handshake (§4.15). */
async function startWorker(psp: Psp): Promise<Client> {
  const w = new PerspectiveServerWorker(); // created by the engine, never by psp
  let onFail!: () => void;
  const failed = new Promise<never>((_, reject) => {
    onFail = () => reject(new Error(START_FAILED));
  });
  w.addEventListener("error", onFail); // attached BEFORE w is handed to psp
  w.addEventListener("messageerror", onFail);
  const timer = setTimeout(onFail, ENGINE_START_TIMEOUT_MS);
  let client: Client;
  const started = psp.worker(Promise.resolve(w));
  try {
    client = await Promise.race([started, failed]);
  } catch {
    w.terminate();
    started.then((late) => late.terminate(), () => undefined); // a late handshake is never leased
    throw new Error(START_FAILED); // fixed message, no user or vendor text
  } finally {
    clearTimeout(timer);
    w.removeEventListener("error", onFail);
    w.removeEventListener("messageerror", onFail);
  }
  return client;
}

async function start(): Promise<Client> {
  let stage = "register";
  try {
    registration ??= register();
    const psp = await registration;
    stage = "worker";
    return await startWorker(psp);
  } catch {
    // One Error instance for every pending and later acquire, until reload.
    failure ??= new Error(START_FAILED);
    log.warn("engine start failed", { stage });
    throw failure;
  }
}

function scheduleIdleTermination(): void {
  idleTimer = setTimeout(() => {
    idleTimer = null;
    if (refs > 0 || client === null) return;
    const idle = client;
    client = null;
    starting = null;
    void Promise.resolve()
      .then(() => idle.terminate())
      .catch(() => undefined);
  }, IDLE_TERMINATE_MS);
}

function lease(leased: Client): PerspectiveLease {
  let released = false;
  return {
    client: leased,
    release(): void {
      if (released) return;
      released = true;
      refs -= 1;
      if (refs === 0) scheduleIdleTermination();
    },
  };
}

/** Lazily starts the single Perspective worker on the first acquire; ref-counted; terminates it
 *  (client.terminate()) 30 s after the last release. Never rejects silently: a start failure rejects
 *  every pending acquire with an Error whose message has no user data. */
export function acquirePerspective(): Promise<PerspectiveLease> {
  if (failure !== null) return Promise.reject(failure);
  if (idleTimer !== null) {
    clearTimeout(idleTimer);
    idleTimer = null;
  }
  refs += 1;
  if (starting === null) {
    starting = start().then((c) => {
      client = c;
      return c;
    });
  }
  return starting.then(lease, (err: unknown) => {
    refs -= 1;
    starting = null;
    throw err;
  });
}

/** Test/telemetry hook: 1 while a worker is starting or running, else 0. */
export function perspectiveWorkerCount(): number {
  return starting !== null ? 1 : 0;
}
