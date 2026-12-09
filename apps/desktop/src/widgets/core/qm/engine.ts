// Lazy access to the shared Perspective engine (SPEC-0020 §4.15). The pack index is imported eagerly by
// registry/bootstrap.ts, so a static import would load the engine module (and its worker URL import) in
// every context that merely lists the packs. QM loads it on its first mount instead; a module load
// failure is handled exactly like an engine start failure ("Grid engine unavailable", A3.4).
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
