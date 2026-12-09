// Output metadata helpers for the sample-app generators: the dim subtitle shown after each output
// title (`squant.subtitle`), the params a run chose itself (`squant.effective_params`), the query
// hash (always over the run's `as_of`) and the empty run of an `as_of` before an app's history.
import type { DotWidgetSpec } from "../../apps/contracts";
import { META } from "../../shared/wire";
import { buildArrow, utf8 } from "../arrow";
import type { DemoOutput, DemoRun } from "./types";
import { shortHash } from "./types";

export interface RunMeta {
  readonly asOf: string;
  readonly queryHash: string;
  readonly extra: Readonly<Record<string, string>>;
}

/**
 * Synthetic `squant.query_hash` of a run: the app, its query params and the run's `as_of` (a query
 * at another `as_of` is another query; SPEC-0015 §4.8).
 */
export function queryHash(app: string, asOf: string, parts: readonly unknown[] = []): string {
  return shortHash([app, ...parts.map(String), `as_of=${asOf}`].join("|"));
}

/** Base metadata of a run; `effective` lists the params the app picked because the request left them empty. */
export function runMeta(asOf: string, queryHashValue: string, effective?: Readonly<Record<string, string>>): RunMeta {
  return { asOf, queryHash: queryHashValue, extra: effective !== undefined && Object.keys(effective).length > 0 ? { [META.effective]: JSON.stringify(effective) } : {} };
}

/** The run metadata plus an output subtitle (and optional extra keys, e.g. `squant.max_known_at`). */
export function sub(m: RunMeta, subtitle: string, extra: Readonly<Record<string, string>> = {}): RunMeta {
  return { ...m, extra: { ...m.extra, [META.subtitle]: subtitle, ...extra } };
}

/** Every output of `spec` with zero rows (nothing of the app's history is visible at this `as_of`). */
export function emptyRun(spec: DotWidgetSpec, m: RunMeta, subtitle: string): DemoRun {
  const outputs: DemoOutput[] = spec.outputs.map((o) => ({ id: o.id, kind: o.kind, rows: 0, arrow: buildArrow({ note: utf8([]) }, sub(m, subtitle)) }));
  return { outputs };
}
