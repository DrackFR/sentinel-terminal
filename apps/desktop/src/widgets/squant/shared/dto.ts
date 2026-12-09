// Control-plane DTOs of the `studio.*`, `catalog.*` and `query.*` ops consumed by the SQuant pack
// (SPEC-0016 §4.1, §4.10–§4.11; SPEC-0015 §4.5, §4.9). JSON only; rows travel as Arrow.

// ---- Projects (§4.1) ----

export type NetworkPolicy = { readonly policy: "denied" } | { readonly allow: readonly { readonly host: string; readonly port: number }[] };

export interface ProjectSummary {
  readonly id: string;
  readonly name: string;
  readonly created_at: string;
  readonly profile: string;
  readonly layers: readonly string[];
  readonly network: NetworkPolicy;
  /** "now" or a fixed RFC 3339 UTC instant. */
  readonly as_of_default: string;
  readonly allow_subprocess: boolean;
}

export type ProjectFolder = "notebooks" | "apps" | "queries" | "universes" | "outputs" | "examples";

export interface ProjectFile {
  /** Project-relative path, e.g. `notebooks/screen.ipynb`. */
  readonly path: string;
  readonly folder: ProjectFolder;
}

export interface CommitInfo {
  readonly id: string;
  readonly message: string;
  readonly author: string;
  readonly at: string;
}

export interface ProjectTree {
  readonly project_id: string;
  readonly files: readonly ProjectFile[];
  readonly history: readonly CommitInfo[];
}

// ---- Environment (§4.1) ----

export type KernelState = "idle" | "busy" | "starting" | "disconnected" | "dead";

export interface EnvStatus {
  readonly profile: string;
  readonly fingerprint: string;
  readonly layers: readonly string[];
  readonly packages: readonly { readonly name: string; readonly version: string; readonly license: string }[];
  readonly license_warnings: readonly string[];
  readonly kernelspec: string;
  readonly kernels: readonly { readonly id: string; readonly notebook: string; readonly state: KernelState; readonly rss_mb: number }[];
}

// ---- Examples (§4.11) ----

export interface ExampleDataset {
  readonly id: string;
  readonly available: boolean;
}

export interface ExampleDef {
  readonly id: string;
  readonly title: string;
  readonly asset_class: string;
  readonly workflow: string;
  readonly kind: "sample" | "tutorial";
  /** Safe-markdown description. */
  readonly description: string;
  readonly datasets: readonly ExampleDataset[];
  /** User Guide article id. */
  readonly guide: string;
  /** Built-in dot-app code (`.FSCORE`) or null for tutorials. */
  readonly app: string | null;
  /** Notebook copied into the project. */
  readonly notebook: string;
}

export interface CreateFromExampleRequest {
  readonly example_id: string;
  readonly target: "new" | { readonly project_id: string };
}

export interface CreateFromExampleResult {
  readonly project_id: string;
  readonly opened: readonly string[];
}

// ---- Function registry `squant.functions.v1` (SPEC-0015 §4.5.2) ----

export interface FnParam {
  readonly name: string;
  readonly type: string;
  readonly required: boolean;
  readonly default: string | null;
  readonly doc: string;
}

export interface FnExample {
  readonly sqq: string;
  readonly doc: string;
}

export interface FunctionEntry {
  readonly name: string;
  readonly namespace: string;
  readonly axis: string;
  readonly params: readonly FnParam[];
  readonly returns: string;
  readonly alias_of: string | null;
  readonly aliases: readonly string[];
  readonly datasets: readonly string[];
  readonly pit: string;
  readonly doc: string;
  readonly examples: readonly FnExample[];
}

export interface FunctionsRegistry {
  readonly version: "squant.functions.v1";
  readonly catalog_version: "squant.fields.v1";
  readonly entries: readonly FunctionEntry[];
}

// ---- Field catalog `squant.fields.v1` (SPEC-0015 §4.5.1) ----

export interface FieldParam {
  readonly name: string;
  readonly type: string;
  readonly default: string | null;
  readonly choices?: readonly string[];
  readonly doc: string;
}

export interface FieldEntry {
  readonly id: string;
  readonly dataset: string;
  readonly value_type: "f64" | "i64" | "bool" | "utf8" | "date";
  readonly unit: string;
  readonly pit: "market_event" | "bitemporal" | "reference" | "derived";
  readonly adjustment_sensitive: boolean;
  readonly params: readonly FieldParam[];
  readonly meta: readonly string[];
  readonly period_model: "none" | "actual" | "estimate";
  readonly derivation: string | null;
  readonly doc: string;
}

export interface FieldsCatalog {
  readonly version: "squant.fields.v1";
  readonly fields: readonly FieldEntry[];
}

export interface DatasetInfo {
  readonly id: string;
  readonly title: string;
  readonly available: boolean;
  /** "demo data only" when the dataset exists only on the demo path. */
  readonly state: "available" | "demo data only" | "unavailable";
}

// ---- Query (SPEC-0015 §4.6.12, §4.8) ----

export interface QueryError {
  readonly code: string;
  readonly message: string;
  /** Byte span [start, end) in the query text. */
  readonly span: readonly [number, number];
  readonly hint?: string;
}

export type CompileResult =
  | { readonly ok: true; readonly query_hash: string; readonly explain: string }
  | { readonly ok: false; readonly errors: readonly QueryError[] };

export interface QuerySaveRequest {
  readonly project_id: string;
  readonly path: string;
  readonly text: string;
}

// ---- `sq` Python API reference corpus (§4.11) ----

export interface SqApiFunction {
  readonly name: string;
  readonly signature: string;
  readonly doc: string;
}

export interface SqApiModule {
  readonly module: string;
  readonly doc: string;
  readonly functions: readonly SqApiFunction[];
}
