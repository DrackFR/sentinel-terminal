// Demo app generator contract (SPEC-0016 §4.13 (d), §4.15). One generator per app; each is a pure
// function of (params, seed) so outputs are byte-identical across runs with the same seed.
import type { AppOrigin, DotWidgetSpec, OutputKind } from "../../apps/contracts";

export const DEMO_BASE_SEED = 20261208;

export interface DemoOutput {
  readonly id: string;
  readonly kind: OutputKind;
  readonly arrow: ArrayBuffer;
  readonly rows: number;
}

export interface DemoRunContext {
  /** `DEMO_BASE_SEED + app_index` (§4.13). */
  readonly seed: number;
  /** Resolved run `as_of` (RFC 3339 UTC). */
  readonly asOf: string;
}

export interface DemoRun {
  readonly outputs: readonly DemoOutput[];
  /**
   * Optional progress script: `total` steps, `message(done, total)` (e.g. "37/50 completed").
   * The demo client emits one `studio.job.progress` event per step before `finished`.
   */
  readonly progress?: { readonly total: number; message(done: number, total: number): string };
}

export interface DemoAppDef {
  readonly spec: DotWidgetSpec;
  readonly version: string;
  readonly origin: AppOrigin;
  /** Index used for the seed (`DEMO_BASE_SEED + appIndex`); 1..7 for the samples, 0 for fixtures. */
  readonly appIndex: number;
  /** Template id (`factor-scoring`, …) for built-ins. */
  readonly templateId?: string;
  generate(params: Readonly<Record<string, unknown>>, ctx: DemoRunContext): DemoRun;
}

/** Reads a param with a typed fallback. */
export function param<T extends string | number | boolean>(params: Readonly<Record<string, unknown>>, id: string, fallback: T): T {
  const v = params[id];
  return typeof v === typeof fallback ? (v as T) : fallback;
}

/** Stable short hex hash (FNV-1a 32) used for synthetic `query_hash` values. */
export function shortHash(text: string): string {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i += 1) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, "0");
}
