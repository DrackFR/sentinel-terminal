// Panel Host API (SPEC-0020 §4.6): the shell-to-widget channel. Widgets never import src/shell/**.
export interface FunctionTab {
  readonly id: string;
  readonly label: string;
  readonly disabled?: boolean;
}
export type ExportFormat = "csv" | "png";
export interface ExportResult {
  readonly filename: string;
  readonly mime: string;
  readonly data: Blob | string;
}
export interface PanelHelp {
  readonly summary: string;
  readonly sections?: readonly { title: string; body: string }[];
}
export interface PanelHost {
  readonly panelId: string;
  /** Restored from persistence. */
  readonly initialFunctionTab: string | undefined;
  setFunctionTabs(tabs: readonly FunctionTab[], activeId: string, onSelect: (id: string) => void): void;
  setActiveFunctionTab(id: string): void;
  clearFunctionTabs(): void;
  setExportHandler(handler: ((format: ExportFormat) => Promise<ExportResult>) | undefined, formats?: readonly ExportFormat[]): void;
  /** The renderer returns its dispose function. */
  setSettingsRenderer(render: ((container: HTMLElement) => () => void) | undefined): void;
  setHelp(help: PanelHelp | undefined): void;
  setTitleSuffix(text: string | undefined): void;
  setDemoData(on: boolean): void;
  setBusy(busy: boolean): void;
  /** "Refresh now" in the freshness popover; the widget re-requests through its DataHub topics (S4). */
  setRefreshHandler(handler: (() => Promise<void>) | undefined): void;
}

const hosts = new WeakMap<HTMLElement, PanelHost>();

/** The host the shell registered for this mount container, or undefined (e.g. widget unit tests). */
export function getPanelHost(container: HTMLElement): PanelHost | undefined {
  return hosts.get(container);
}

/** Shell-only. Returns an unregister function. */
export function registerPanelHost(container: HTMLElement, host: PanelHost): () => void {
  hosts.set(container, host);
  return () => {
    if (hosts.get(container) === host) hosts.delete(container);
  };
}

// Batch I (SNAP, XL): the CSV exporter of each mounted panel, by panel id, so a tools panel can take
// another panel's table. The shell keeps it in step with `setExportHandler`.
const csvExporters = new Map<string, () => Promise<ExportResult>>();

/** Shell-only: the panel's CSV exporter, or undefined to drop it. */
export function setPanelCsvExporter(panelId: string, exporter: (() => Promise<ExportResult>) | undefined): void {
  if (exporter === undefined) csvExporters.delete(panelId);
  else csvExporters.set(panelId, exporter);
}

/** The CSV exporter a mounted panel registered, if any. */
export function getPanelCsvExporter(panelId: string): (() => Promise<ExportResult>) | undefined {
  return csvExporters.get(panelId);
}
