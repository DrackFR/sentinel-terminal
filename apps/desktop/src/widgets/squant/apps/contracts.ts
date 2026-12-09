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

/** Arrow schema metadata keys written on every app output. */
export const META = {
  demo: "squant.demo",
  asOf: "squant.as_of",
  maxKnownAt: "squant.max_known_at",
  queryHash: "squant.query_hash",
  /** JSON object merged into the renderer options (e.g. `heat`, `series`, `mode`). */
  render: "squant.render",
  /** Name of the key column used for `select_param` (default: first column). */
  key: "squant.key",
  /**
   * JSON object of the params the run actually used where the request left them empty, e.g.
   * `{"security": "FIGI:…"}` when the app chose a default selection. The host shows these values
   * in the control bar (display only; they are not sent back as user input).
   */
  effective: "squant.effective_params",
  /** Short descriptor shown dimmed after the output title (unit, basis, scope), e.g. "%, by sector". */
  subtitle: "squant.subtitle",
} as const;

/** Event topics on `squant_events`. */
export const JOB_TOPICS = {
  started: "studio.job.started",
  progress: "studio.job.progress",
  log: "studio.job.log",
  finished: "studio.job.finished",
} as const;
