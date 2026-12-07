// Frozen Wave 3 / Wave 4 extension contracts (SPEC-0005 section 4.5).
// Do not change shapes here without an approved Spec amendment.
import type { FreshnessMeta } from "../shell/FreshnessBadge";

/** Request for a binary Arrow IPC batch (payloads above 1,000 rows never use JSON). */
export interface ArrowQueryRequest {
  topic: string;
  asOfDate?: string;
  knownAt?: string;
  limit?: number;
}

export interface DataHubClient {
  subscribeTopic(topic: string, onArrowBatch: (buffer: ArrayBuffer, meta: FreshnessMeta) => void): Promise<() => Promise<void>>;
  queryArrowBatch(request: ArrowQueryRequest): Promise<ArrayBuffer>;
  executeControlCommand<TRes>(name: string, payload: unknown): Promise<TRes>;
}

export interface WidgetMountContext {
  panelId: string;
  commandCode: string;
  canonicalFigi?: string;
  symbolDisplay?: string;
  modifier?: string;
  tickerGroup: string;
  dataHub: DataHubClient;
  onFreshnessChange: (meta: FreshnessMeta) => void;
  onNavigateSymbol: (figi: string, symbolDisplay: string) => void;
}

export interface WidgetRegistration {
  codes: readonly string[]; // e.g., ['G', 'GIP', 'GIP5']
  title: string;
  supportedAssetClasses: readonly string[];
  mount(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void };
}
