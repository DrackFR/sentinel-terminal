// Renderer lookup (SPEC-0016 §4.5): this pack's renderers plus SPEC-0017's optional
// `../analytics/renderers.ts` export `OUTPUT_RENDERERS` (Scatter, Heatmap, Histogram, BoxPlot).
// A kind with no renderer shows "renderer unavailable · N rows" in the host.
import type { OutputKind, OutputRenderer } from "./contracts";
import { PACK_RENDERERS } from "./renderers/index";

const analytics: Readonly<Record<string, unknown>> = import.meta.glob("../analytics/renderers.ts", { eager: true });

function isRenderer(v: unknown): v is OutputRenderer {
  return typeof v === "object" && v !== null && typeof (v as OutputRenderer).kind === "string" && typeof (v as OutputRenderer).render === "function";
}

/** Analytics renderers found in a module map (exported for tests). */
export function analyticsRenderers(modules: Readonly<Record<string, unknown>>): OutputRenderer[] {
  const out: OutputRenderer[] = [];
  for (const mod of Object.values(modules)) {
    const list = typeof mod === "object" && mod !== null ? (mod as Record<string, unknown>)["OUTPUT_RENDERERS"] : undefined;
    if (Array.isArray(list)) for (const r of list) if (isRenderer(r)) out.push(r);
  }
  return out;
}

export function buildRendererMap(extra: readonly OutputRenderer[] = analyticsRenderers(analytics)): ReadonlyMap<OutputKind, OutputRenderer> {
  const map = new Map<OutputKind, OutputRenderer>();
  for (const r of extra) map.set(r.kind, r);
  // The pack's own renderers win for the kinds this Spec owns.
  for (const r of PACK_RENDERERS) map.set(r.kind, r);
  return map;
}

let cached: ReadonlyMap<OutputKind, OutputRenderer> | undefined;

export function findRenderer(kind: OutputKind): OutputRenderer | undefined {
  cached ??= buildRendererMap();
  return cached.get(kind);
}
