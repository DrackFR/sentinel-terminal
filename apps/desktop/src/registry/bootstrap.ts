// Build-time optional module discovery (Amendment A2). Wave 3 (src/ipc/index.ts)
// and Wave 4 (src/widgets/index.ts) plug in with zero edits to
// shell / command-bar / registry / main:
//   - src/ipc/index.ts     exports `createDataHubClient(): DataHubClient`
//   - src/widgets/index.ts exports `WIDGET_REGISTRATIONS: readonly WidgetRegistration[]`
// When a module is absent, or present without its expected export, the mock
// DataHubClient / placeholder panels are used (the latter case is reported
// through telemetry).
import { getLogger } from "../telemetry/logger";
import type { DataHubClient, WidgetRegistration } from "./contracts";
import { createMockDataHubClient } from "./mock-datahub";

const ipcModules: Record<string, unknown> = import.meta.glob("../ipc/index.ts", { eager: true });
const widgetModules: Record<string, unknown> = import.meta.glob("../widgets/index.ts", { eager: true });

const log = getLogger("registry");

/** Shape of a Vite `import.meta.glob(..., { eager: true })` result: path -> module namespace. */
export type ModuleMap = Readonly<Record<string, unknown>>;

export interface Registry {
  dataHub: DataHubClient;
  usingMockDataHub: boolean;
  widgets: readonly WidgetRegistration[];
  /** Finds a registered widget trying each code in order (e.g. invokedCode, then commandCode). */
  findWidget(...codes: string[]): WidgetRegistration | undefined;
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

export function pickWidgets(modules: ModuleMap): WidgetRegistration[] {
  const out: WidgetRegistration[] = [];
  for (const [path, mod] of Object.entries(modules)) {
    const list = isObj(mod) ? mod["WIDGET_REGISTRATIONS"] : undefined;
    if (!Array.isArray(list)) {
      log.warn("widgets module present but WIDGET_REGISTRATIONS export is missing; using placeholders", { module: path });
      continue;
    }
    for (const item of list as unknown[]) {
      if (isRegistration(item)) {
        out.push(item);
      } else {
        log.warn("ignoring invalid widget registration", { module: path });
      }
    }
  }
  return out;
}

export function buildRegistry(ipc: ModuleMap = ipcModules, widgetMods: ModuleMap = widgetModules): Registry {
  const real = pickDataHub(ipc);
  const widgets = pickWidgets(widgetMods);
  const byCode = new Map<string, WidgetRegistration>();
  for (const w of widgets) {
    for (const code of w.codes) {
      byCode.set(code.toUpperCase(), w);
    }
  }
  log.info("registry bootstrapped", { realDataHub: real !== undefined, widgets: widgets.length });
  return {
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
