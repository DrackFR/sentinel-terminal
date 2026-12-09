// The SQuant shell adapter (SPEC-0016 A1.1, owner decision GitHub issue 104). Studio will run as its own
// process, so exactly ONE module touches the hosting shell: this one. It wraps the registry's
// `WidgetMountContext` and the Panel Host API into `SquantShell`; every other module of the pack
// talks to `SquantShell` only. `__tests__/import-boundary.test.ts` enforces that no other module
// imports the Panel Host API or `registry/contracts` (the pack entry `index.ts` may import its
// types only).
import { type ExportFormat, type ExportResult, type FunctionTab, type PanelHelp, getPanelHost } from "../../../ui";
import type { WidgetMountContext } from "../../../registry/contracts";

export type { ExportFormat, ExportResult, FunctionTab, PanelHelp };

/** The shell's SQuant transport (SPEC-0015 M3 `ipc/squant`, absent until it merges). */
const ipcSquant: Readonly<Record<string, unknown>> = import.meta.glob("../../../ipc/squant/index.ts", { eager: true });

/** Module map of the shell's SQuant transport (empty while it is absent). */
export function hostSquantModules(): Readonly<Record<string, unknown>> {
  return ipcSquant;
}

/** The page query string (the demo flag `?demo=1`). */
export function hostPageSearch(): string {
  return typeof location !== "undefined" ? location.search : "";
}

/** The freshness record the shell's A/L/S/`*` badge shows (Rule D5). */
export type FreshnessMeta = Parameters<WidgetMountContext["onFreshnessChange"]>[0];

export interface SquantShell {
  readonly panelId: string;
  /** The code exactly as typed (e.g. `.FSCORE`). */
  readonly invokedCode: string;
  readonly commandCode: string;
  readonly modifier: string | undefined;
  readonly canonicalFigi: string | undefined;
  /**
   * True when a shell panel hosts this mount: function tabs, the demo chip, busy state, help and
   * export then live in the panel header. False in unit tests and for in-place overlays, where the
   * pack draws its own fallbacks.
   */
  readonly hosted: boolean;
  /** The function tab restored from persistence, if any. */
  readonly initialFunctionTab: string | undefined;
  setFunctionTabs(tabs: readonly FunctionTab[], activeId: string, onSelect: (id: string) => void): void;
  setActiveFunctionTab(id: string): void;
  clearFunctionTabs(): void;
  setHelp(help: PanelHelp | undefined): void;
  setTitleSuffix(text: string | undefined): void;
  setDemoData(on: boolean): void;
  setBusy(busy: boolean): void;
  setExportHandler(handler: ((format: ExportFormat) => Promise<ExportResult>) | undefined, formats?: readonly ExportFormat[]): void;
  /** Reports the freshness of what the panel shows (Rule D5). */
  reportFreshness(meta: FreshnessMeta): void;
  /** True when the shell can open a command in a new launchpad panel (SPEC-0011 C3). */
  readonly canOpenFunction: boolean;
  /** Opens `code` in a new launchpad panel; returns false when the shell cannot (see X-16-A1-6). */
  openFunction(code: string): boolean;
  /** An unhosted shell for an app shown in place inside this panel (QNT / WIDGETS overlays). */
  inPlace(code: string): SquantShell;
}

/** What an unhosted shell needs (tests, overlays). */
export interface DetachedShellInit {
  readonly panelId: string;
  readonly invokedCode: string;
  readonly commandCode?: string;
  readonly modifier?: string;
  readonly canonicalFigi?: string;
  readonly reportFreshness?: (meta: FreshnessMeta) => void;
  readonly openFunction?: (code: string) => void;
}

/** A shell with no panel host: every panel call is a no-op; freshness goes to `reportFreshness`. */
export function detachedShell(init: DetachedShellInit): SquantShell {
  const report = init.reportFreshness ?? ((): void => undefined);
  const open = init.openFunction;
  const shell: SquantShell = {
    panelId: init.panelId,
    invokedCode: init.invokedCode,
    commandCode: init.commandCode ?? init.invokedCode,
    modifier: init.modifier,
    canonicalFigi: init.canonicalFigi,
    hosted: false,
    initialFunctionTab: undefined,
    setFunctionTabs: () => undefined,
    setActiveFunctionTab: () => undefined,
    clearFunctionTabs: () => undefined,
    setHelp: () => undefined,
    setTitleSuffix: () => undefined,
    setDemoData: () => undefined,
    setBusy: () => undefined,
    setExportHandler: () => undefined,
    reportFreshness: (m) => report(m),
    canOpenFunction: open !== undefined,
    openFunction: (code) => {
      if (open === undefined) return false;
      open(code);
      return true;
    },
    inPlace: (code) => {
      const { modifier: _ignored, ...rest } = init;
      return detachedShell({ ...rest, invokedCode: code, commandCode: code, panelId: `${init.panelId}:${code}` });
    },
  };
  return shell;
}

/** Adapts the registry mount context and the Panel Host registered for `container`. */
export function adaptShell(container: HTMLElement, ctx: WidgetMountContext): SquantShell {
  const host = getPanelHost(container);
  const openFn = ctx.openFunction?.bind(ctx);
  const base: DetachedShellInit = {
    panelId: ctx.panelId,
    invokedCode: ctx.invokedCode,
    commandCode: ctx.commandCode,
    ...(ctx.modifier !== undefined ? { modifier: ctx.modifier } : {}),
    ...(ctx.canonicalFigi !== undefined ? { canonicalFigi: ctx.canonicalFigi } : {}),
    reportFreshness: (m) => ctx.onFreshnessChange(m),
    ...(openFn !== undefined ? { openFunction: (code: string) => openFn(code) } : {}),
  };
  if (host === undefined) return detachedShell(base);
  const detached = detachedShell(base);
  return {
    ...detached,
    hosted: true,
    initialFunctionTab: host.initialFunctionTab,
    setFunctionTabs: (tabs, active, onSelect) => host.setFunctionTabs(tabs, active, onSelect),
    setActiveFunctionTab: (id) => host.setActiveFunctionTab(id),
    clearFunctionTabs: () => host.clearFunctionTabs(),
    setHelp: (h) => host.setHelp(h),
    setTitleSuffix: (t) => host.setTitleSuffix(t),
    setDemoData: (on) => host.setDemoData(on),
    setBusy: (b) => host.setBusy(b),
    setExportHandler: (h, f) => host.setExportHandler(h, f),
  };
}
