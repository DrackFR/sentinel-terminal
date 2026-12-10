// Frozen Wave 3 / Wave 4 extension contracts (SPEC-0005 section 4.5 + Amendment A2).
// Do not change shapes here without an approved Spec amendment.
import type { FreshnessMeta } from "../shell/FreshnessBadge";

export type PriceAdjustmentMode = 'Raw' | 'SplitAdjusted' | 'TotalReturn';
export type OhlcvInterval = '1m' | '5m' | '15m' | '30m' | '1h' | '4h' | '1d' | '1w' | '1mo';
export interface OhlcvArrowQuery { readonly kind: 'ohlcv'; readonly figi: string; readonly startNs: bigint; readonly endNs: bigint; readonly mode: PriceAdjustmentMode; readonly asOfUtc: string; readonly interval?: OhlcvInterval; /** C2 intraday: the listing the host verifies against `figi` (D1). */ readonly listing?: { readonly ticker: string; readonly exchange: string }; }
export interface MacroPitArrowQuery { readonly kind: 'macro_pit'; readonly seriesId: string; readonly asOfUtc: string; readonly includePreliminary: boolean; }
export interface DatasetArrowQuery {
  readonly kind: 'dataset';
  readonly dataset: string;
  readonly key: string;
  readonly params: Readonly<Record<string, string>>;
  readonly asOfUtc: string;
}
export interface AnalyticsArrowQuery {
  readonly kind: 'analytics';
  readonly op: string;
  readonly args: Readonly<Record<string, unknown>>;
  readonly asOfUtc: string;
}
export interface SquantOpArrowQuery {
  readonly kind: 'squant_op';
  readonly op: string;
  readonly payloadJson: string;
}
export type ArrowQueryRequest = OhlcvArrowQuery | MacroPitArrowQuery | DatasetArrowQuery | AnalyticsArrowQuery | SquantOpArrowQuery;

export interface DataHubClient {
  subscribeTopic(topic: string, onArrowBatch: (buffer: ArrayBuffer, meta: FreshnessMeta) => void): Promise<() => Promise<void>>;
  queryArrowBatch(request: ArrowQueryRequest): Promise<ArrayBuffer>;
  executeControlCommand<TRes>(name: string, payload: unknown): Promise<TRes>;
}

// Wave 4 pre-flight additive contracts (SPEC-0011 §4.8.2 C3-C5, §4.8.5).
export interface OpenFunctionTarget {
  readonly figi?: string;
  readonly symbolDisplay?: string;
  readonly modifier?: string;
}
export interface UserStateStore {
  get(ns: string, key: string): Promise<string | undefined>;
  put(ns: string, key: string, json: string): Promise<void>;
  delete(ns: string, key: string): Promise<void>;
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
  openFunction?(code: string, target?: OpenFunctionTarget): void; // C3
  userState?: UserStateStore; // C4 (SQLite StateStore)
  resolveIdentity?: ResolveIdentityFn; // C5
  openExternalUrl?(url: string): void; // C5, https only
  requestMaximize?(): void; // C5
  /** A typed symbol without a FIGI: `resolving` while the live lookup runs, `unresolved` when no
   *  listing matched. Absent when the panel has a FIGI or no symbol (live QA pass A). */
  identityStatus?: "resolving" | "unresolved";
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
  readonly lei?: string;
  readonly openDataId?: string;
}
export type ResolveIdentityFn = (query: IdentityQuery) => Promise<CanonicalIdentity | undefined>;

export interface QuoteListDocV1 {
  readonly v: 1;
  readonly name: string;
  readonly items: readonly { readonly figi: string; readonly symbol: string }[];
  readonly cols: readonly string[] | null;
}

export interface WidgetRegistration {
  codes: readonly string[]; // e.g., ['G', 'GIP', 'GIP5']
  title: string;
  supportedAssetClasses: readonly string[];
  /** `false` for a panel with no market-data feed (settings, vault): the shell shows no freshness
   *  badge in its header (D5 badges tag data surfaces only). Absent means the panel has a feed. */
  dataFeed?: boolean;
  /** `"eod"` for a panel fed by end-of-day or filing data, never a live-quote stream (DES, FA,
   *  MECO, ECAL): the shell shows no badge until the widget reports one, so the pending `STALE`
   *  placeholder never appears; the widget reports `*` (D5). Absent means `"live"`. */
  freshnessMode?: "live" | "eod";
  mount(container: HTMLElement, ctx: WidgetMountContext): { unmount(): void; setVisible(visible: boolean): void };
}
