// Registry of demo apps served by the demo client (`studio.app.list/describe/run/output`).
import { BONDRV_APP } from "./bondrv";
import { EARNMON_APP } from "./earnmon";
import { ECODASH_APP } from "./ecodash";
import { EQRV_APP } from "./eqrv";
import { FSCORE_APP } from "./fscore";
import { OSCBT_APP } from "./oscbt";
import { TECHA_APP } from "./techa";
import type { DemoAppDef } from "./types";
import { VOLARB_APP } from "./volarb";

/** Built-ins in §4.12 card order, then fixture user apps. */
export const DEMO_APPS: readonly DemoAppDef[] = [FSCORE_APP, OSCBT_APP, BONDRV_APP, EQRV_APP, ECODASH_APP, TECHA_APP, EARNMON_APP, VOLARB_APP];

export const BUILTIN_CODES: readonly string[] = DEMO_APPS.filter((a) => a.origin === "builtin").map((a) => `.${a.spec.name}`);

export function findDemoApp(name: string): DemoAppDef | undefined {
  const n = name.replace(/^\./, "").toUpperCase();
  return DEMO_APPS.find((a) => a.spec.name === n);
}

export { DEMO_BASE_SEED, type DemoAppDef, type DemoOutput, type DemoRun, type DemoRunContext } from "./types";
