// Pre-M2.1 shim for GitHub issue #89 (SPEC-0020 Amendment A6). QM is written against the A6 engine
// API: `restorePerspectiveViewer(viewer, lease, config)` (A6.1) and `PerspectiveLease.lost` (A6.4).
// Both ship in SPEC-0020 Milestone M2.1, which is not on this branch yet. Every line of code below
// carries "// #89". Delete this file and import `restorePerspectiveViewer` (and read `lease.lost`)
// directly from ui/engines/perspective once M2.1 is on main (issue #89, SPEC-0020 A6).
// No code here or anywhere in QM calls a plugin's draw(); the stand-in never adopts or writes a style.
import type { PerspectiveLease } from "../../../ui/engines/perspective"; // #89
import { loadPerspectiveEngine } from "./engine"; // #89

/** The <perspective-viewer> methods the A6.1 lifecycle uses (load(client) only, never a Table). */
export interface RestorableViewer extends HTMLElement { // #89
  load(client: unknown): Promise<void>; // #89
  restore(config: object): Promise<void>; // #89
  flush(): Promise<void>; // #89
  resize(force?: boolean): Promise<void>; // #89
} // #89

type RestoreFn = (viewer: RestorableViewer, lease: PerspectiveLease, config: object) => Promise<void>; // #89

const loaded = new WeakMap<RestorableViewer, { readonly client: unknown; readonly loaded: Promise<void> }>(); // #89

/** The engine's helper when M2.1 exports it, else null. The module is read as a plain record, so the
 *  feature test type-checks before and after M2.1. */
async function engineRestore(): Promise<RestoreFn | null> { // #89
  const engineApi = (await loadPerspectiveEngine()) as unknown as Readonly<Record<string, unknown>>; // #89
  const fn = engineApi["restorePerspectiveViewer"]; // #89
  return typeof fn === "function" ? (fn as RestoreFn) : null; // #89
} // #89

/** Pre-M2.1 stand-in for the A6.1 steps 1, 2, 4 and 5 (step 3, the grid sheet, is engine-only). */
async function restoreLocally(viewer: RestorableViewer, lease: PerspectiveLease, config: object): Promise<void> { // #89
  if (!viewer.isConnected) throw new Error("perspective viewer is not mounted"); // #89
  let entry = loaded.get(viewer); // #89
  if (entry !== undefined && entry.client !== lease.client) throw new Error("perspective viewer belongs to another lease"); // #89
  if (entry === undefined) { // #89
    entry = { client: lease.client, loaded: viewer.load(lease.client) }; // #89
    loaded.set(viewer, entry); // #89
    const mine = entry; // #89
    mine.loaded.catch(() => (loaded.get(viewer) === mine ? loaded.delete(viewer) : false)); // #89
  } // #89
  await entry.loaded; // #89
  await viewer.restore(config); // #89
  await viewer.flush(); // #89
  await viewer.resize(); // #89
} // #89

/** A6.1: the only way QM loads and restores its viewer (first restore and every later one). */
export async function restoreViewer(viewer: RestorableViewer, lease: PerspectiveLease, config: object): Promise<void> { // #89
  const fn = await engineRestore(); // #89
  if (fn !== null) return fn(viewer, lease, config); // #89
  return restoreLocally(viewer, lease, config); // #89
} // #89

/** A6.4: the lease's `lost` promise when the engine provides it, else null (pre-M2.1 engine). */
export function leaseLost(lease: PerspectiveLease): Promise<never> | null { // #89
  const lost = (lease as unknown as { readonly lost?: unknown }).lost; // #89
  return lost instanceof Promise ? (lost as Promise<never>) : null; // #89
} // #89
