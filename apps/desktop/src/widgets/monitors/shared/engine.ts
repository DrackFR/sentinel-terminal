// Lazy access to the shared Perspective engine (SPEC-0020 §4.15, M2.1 Amendment A6), as the core pack does:
// the pack index is imported eagerly by registry/bootstrap.ts, so the engine module (and its worker URL
// import) loads on the first grid mount only. A module load failure is handled exactly like an engine start
// failure ("Grid engine unavailable", SPEC-0021 A1.4). Viewers are loaded and restored only through the
// engine's A6.1 helper, reached through `restoreViewer` below.
import type { HTMLPerspectiveViewerElement, ViewerConfigUpdate } from "@perspective-dev/viewer";
import type { PerspectiveLease } from "../../../ui/engines/perspective";

export type PerspectiveEngine = typeof import("../../../ui/engines/perspective");

let engine: Promise<PerspectiveEngine> | null = null;

export function loadPerspectiveEngine(): Promise<PerspectiveEngine> {
  if (engine === null) {
    const loading = import("../../../ui/engines/perspective");
    engine = loading;
    // A failed load is not memoised, so a later mount can try again; nothing retries in a loop.
    loading.catch(() => {
      if (engine === loading) engine = null;
    });
  }
  return engine;
}

/** A6.1: loads (once per viewer) and restores `viewer` through the engine's `restorePerspectiveViewer`. */
export async function restoreViewer(viewer: HTMLElement, lease: PerspectiveLease, config: object): Promise<void> {
  const api = await loadPerspectiveEngine();
  await api.restorePerspectiveViewer(viewer as HTMLPerspectiveViewerElement, lease, config as ViewerConfigUpdate);
}
