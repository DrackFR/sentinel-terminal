// Output metadata helpers for the sample-app generators: the dim subtitle shown after each output
// title (`squant.subtitle`) and the params a run chose itself (`squant.effective_params`).
import { META } from "../../apps/contracts";

export interface RunMeta {
  readonly asOf: string;
  readonly queryHash: string;
  readonly extra: Readonly<Record<string, string>>;
}

/** Base metadata of a run; `effective` lists the params the app picked because the request left them empty. */
export function runMeta(asOf: string, queryHash: string, effective?: Readonly<Record<string, string>>): RunMeta {
  return { asOf, queryHash, extra: effective !== undefined && Object.keys(effective).length > 0 ? { [META.effective]: JSON.stringify(effective) } : {} };
}

/** The run metadata plus an output subtitle (and optional extra keys, e.g. `squant.max_known_at`). */
export function sub(m: RunMeta, subtitle: string, extra: Readonly<Record<string, string>> = {}): RunMeta {
  return { ...m, extra: { ...m.extra, [META.subtitle]: subtitle, ...extra } };
}
