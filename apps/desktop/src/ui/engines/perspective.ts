// Shared Perspective engine (SPEC-0020 §4.15, M2; A3.1 Perspective 5.12.0; M2.1 Amendment A6). One worker per
// app, ref-counted, started lazily on the first acquire and terminated 30 s after the last release.
// Imported only by widget packs; the shell never acquires it. Packs never call init, init_client,
// init_server, worker or get_worker_url, never touch the viewer's agentConfig / agentPrompt, and
// create a <perspective-viewer> only after acquirePerspective() resolves. They load and restore a viewer only
// through restorePerspectiveViewer (A6.1) and handle lease.lost (A6.4).
import type { Client } from "@perspective-dev/client";
import type { HTMLPerspectiveViewerElement, ViewerConfigUpdate } from "@perspective-dev/viewer";
import { getLogger } from "../../telemetry/logger";
// A6.3: the viewer's label and icon sheets, then the token theme. A production build links all three as one
// same-origin stylesheet (never a <style> element). No other viewer CSS is imported: the theme bundles set a
// fixed-width font family on the viewer.
import "@perspective-dev/viewer/dist/css/intl.css";
import "@perspective-dev/viewer/dist/css/icons.css";
import "./perspective.css";
// A6.2: the token-only grid sheet text, adopted into each Datagrid shadow root (module-private, never exported).
import PERSPECTIVE_GRID_SHEET from "./perspective-grid.css?inline";

// Static imports: two same-origin asset URLs and the worker constructor only (A3.1). The worker
// is a separate same-origin chunk (never ?worker&inline, never a blob: or data: URL).
import VIEWER_WASM_URL from "@perspective-dev/viewer/dist/wasm/perspective-viewer.wasm?url";
import SERVER_WASM_URL from "@perspective-dev/server/dist/wasm/perspective-server.wasm?url";
import PerspectiveServerWorker from "@perspective-dev/client/dist/cdn/perspective-server.worker.js?worker";

export interface PerspectiveLease {
  readonly client: Client;
  /** A6.4: never settles while the worker lives; rejects once with the sticky Error("perspective engine stopped") if the
   *  worker is lost while this lease is held. release() and idle termination never settle it. */
  readonly lost: Promise<never>;
  /** Idempotent: only the first call gives the lease back. */
  release(): void;
}

/** perspective-viewer CSS custom properties mapped to UI 2.0 tokens (A6.2: panel --surface under a transparent header,
 *  20px rows, --line-soft row rules and hover rule, no zebra, --up/--down text; A6.3: interface font --font-ui).
 *  The header type, the hover fill and the selection are drawn by the A6.2 grid sheet, not by properties.
 *  Mirrors `perspective.css` (parity-tested); packs may also apply it through CSSOM `style.setProperty`.
 *  The one non-token value hides the viewer's own status bar (`#status_bar`). */
export const PERSPECTIVE_THEME: Readonly<Record<`--${string}`, `var(--${string})` | "none">> = Object.freeze({
  "--psp--background-color": "var(--surface)",
  "--psp--color": "var(--text)",
  "--psp-inactive--color": "var(--text-faint)",
  "--psp-inactive--border-color": "var(--line-soft)",
  "--psp-active--color": "var(--accent)",
  "--psp-datagrid--row--height": "var(--row-h)",
  "--psp-datagrid--hover--border-color": "var(--line-soft)",
  "--psp-datagrid--zebra--color": "var(--surface)",
  "--psp-datagrid--pos-cell--color": "var(--up)",
  "--psp-datagrid--neg-cell--color": "var(--down)",
  "--psp-button--font-family": "var(--font-ui)",
  "--psp-interface-monospace--font-family": "var(--font-ui)",
  "--psp-column-selector--font-size": "var(--fs-label)",
  "--psp-warning--color": "var(--warn)",
  "--psp-error--color": "var(--down)",
  "--psp-status-bar--display": "none",
});

/** Bounded worker start (round 2): a worker that never answers is a failure, not a slow machine. */
const ENGINE_START_TIMEOUT_MS = 30_000;
/** Idle window after the last release before the worker is terminated. */
const IDLE_TERMINATE_MS = 30_000;
/** A6.4 liveness probe: one round trip every 10 s while a lease is held; 30 s without a reply asks once more. */
const ENGINE_HEARTBEAT_MS = 10_000;
const ENGINE_HEARTBEAT_TIMEOUT_MS = 30_000;
const START_FAILED = "perspective engine failed to start";
const STOPPED = "perspective engine stopped";
const NOT_MOUNTED = "perspective viewer is not mounted";
const OTHER_LEASE = "perspective viewer belongs to another lease";

const log = getLogger("perspective");

type Psp = typeof import("@perspective-dev/client");

let registration: Promise<Psp> | null = null;
let starting: Promise<Client> | null = null;
let client: Client | null = null;
let failure: Error | null = null;
let refs = 0;
let idleTimer: ReturnType<typeof setTimeout> | null = null;
/** Removes the A6.4 loss listeners from the running worker; null while no worker runs. */
let unlisten: (() => void) | null = null;
/** The `lost` rejecters of every lease that is held (not released). */
const held = new Set<(err: Error) => void>();
let heartbeat: ReturnType<typeof setInterval> | null = null;

/** One liveness probe: the first request and, after a stall, its single confirmation request. */
interface Probe {
  readonly client: Client;
  cancelled: boolean;
  confirming: boolean;
  timer: ReturnType<typeof setTimeout> | null;
}
let probe: Probe | null = null;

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
  // A6.4: the engine's own loss listeners stay on this worker until it is idle-terminated or lost.
  const onLost = (): void => lose();
  w.addEventListener("error", onLost);
  w.addEventListener("messageerror", onLost);
  unlisten = () => {
    w.removeEventListener("error", onLost);
    w.removeEventListener("messageerror", onLost);
  };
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

/** Terminates a client; a throwing or rejecting terminate() is swallowed. */
function terminateQuietly(c: Client): void {
  void Promise.resolve()
    .then(() => c.terminate())
    .catch(() => undefined);
}

/** A probe's result counts only while it is the engine's live probe on the current client. */
function current(p: Probe): boolean {
  return !p.cancelled && probe === p && client === p.client;
}

function cancelProbe(): void {
  if (probe === null) return;
  probe.cancelled = true;
  if (probe.timer !== null) clearTimeout(probe.timer);
  probe = null;
}

/** Sends one get_hosted_table_names() round trip for `p`; a rejection or a throw is a loss. */
function ask(p: Probe, confirmation: boolean): void {
  let reply: Promise<unknown>;
  try {
    reply = Promise.resolve(p.client.get_hosted_table_names());
  } catch {
    lose();
    return;
  }
  reply.then(
    () => {
      // The confirmation decides once it is sent; an earlier stalled reply that arrives late changes nothing.
      if (!current(p) || p.confirming !== confirmation) return;
      cancelProbe();
    },
    () => {
      if (current(p)) lose();
    },
  );
}

function sendProbe(): void {
  if (probe !== null || client === null) return; // at most one probe in flight
  const p: Probe = { client, cancelled: false, confirming: false, timer: null };
  probe = p;
  p.timer = setTimeout(() => {
    if (!current(p)) return;
    // One stall is not a loss: confirm once, and only a confirmation that also stalls is a loss.
    p.confirming = true;
    p.timer = setTimeout(() => {
      if (current(p)) lose();
    }, ENGINE_HEARTBEAT_TIMEOUT_MS);
    ask(p, true);
  }, ENGINE_HEARTBEAT_TIMEOUT_MS);
  ask(p, false);
}

function startHeartbeat(): void {
  heartbeat ??= setInterval(sendProbe, ENGINE_HEARTBEAT_MS);
}

function stopHeartbeat(): void {
  if (heartbeat !== null) {
    clearInterval(heartbeat);
    heartbeat = null;
  }
  cancelProbe();
}

/** Stops watching the running worker: loss listeners, heartbeat and in-flight probe. */
function stopWatching(): void {
  unlisten?.();
  unlisten = null;
  stopHeartbeat();
}

/** A6.4: the running worker is lost. With leases held (or pending) the failure is sticky until reload;
 *  in the idle window it is an early idle termination. Never carries the event's or the vendor's text. */
function lose(): void {
  const lostClient = client;
  stopWatching();
  if (idleTimer !== null) {
    clearTimeout(idleTimer);
    idleTimer = null;
  }
  client = null;
  starting = null;
  if (lostClient !== null) terminateQuietly(lostClient);
  if (refs === 0) return;
  const stopped = new Error(STOPPED);
  failure = stopped;
  log.warn("engine lost", { stage: "running" });
  const rejecters = [...held];
  held.clear();
  for (const reject of rejecters) reject(stopped);
}

function scheduleIdleTermination(): void {
  idleTimer = setTimeout(() => {
    idleTimer = null;
    if (refs > 0 || client === null) return;
    const idle = client;
    stopWatching();
    client = null;
    starting = null;
    terminateQuietly(idle);
  }, IDLE_TERMINATE_MS);
}

function lease(leased: Client): PerspectiveLease {
  let released = false;
  let reject!: (err: Error) => void;
  const lost = new Promise<never>((_, r) => {
    reject = r;
  });
  lost.catch(() => undefined); // an unobserved lost raises no unhandledrejection
  held.add(reject);
  startHeartbeat();
  return {
    client: leased,
    lost,
    release(): void {
      if (released) return;
      released = true;
      held.delete(reject); // a released lease's lost never settles
      refs -= 1;
      if (refs === 0) {
        stopHeartbeat(); // no probe runs while no lease is held
        if (client !== null) scheduleIdleTermination();
      }
    },
  };
}

/** Lazily starts the single Perspective worker on the first acquire; ref-counted; terminates it
 *  (client.terminate()) 30 s after the last release. Never rejects silently: a start failure rejects
 *  every pending acquire with an Error whose message has no user data. After a loss (A6.4) every later
 *  acquire rejects with the same Error("perspective engine stopped") until reload. */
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
  return starting.then(
    (c) => {
      if (failure !== null) {
        // The worker was lost between the handshake and this lease: never lease a lost client.
        refs -= 1;
        throw failure;
      }
      return lease(c);
    },
    (err: unknown) => {
      refs -= 1;
      starting = null;
      throw err;
    },
  );
}

// --- Viewer lifecycle (A6.1) and grid sheet (A6.2) ---

/** Per viewer: the client it was loaded with and that load. A rejected load removes the entry. */
const loads = new WeakMap<HTMLPerspectiveViewerElement, { readonly client: Client; readonly loaded: Promise<void> }>();
const watched = new WeakSet<HTMLPerspectiveViewerElement>();
/** undefined: not built yet; null: the page has no constructable sheets (adoption does nothing). */
let gridSheet: CSSStyleSheet | null | undefined;

function sheet(): CSSStyleSheet | null {
  if (gridSheet === undefined) {
    gridSheet = null;
    const supported =
      typeof CSSStyleSheet === "function" &&
      typeof CSSStyleSheet.prototype.replaceSync === "function" &&
      typeof ShadowRoot === "function" &&
      "adoptedStyleSheets" in ShadowRoot.prototype;
    if (supported) {
      const built = new CSSStyleSheet();
      built.replaceSync(PERSPECTIVE_GRID_SHEET);
      gridSheet = built;
    }
  }
  return gridSheet;
}

/** Appends the grid sheet after the Datagrid's own sheets; idempotent per shadow root. */
function adoptGridSheet(node: Node, grid: CSSStyleSheet): void {
  if (!(node instanceof HTMLElement) || node.localName !== "perspective-viewer-datagrid") return;
  const root = node.shadowRoot;
  if (root === null || root.adoptedStyleSheets.includes(grid)) return;
  root.adoptedStyleSheets = [...root.adoptedStyleSheets, grid];
}

/** Viewers restyled when the appearance changes (theme switch, user colours, font roles). The Datagrid caches the
 *  colours it reads from the token properties, so a theme change asks every connected viewer to read them again. */
const restyled = new Set<HTMLPerspectiveViewerElement>();
let restyleListening = false;

function restyleViewers(): void {
  for (const viewer of Array.from(restyled)) {
    if (!viewer.isConnected) {
      restyled.delete(viewer);
      continue;
    }
    if (typeof viewer.restyleElement !== "function") continue;
    void Promise.resolve()
      .then(() => viewer.restyleElement())
      .catch(() => undefined); // a viewer mid-teardown has nothing to restyle
  }
}

function watchTheme(viewer: HTMLPerspectiveViewerElement): void {
  restyled.add(viewer);
  if (restyleListening || typeof document === "undefined") return;
  restyleListening = true;
  document.addEventListener("sentinel:themechange", restyleViewers);
}

/** First helper call for a viewer: adopt into the existing Datagrid children and watch for later ones. */
function watchGrids(viewer: HTMLPerspectiveViewerElement): void {
  if (watched.has(viewer)) return;
  watched.add(viewer);
  watchTheme(viewer);
  const grid = sheet();
  if (grid === null) return;
  for (const child of Array.from(viewer.children)) adoptGridSheet(child, grid);
  new MutationObserver((records) => {
    for (const record of records) for (const node of Array.from(record.addedNodes)) adoptGridSheet(node, grid);
  }).observe(viewer, { childList: true });
}

/** A6.1: the only way a pack loads and restores a <perspective-viewer>. Adopts the grid sheet, loads the lease's
 *  client once per viewer, then restore(config), flush() and resize(). resize() draws a viewer whose first draw the
 *  5.12.0 layout gate deferred; on a hidden or 0-size viewer it resolves and the viewer draws once shown.
 *  Errors from load/restore/flush/resize propagate and may carry vendor text: packs never render them. */
export async function restorePerspectiveViewer(
  viewer: HTMLPerspectiveViewerElement,
  lease: PerspectiveLease,
  config: ViewerConfigUpdate,
): Promise<void> {
  if (!viewer.isConnected) throw new Error(NOT_MOUNTED);
  let entry = loads.get(viewer);
  if (entry !== undefined && entry.client !== lease.client) throw new Error(OTHER_LEASE);
  watchGrids(viewer);
  if (entry === undefined) {
    const loaded = new Promise<void>((resolve) => resolve(viewer.load(lease.client)));
    const record = { client: lease.client, loaded };
    loads.set(viewer, record);
    loaded.catch(() => {
      if (loads.get(viewer) === record) loads.delete(viewer); // the next call loads again
    });
    entry = record;
  }
  await entry.loaded;
  await viewer.restore(config);
  await viewer.flush();
  await viewer.resize();
}

/** Test/telemetry hook: 1 while a worker is starting or running, else 0. */
export function perspectiveWorkerCount(): number {
  return starting !== null ? 1 : 0;
}
