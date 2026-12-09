// Renderer contract (frozen, SPEC-0016 §4.5) and the JSON shape of SPEC-0009 §4.11 `DotWidgetSpec`
// as serialized by serde (externally tagged enums, snake_case fields; A2 fields optional).

export type OutputKind =
  | "Table"
  | "TimeSeries"
  | "Scatter"
  | "Heatmap"
  | "Histogram"
  | "BoxPlot"
  | "Kpi"
  | "Text"
  | "Bar"
  | "Line"
  | "Radar"
  | "Choropleth";
export interface OutputSelection {
  readonly key: string;
}
export interface OutputRendererHandle {
  update(arrow: ArrayBuffer): void;
  setVisible(visible: boolean): void;
  dispose(): void;
}
export interface OutputRenderer {
  readonly kind: OutputKind;
  render(
    container: HTMLElement,
    arrow: ArrayBuffer,
    options: Readonly<Record<string, unknown>>,
    onSelect?: (s: OutputSelection) => void,
  ): OutputRendererHandle;
}

// ---- DotWidgetSpec (SPEC-0009 §4.11, serde JSON) ----

export type ParamKind =
  | { readonly Text: { readonly max_len: number } }
  | { readonly Number: { readonly min: number | null; readonly max: number | null; readonly step: number | null } }
  | { readonly Integer: { readonly min: number | null; readonly max: number | null } }
  | "Bool"
  | "Date"
  | "Timestamp"
  | { readonly Enum: { readonly choices: readonly string[] } }
  | "Figi"
  | "Universe"
  | "AsOf";

export interface ParamSpec {
  readonly id: string;
  readonly label: string;
  readonly kind: ParamKind;
  /** JSON text of the default value, e.g. `"\"6M\""`, `"0.25"`, `"true"`. */
  readonly default_json: string | null;
  readonly required: boolean;
  /** Accordion section title in the control bar; absent/null = top row. */
  readonly group?: string | null;
}

export interface OutputSpec {
  readonly id: string;
  readonly kind: OutputKind;
  readonly title?: string | null;
  /** Outputs sharing a tab label render in one function tab; absent/null = main view. */
  readonly tab?: string | null;
  /** A row/cell/point click sets this param to the clicked key and re-runs the app. */
  readonly select_param?: string | null;
}

export type RefreshPolicy = "Manual" | "OnParamChange" | { readonly IntervalSeconds: number };

export interface DotWidgetSpec {
  readonly name: string;
  readonly title: string;
  readonly params: readonly ParamSpec[];
  readonly outputs: readonly OutputSpec[];
  readonly refresh: RefreshPolicy;
  readonly run_label?: string | null;
}

// ---- studio.app.* DTOs (control plane JSON; rows travel only as Arrow) ----

export type AppKind = "dot" | "notebook";
export type AppOrigin = "local" | "imported" | "builtin";
export type SignatureState = "trusted" | "unknown signer" | "unsigned";

export interface AppSummary {
  readonly name: string;
  readonly title: string;
  readonly version: string;
  readonly kind: AppKind;
  readonly origin: AppOrigin;
  readonly pit: "guaranteed" | "unverified";
  readonly signature: SignatureState;
  readonly versions: readonly string[];
  readonly last_run: string | null;
  readonly schedule: string | null;
  readonly hidden: boolean;
}

export interface AppDescription extends AppSummary {
  readonly commit: string;
  readonly env_fingerprint: string;
  readonly spec: DotWidgetSpec;
}

/** `studio.app.run` payload. `as_of` is "now" or an RFC 3339 UTC instant (Rule D3). */
export interface AppRunRequest {
  readonly name: string;
  readonly version?: string;
  readonly params: Readonly<Record<string, unknown>>;
  readonly as_of: string;
}

export interface AppRunStarted {
  readonly run_id: string;
}

export interface JobProgress {
  readonly run_id: string;
  readonly done: number;
  readonly total: number;
  readonly message: string;
}

export interface JobOutputInfo {
  readonly id: string;
  readonly kind: OutputKind;
  readonly rows: number;
}

export interface JobFinished {
  readonly run_id: string;
  readonly status: "ok" | "error" | "cancelled";
  readonly outputs: readonly JobOutputInfo[];
  readonly error?: string;
}

// Metadata keys and job topics live in `shared/wire.ts` (readable from every folder of the pack);
// they are part of this frozen contract and re-exported here.
export { JOB_TOPICS, META, META_MAX_BYTES } from "../shared/wire";

// ---- Render options per kind (SPEC-0016 §4.5, A1.1 P-1; frozen with the contract) ----
// The keys each renderer accepts from the spec `options` and the `squant.render` metadata. Unknown
// keys and values of the wrong type are ignored. `color` and `tone` values are TOKEN NAMES (e.g.
// "accent", "up", "series-2"), never CSS colour literals.

/** Value formats of the chart renderers (axes, tooltips, tags). */
export const CHART_FORMATS = ["pct", "pct1", "spct", "num", "num0", "num1", "num2", "int", "bp", "x", "compact", "signed", "date"] as const;
export type ChartFormat = (typeof CHART_FORMATS)[number];
/** Cell formats of the `Table` renderer. */
export const TABLE_FORMATS = ["num", "num0", "num1", "num2", "num3", "pct", "pct1", "spct", "spct1", "signed", "signed1", "date", "text"] as const;
export type TableFormat = (typeof TABLE_FORMATS)[number];
/** Tone token names usable by `tone` / `tones` options. */
export const TONE_TOKENS = ["up", "down", "accent", "warn", "neutral", "muted"] as const;
export type ToneToken = (typeof TONE_TOKENS)[number];
/** Colour token names usable by a `color` option (closed list; never a CSS colour literal). */
export const COLOR_TOKENS = ["series-1", "series-2", "series-3", "series-4", "series-5", "series-6", "series-7", "series-8", "accent", "up", "down", "text-muted", "text-ghost"] as const;
export type ColorToken = (typeof COLOR_TOKENS)[number];
/** Line patterns (distinguish series without relying on colour). */
export const DASH_STYLES = ["solid", "dashed", "dotted"] as const;
export type DashStyle = (typeof DASH_STYLES)[number];

export interface TableColumnOptions {
  readonly label?: string;
  readonly format?: TableFormat;
  readonly hidden?: boolean;
  /** Grid track: `88px`, `12%`, `1.3fr`, `minmax(0, 1.3fr)` or `auto`. */
  readonly width?: string;
  /** Up/down text by sign (and up/down fills on a diverging `bar`; without it a bar is neutral). */
  readonly tone?: "signed";
  /** Tone by cell text, e.g. `{ "Bullish": "up" }`. */
  readonly tones?: Readonly<Record<string, ToneToken>>;
  readonly bar?: boolean | { readonly min?: number; readonly max?: number; readonly diverging?: boolean };
}
export interface TableRenderOptions {
  readonly columns?: Readonly<Record<string, TableColumnOptions>>;
  readonly heat?: { readonly columns: readonly string[]; readonly scale?: "diverging" | "sequential"; readonly range?: number; readonly mid?: number };
  readonly matrix?: boolean;
  /** Compact line chart of the rows above the table (value format: the first series' column `format`). */
  readonly chart?: { readonly x: string; readonly series: readonly LineSeriesOptions[] };
  readonly selected?: string;
  readonly size?: "xs";
}

export interface TimeSeriesSeriesOptions {
  readonly column: string;
  readonly label?: string;
  readonly type?: "line" | "area" | "candle" | "histogram" | "band";
  readonly pane?: 0 | 1 | 2;
  readonly color?: ColorToken;
  readonly dash?: DashStyle;
  /** `band`: the column of the lower edge. */
  readonly lower?: string;
  /** `histogram`: up/down colour by sign. */
  readonly signed?: boolean;
  readonly format?: ChartFormat;
}
export interface TimeSeriesRenderOptions {
  readonly series?: readonly TimeSeriesSeriesOptions[];
  readonly candle?: { readonly open: string; readonly high: string; readonly low: string; readonly close: string };
  readonly format?: ChartFormat;
  /** Utf8 column with "entry" / "exit" / "". */
  readonly markers?: { readonly column: string };
  readonly guides?: readonly { readonly value: number; readonly pane?: 0 | 1 | 2; readonly tone?: ToneToken; readonly label?: string }[];
  /** Crosshair / visible-range group shared with the app's other charts. */
  readonly sync?: string;
}

export interface CategorySeriesOptions {
  readonly column: string;
  readonly label?: string;
  readonly color?: ColorToken;
  /** Legend text shown when nothing is hovered (e.g. "avg 61.2"). */
  readonly note?: string;
}
export interface RadarSeriesOptions extends CategorySeriesOptions {
  readonly dash?: DashStyle;
}
export interface ValueGuide {
  readonly value: number;
  readonly label?: string;
  readonly tone?: ToneToken;
}
export interface BarRenderOptions {
  readonly series?: readonly CategorySeriesOptions[];
  readonly guides?: readonly ValueGuide[];
  /** Maps the category bands evenly onto a numeric axis (histograms). */
  readonly range?: readonly [number, number];
  /** A second emphasis tier (e.g. sector peers) in tiered (highlight) mode. */
  readonly marked?: { readonly categories: readonly string[]; readonly label?: string };
  readonly mode?: "stacked";
  readonly signed?: boolean;
  readonly highlight?: string;
  readonly highlightLabel?: string;
  readonly selected?: string;
  readonly horizontal?: boolean;
  readonly format?: ChartFormat;
  readonly yLabel?: string;
  readonly xGuides?: readonly ValueGuide[];
  readonly xBands?: readonly { readonly from: number; readonly to: number; readonly label?: string; readonly tone?: ToneToken }[];
  readonly labels?: boolean;
}

export interface LineSeriesOptions {
  readonly column: string;
  readonly label?: string;
  readonly color?: ColorToken;
  readonly dash?: DashStyle;
  /** Area fill fading to transparent under the line. */
  readonly fill?: boolean;
  readonly note?: string;
}
export interface LineRenderOptions {
  readonly series?: readonly LineSeriesOptions[];
  readonly xRange?: readonly [number, number];
  /** Overflow notes drawn at the clipped edges of `xRange`. */
  readonly edges?: { readonly left?: string; readonly right?: string };
  readonly xLabel?: string;
  readonly yLabel?: string;
  readonly xFormat?: ChartFormat;
  readonly format?: ChartFormat;
  readonly xGuides?: readonly ValueGuide[];
  readonly guides?: readonly ValueGuide[];
  readonly lastTags?: boolean;
  readonly yMin?: number;
  readonly yMax?: number;
  readonly compact?: boolean;
}

export interface RadarRenderOptions {
  readonly series?: readonly RadarSeriesOptions[];
  readonly min?: number;
  readonly max?: number;
  readonly format?: ChartFormat;
  readonly values?: boolean;
}

export interface ChoroplethRenderOptions {
  readonly legendTitle?: string;
  readonly scale?: "diverging" | "sequential";
  readonly mid?: number;
  readonly unit?: string;
  readonly format?: ChartFormat;
  readonly selected?: string;
}

export interface KpiRenderOptions {
  readonly size?: "h3";
  readonly tiles?: boolean;
}

/** `Text` accepts no render options. */
export type TextRenderOptions = Readonly<Record<string, never>>;

/** Render options by output kind (kinds without an M1 renderer accept none). */
export interface RenderOptionsByKind {
  readonly Table: TableRenderOptions;
  readonly TimeSeries: TimeSeriesRenderOptions;
  readonly Bar: BarRenderOptions;
  readonly Line: LineRenderOptions;
  readonly Radar: RadarRenderOptions;
  readonly Choropleth: ChoroplethRenderOptions;
  readonly Kpi: KpiRenderOptions;
  readonly Text: TextRenderOptions;
}
export type RenderOptions<K extends keyof RenderOptionsByKind = keyof RenderOptionsByKind> = RenderOptionsByKind[K];

/** The accepted top-level keys per kind (the frozen table of §4.5). */
export const RENDER_OPTION_KEYS: { readonly [K in keyof RenderOptionsByKind]: readonly (keyof RenderOptionsByKind[K])[] } = {
  Table: ["columns", "heat", "matrix", "chart", "selected", "size"],
  TimeSeries: ["series", "candle", "format", "markers", "guides", "sync"],
  Bar: ["series", "guides", "range", "marked", "mode", "signed", "highlight", "highlightLabel", "selected", "horizontal", "format", "yLabel", "xGuides", "xBands", "labels"],
  Line: ["series", "xRange", "edges", "xLabel", "yLabel", "xFormat", "format", "xGuides", "guides", "lastTags", "yMin", "yMax", "compact"],
  Radar: ["series", "min", "max", "format", "values"],
  Choropleth: ["legendTitle", "scale", "mid", "unit", "format", "selected"],
  Kpi: ["size", "tiles"],
  Text: [],
};
