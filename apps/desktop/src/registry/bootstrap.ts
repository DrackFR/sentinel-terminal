// Build-time optional module discovery. Wave 3 (src/ipc/index.ts) and Wave 4
// (src/widgets/index.ts) plug in with zero edits to shell/command-bar/registry/main:
//   - src/ipc/index.ts     exports `createDataHubClient(): DataHubClient`
//                          (or `dataHubClient`, or a default DataHubClient).
//   - src/widgets/index.ts exports `widgetRegistrations: readonly WidgetRegistration[]`
//                          (or `widgets`, or a default array).
// When absent, the mock DataHubClient and placeholder panels are used.
import { getLogger } from "../telemetry/logger";
import type { DataHubClient, WidgetRegistration } from "./contracts";
import { createMockDataHubClient } from "./mock-datahub";

const ipcModules = import.meta.glob("../ipc/index.ts", { eager: true });
const widgetModules = import.meta.glob("../widgets/index.ts", { eager: true });

const log = getLogger("registry");

export interface Registry {
  dataHub: DataHubClient;
  usingMockDataHub: boolean;
  widgets: readonly WidgetRegistration[];
  /** Finds a registered widget by canonical code or alias (case-insensitive). */
  findWidget(code: string): WidgetRegistration | undefined;
}

type Obj = Record<string, unknown>;

function isObj(v: unknown): v is Obj {
  return typeof v === "object" && v !== null;
}

function isDataHub(v: unknown): v is DataHubClient {
  return isObj(v) && typeof v["subscribeTopic"] === "function" && typeof v["queryArrowBatch"] === "function" && typeof v["executeControlCommand"] === "function";
}

function isRegistration(v: unknown): v is WidgetRegistration {
  return isObj(v) && Array.isArray(v["codes"]) && typeof v["mount"] === "function";
}

export function pickDataHub(modules: Readonly<Record<string, unknown>>): DataHubClient | undefined {
  for (const mod of Object.values(modules)) {
    if (!isObj(mod)) {
      continue;
    }
    const factory = mod["createDataHubClient"];
    if (typeof factory === "function") {
      const made: unknown = (factory as () => unknown)();
      if (isDataHub(made)) {
        return made;
      }
    }
    for (const candidate of [mod["dataHubClient"], mod["default"]]) {
      if (isDataHub(candidate)) {
        return candidate;
      }
    }
  }
  return undefined;
}

export function pickWidgets(modules: Readonly<Record<string, unknown>>): WidgetRegistration[] {
  const out: WidgetRegistration[] = [];
  for (const mod of Object.values(modules)) {
    if (!isObj(mod)) {
      continue;
    }
    for (const candidate of [mod["widgetRegistrations"], mod["widgets"], mod["default"]]) {
      if (Array.isArray(candidate)) {
        out.push(...candidate.filter(isRegistration));
      }
    }
  }
  return out;
}

export function buildRegistry(
  ipc: Readonly<Record<string, unknown>> = ipcModules,
  widgetMods: Readonly<Record<string, unknown>> = widgetModules,
): Registry {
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
    findWidget: (code) => byCode.get(code.toUpperCase()),
  };
}

export function bootstrapRegistry(): Registry {
  return buildRegistry();
}
