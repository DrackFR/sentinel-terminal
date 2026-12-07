// Frozen Wave 3 / Wave 4 extension contracts (SPEC-0005 section 4.5 + Amendment A2).
// Do not change shapes here without an approved Spec amendment.
import type { FreshnessMeta } from "../shell/FreshnessBadge";

export type PriceAdjustmentMode = 'Raw' | 'SplitAdjusted' | 'TotalReturn';
export interface OhlcvArrowQuery { readonly kind: 'ohlcv'; readonly figi: string; readonly startNs: bigint; readonly endNs: bigint; readonly mode: PriceAdjustmentMode; readonly asOfUtc: string; }
export interface MacroPitArrowQuery { readonly kind: 'macro_pit'; readonly seriesId: string; readonly asOfUtc: string; readonly includePreliminary: boolean; }
export type ArrowQueryRequest = OhlcvArrowQuery | MacroPitArrowQuery;

export interface DataHubClient {
  subscribeTopic(topic: string, onArrowBatch: (buffer: ArrayBuffer, meta: FreshnessMeta) => void): Promise<() => Promise<void>>;
  queryArrowBatch(request: ArrowQueryRequest): Promise<ArrayBuffer>;
  executeControlCommand<TRes>(name: string, payload: unknown): Promise<TRes>;
}

export interface WidgetMountContext {
  panelId: string;
  commandCode: string; // canonical code (e.g. GIP)
  invokedCode: string; // code exactly as typed, alias preserved (e.g. GIP5)
  canonicalFigi?: string;
  symbolDisplay?: string;
  modifier?: string;
  tickerGroup: string;
  dataHub: DataHubClient;
  onFreshnessChange: (meta: FreshnessMeta) => void;
  onNavigateSymbol: (figi: string, symbolDisplay: string) => void;
}

// Live identity resolution (SPEC-0011 §4.5, Rule D1). Additive: the SPEC-0006 ipc module may
// export `resolveIdentity: ResolveIdentityFn`; a resolved identity is applied to the panel
// without an undo entry.
export interface IdentityQuery { readonly symbol: string; readonly exchange?: string; readonly assetClass?: string; }
export interface CanonicalIdentity {
  readonly figi: string;
  readonly symbolDisplay: string;
  readonly exchange?: string;
  readonly assetClass?: string;
  readonly resolution: 'canonical_input' | 'deterministic_verified';
}
export type ResolveIdentityFn = (query: IdentityQuery) => Promise<CanonicalIdentity | undefined>;

export interface WidgetRegistration {
  codes: readonly string[]; // e.g., ['G', 'GIP', 'GIP5']
  title: string;
  supportedAssetClasses: readonly string[];
  mount(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void };
}
