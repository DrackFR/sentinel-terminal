// Lazy access to the shared Perspective engine (SPEC-0020 §4.15, M2.1 Amendment A6). The pack index is imported
// eagerly by registry/bootstrap.ts, so a static import would load the engine module (and its worker URL import)
// in every context that merely lists the packs. QM loads it on its first mount instead; a module load failure is
// handled exactly like an engine start failure ("Grid engine unavailable", A3.4). This is the only QM module that
// names the engine's A6.1 helper: QM loads and restores its viewer only through `restoreViewer` below.
import type { HTMLPerspectiveViewerElement, ViewerConfigUpdate } from "@perspective-dev/viewer";
import type { PerspectiveLease } from "../../../ui/engines/perspective";

export type PerspectiveEngine = typeof import("../../../ui/engines/perspective");

let engine: Promise<PerspectiveEngine> | null = null;

export function loadPerspectiveEngine(): Promise<PerspectiveEngine> {
  if (engine === null) {
    const loading = import("../../../ui/engines/perspective");
    engine = loading;
    // A failed load is not memoised, so a later mount (or a reload) can try again; nothing retries in a loop.
    loading.catch(() => {
      if (engine === loading) engine = null;
    });
  }
  return engine;
}

/** A6.1: loads (once per viewer) and restores `viewer` through the engine's `restorePerspectiveViewer`; the first
 *  restore and every later one. Its errors may carry vendor text and are never rendered. */
export async function restoreViewer(viewer: HTMLElement, lease: PerspectiveLease, config: object): Promise<void> {
  const api = await loadPerspectiveEngine();
  await api.restorePerspectiveViewer(viewer as HTMLPerspectiveViewerElement, lease, config as ViewerConfigUpdate);
}
