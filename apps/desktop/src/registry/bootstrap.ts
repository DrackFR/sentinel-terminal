// Build-time optional module discovery (Amendment A2). Wave 3 (src/ipc/index.ts)
// and Wave 4 (src/widgets/index.ts, src/widgets/<pack>/index.ts) plug in with zero
// edits to shell / command-bar / registry / main:
//   - src/ipc/index.ts     exports `createDataHubClient(): DataHubClient` and, optionally,
//                          `resolveIdentity: ResolveIdentityFn` (SPEC-0011 §4.5)
//   - src/widgets/index.ts and every src/widgets/<pack>/index.ts export
//                          `WIDGET_REGISTRATIONS: readonly WidgetRegistration[]`
// When a module is absent, or present without its expected export, the mock
// DataHubClient / placeholder panels are used (the latter case is reported
// through telemetry).
import { getLogger } from "../telemetry/logger";
import type { DataHubClient, ResolveIdentityFn, WidgetRegistration } from "./contracts";
import { createMockDataHubClient } from "./mock-datahub";

const ipcModules: Record<string, unknown> = import.meta.glob("../ipc/index.ts", { eager: true });
// Widget packs (SPEC-0011 A1): each parallel widget Spec owns its own `widgets/<pack>/index.ts`,
// so no shared file is edited. Same matched set as one array glob over both patterns.
const widgetModules: Record<string, unknown> = {
  ...import.meta.glob("../widgets/index.ts", { eager: true }),
  ...import.meta.glob("../widgets/*/index.ts", { eager: true }),
};

const log = getLogger("registry");

/** Shape of a Vite `import.meta.glob(..., { eager: true })` result: path -> module namespace. */
export type ModuleMap = Readonly<Record<string, unknown>>;

export interface Registry {
  dataHub: DataHubClient;
  usingMockDataHub: boolean;
  widgets: readonly WidgetRegistration[];
  /** Finds a registered widget trying each code in order (e.g. invokedCode, then commandCode). */
  findWidget(...codes: string[]): WidgetRegistration | undefined;
  /** Live identity resolution; set only when a real DataHub was picked and it exports one. */
  resolveIdentity?: ResolveIdentityFn;
}

type Obj = Record<string, unknown>;

function isObj(v: unknown): v is Obj {
  return typeof v === "object" && v !== null;
}

function isDataHub(v: unknown): v is DataHubClient {
  return (
    isObj(v) &&
    typeof v["subscribeTopic"] === "function" &&
    typeof v["queryArrowBatch"] === "function" &&
    typeof v["executeControlCommand"] === "function"
  );
}

function isRegistration(v: unknown): v is WidgetRegistration {
  return (
    isObj(v) &&
    Array.isArray(v["codes"]) &&
    (v["codes"] as unknown[]).every((c) => typeof c === "string") &&
    typeof v["mount"] === "function"
  );
}

export function pickDataHub(modules: ModuleMap): DataHubClient | undefined {
  for (const [path, mod] of Object.entries(modules)) {
    const factory = isObj(mod) ? mod["createDataHubClient"] : undefined;
    if (typeof factory !== "function") {
      log.warn("ipc module present but createDataHubClient export is missing; using mock DataHubClient", { module: path });
      continue;
    }
    try {
      const made: unknown = (factory as () => unknown)();
      if (isDataHub(made)) {
        return made;
      }
      log.warn("createDataHubClient returned an invalid DataHubClient; using mock", { module: path });
    } catch {
      log.warn("createDataHubClient threw; using mock DataHubClient", { module: path });
    }
  }
  return undefined;
}

/**
 * Reads the optional `resolveIdentity` export of the ipc module. An absent export is
 * silent; a present non-function export is reported once and ignored.
 */
export function pickIdentityResolver(modules: ModuleMap): ResolveIdentityFn | undefined {
  for (const [path, mod] of Object.entries(modules)) {
    const fn = isObj(mod) ? mod["resolveIdentity"] : undefined;
    if (fn === undefined) {
      continue;
    }
    if (typeof fn !== "function") {
      log.warn("ipc module resolveIdentity export is not a function; identity resolution disabled", { module: path });
      continue;
    }
    return fn as ResolveIdentityFn;
  }
  return undefined;
}

interface WidgetIndex {
  widgets: WidgetRegistration[];
  byCode: Map<string, WidgetRegistration>;
}

/**
 * Concatenates the `WIDGET_REGISTRATIONS` of every module in ascending path order
 * (deterministic). Inside one module a later registration may take over a code (the
 * historical single-file rule); across modules the first module to claim a code keeps
 * it, and each later claim is ignored with one `duplicate widget code ignored` warning.
 */
function indexWidgets(modules: ModuleMap): WidgetIndex {
  const widgets: WidgetRegistration[] = [];
  const byCode = new Map<string, WidgetRegistration>();
  const paths = Object.keys(modules).sort((a, b) => (a < b ? -1 : a > b ? 1 : 0));
  for (const path of paths) {
    const mod = modules[path];
    const list = isObj(mod) ? mod["WIDGET_REGISTRATIONS"] : undefined;
    if (!Array.isArray(list)) {
      log.warn("widgets module present but WIDGET_REGISTRATIONS export is missing; using placeholders", { module: path });
      continue;
    }
    const local = new Map<string, WidgetRegistration>();
    for (const item of list as unknown[]) {
      if (isRegistration(item)) {
        widgets.push(item);
        for (const code of item.codes) {
          local.set(code.toUpperCase(), item);
        }
      } else {
        log.warn("ignoring invalid widget registration", { module: path });
      }
    }
    for (const [code, item] of local) {
      if (byCode.has(code)) {
        log.warn("duplicate widget code ignored", { code, module: path });
      } else {
        byCode.set(code, item);
      }
    }
  }
  return { widgets, byCode };
}

export function pickWidgets(modules: ModuleMap): WidgetRegistration[] {
  return indexWidgets(modules).widgets;
}

export function buildRegistry(ipc: ModuleMap = ipcModules, widgetMods: ModuleMap = widgetModules): Registry {
  const real = pickDataHub(ipc);
  const { widgets, byCode } = indexWidgets(widgetMods);
  log.info("registry bootstrapped", { realDataHub: real !== undefined, widgets: widgets.length });
  // Live identity resolution is wired only next to a real DataHub (never on the mock path).
  const resolveIdentity = real !== undefined ? pickIdentityResolver(ipc) : undefined;
  return {
    ...(resolveIdentity !== undefined ? { resolveIdentity } : {}),
    dataHub: real ?? createMockDataHubClient(),
    usingMockDataHub: real === undefined,
    widgets,
    findWidget(...codes) {
      for (const code of codes) {
        const hit = byCode.get(code.toUpperCase());
        if (hit !== undefined) {
          return hit;
        }
      }
      return undefined;
    },
  };
}

export function bootstrapRegistry(): Registry {
  return buildRegistry();
}
