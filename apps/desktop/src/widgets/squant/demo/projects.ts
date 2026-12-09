// Demo projects, files, history and notebooks served by the demo client (SPEC-0016 §4.3.2 M1 preview,
// §4.15). Deterministic: fixed ids, fixed timestamps, synthetic names only.
import { type DecodedTable, decodeArrow, numbers, strings } from "../shared/arrow";
import type { CommitInfo, EnvStatus, ProjectFile, ProjectSummary } from "../shared/dto";
import { initialValues } from "../shared/params";
import { DEMO_BASE_SEED, type DemoOutput, findDemoApp } from "./apps";

export interface DemoCell {
  readonly id: string;
  readonly type: "code" | "markdown" | "raw";
  readonly source: string;
  /** Execution count shown in the preview gutter (code cells). */
  readonly count?: number;
  /**
   * Text-only output summary (≤ 2 KiB). Besides plain text it may hold placeholder lines that the
   * preview resolves at the project's as_of: `[chart: .APP output] caption`, `[app: .APP] caption`
   * and `[derived: key]` (a text block computed from the same generator run, `DERIVED_OUTPUTS`).
   */
  readonly output?: string;
}

export interface DemoNotebook {
  readonly path: string;
  readonly cells: readonly DemoCell[];
}

export interface DemoProject {
  readonly summary: ProjectSummary;
  readonly files: readonly ProjectFile[];
  readonly history: readonly CommitInfo[];
  readonly notebooks: readonly DemoNotebook[];
}

const ID1 = "01JF8Z6N4QDEM0PR0JECT00001";
const ID2 = "01JF8Z6N4QDEM0PR0JECT00002";
const ID3 = "01JF8Z6N4QDEM0PR0JECT00003";

const f = (path: string): ProjectFile => ({ path, folder: path.split("/")[0] as ProjectFile["folder"] });
const commit = (n: number, message: string, at: string): CommitInfo => ({ id: `c0ffee${String(n).padStart(2, "0")}a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8`.slice(0, 40), message, author: "Demo User", at });

const FACTOR_NB: DemoNotebook = {
  path: "notebooks/factor_scoring.ipynb",
  cells: [
    {
      id: "c1-intro",
      type: "markdown",
      source:
        "# Factor scoring dashboard\n\nScores every member of the demo index on **value**, **quality**, **momentum** and **growth**, sector-neutral, as of a fixed instant.\n\n- Universe: `members(\"IDX:DEMO50\")`\n- Weights are editable in the app's *Factor settings* section.",
    },
    { id: "c2-import", type: "code", count: 1, source: "import squant as sq\nfrom squant import ui\n\n# One knowledge instant for every query in this notebook (Rule D3)\nAS_OF = \"2026-12-07T21:00:00Z\"", output: "[elapsed: 1.12 s]" },
    {
      id: "c3-query",
      type: "code",
      count: 2,
      source:
        "%%sqq as_of=2026-12-07T21:00:00Z\nuniverse members(\"IDX:DEMO50\")\n| select value = xs.zscore(-val.pe, by = ref.sector),\n         quality = xs.zscore(qual.roe, by = ref.sector),\n         momentum = xs.zscore(ts.last(px.close, 5B) / ts.first(px.close, 252B) - 1, by = ref.sector),\n         sector = ref.sector\n| as_of 2026-12-07T21:00:00Z adjust total_return",
      output: "[derived: fscore-zscores]\n[elapsed: 0.38 s]",
    },
    {
      id: "c4-md",
      type: "markdown",
      source: "## Composite score\n\nThe composite is a weighted sum of the winsorized sub-scores, rescaled to `0–100`. Weights must sum to one.",
    },
    {
      id: "c5-score",
      type: "code",
      count: 3,
      source:
        "# Winsorize at ±3 and rescale to 0–100\nweights = {\"value\": 0.30, \"quality\": 0.25, \"momentum\": 0.25, \"growth\": 0.20}\n\ndef composite(frame, w):\n    raw = sum(frame[k].clip(-3, 3) * v for k, v in w.items())\n    return 50 + 15 * raw\n\nscores = df.assign(final=composite(df, weights))\nscores.nlargest(5, \"final\")[[\"figi\", \"sector\", \"final\"]]",
      output: "[derived: fscore-top5]\n[elapsed: 0.06 s]",
    },
    {
      id: "c5b-chart",
      type: "code",
      count: 4,
      source: "@sq.viz.figure(height=220)\ndef distribution(s):\n    return sq.viz.bar(s, bins=20, title=\"Composite score distribution\")\n\ndistribution(scores[\"final\"])",
      output: "[chart: .FSCORE dist] Composite score distribution\n[elapsed: 0.21 s]",
    },
    {
      id: "c6-app",
      type: "code",
      count: 5,
      source: "app = sq.app.publish(\"apps/FSCORE/app.py\", name=\"FSCORE\", kind=\"dot\", version=\"1.0.0\")\napp",
      output: "AppRef(name='FSCORE', version='1.0.0', kind='dot', pit='guaranteed')\n[app: .FSCORE] v1.0.0 · dot app · published from this notebook\n[elapsed: 0.84 s]",
    },
  ],
};

const SCREEN_NB: DemoNotebook = {
  path: "notebooks/value_screen.ipynb",
  cells: [
    { id: "s1", type: "markdown", source: "# Value screen\n\nCheap, profitable members of the demo index: P/E below 15 and ROE above 12 %. The query lives in `queries/value_screen.sqq`." },
    {
      id: "s2",
      type: "code",
      count: 1,
      source: "import squant as sq\n\ndf = sq.query(open(\"queries/value_screen.sqq\").read())\ndf.shape",
      output: "[derived: screen-shape]\n[elapsed: 0.44 s]",
    },
    { id: "s3", type: "code", count: 2, source: "df.sort_values(\"pe\").head(3)", output: "[derived: screen-head]\n[elapsed: 0.01 s]" },
  ],
};

const MACRO_NB: DemoNotebook = {
  path: "notebooks/inflation_monitor.ipynb",
  cells: [
    { id: "m1", type: "markdown", source: "# Inflation monitor\n\nLatest CPI prints per country from point-in-time vintages (Rule D3): each value is shown as it was known at `as_of`." },
    { id: "m2", type: "code", count: 1, source: "cpi = sq.macro(\"CPI:BRA\", as_of_date=\"2026-12-05T21:00:00Z\")\ncpi.tail(3)", output: "[derived: cpi-bra-tail]\n[elapsed: 0.27 s]" },
    { id: "m3", type: "code", count: 2, source: "sq.viz.line(cpi, title=\"Headline CPI, point in time\")", output: "[chart: .ECODASH series] Headline CPI, point in time\n[elapsed: 0.18 s]" },
  ],
};

const CREDIT_NB: DemoNotebook = {
  path: "notebooks/bond_pairs.ipynb",
  cells: [
    { id: "b1", type: "markdown", source: "# Bond pairs\n\nPairwise z-scores of spread differentials over a 90-day lookback. Demo data only: no bond-spread dataset exists in the catalog yet." },
    { id: "b2", type: "code", count: 1, source: "import squant as sq\nrun = sq.app.run(\"BONDRV\", lookback_days=90)\nrun.outputs", output: "['zmatrix', 'pair_spread', 'pair_z']\n[elapsed: 0.52 s]" },
    { id: "b3", type: "code", count: 2, source: "run.plot(\"pair_spread\")", output: "[chart: .BONDRV pair_spread] Pair spreads, daily\n[elapsed: 0.09 s]" },
  ],
};

export const DEMO_PROJECTS: readonly DemoProject[] = [
  {
    summary: { id: ID1, name: "Equity factor research", created_at: "2026-11-02T09:14:00Z", profile: "numpy2", layers: ["data", "viz", "analytics", "notebook"], network: { policy: "denied" }, as_of_default: "now", allow_subprocess: false },
    files: [
      f("notebooks/factor_scoring.ipynb"),
      f("notebooks/value_screen.ipynb"),
      f("apps/FSCORE/app.py"),
      f("apps/FSCORE/weights.py"),
      f("queries/value_screen.sqq"),
      f("queries/momentum.sqq"),
      f("universes/demo50.sqq"),
      f("outputs/runs/eod-screen/2026-12-04T22-00-00Z/run.json"),
    ],
    history: [
      commit(6, "Tune momentum window to 6M", "2026-12-07T14:02:00Z"),
      commit(5, "app/FSCORE/v1.0.0", "2026-12-04T18:40:00Z"),
      commit(4, "Add sector-neutral z-scores", "2026-12-03T11:25:00Z"),
      commit(3, "Value screen query", "2026-11-28T16:10:00Z"),
      commit(2, "Composite score cell", "2026-11-12T10:05:00Z"),
      commit(1, "Create project", "2026-11-02T09:14:00Z"),
    ],
    notebooks: [FACTOR_NB, SCREEN_NB],
  },
  {
    summary: { id: ID2, name: "Macro monitor", created_at: "2026-10-20T08:00:00Z", profile: "numpy2", layers: ["data", "viz"], network: { policy: "denied" }, as_of_default: "2026-12-05T21:00:00Z", allow_subprocess: false },
    files: [f("notebooks/inflation_monitor.ipynb"), f("apps/ECODASH/app.py"), f("queries/cpi_latest.sqq")],
    history: [commit(12, "Countries table", "2026-12-01T09:00:00Z"), commit(11, "Create project", "2026-10-20T08:00:00Z")],
    notebooks: [MACRO_NB],
  },
  {
    summary: { id: ID3, name: "Credit relative value", created_at: "2026-09-15T13:30:00Z", profile: "numpy2", layers: ["data", "viz", "analytics"], network: { allow: [{ host: "api.example.com", port: 443 }] }, as_of_default: "now", allow_subprocess: false },
    files: [f("notebooks/bond_pairs.ipynb"), f("universes/demo_bonds.sqq")],
    history: [commit(21, "Create project", "2026-09-15T13:30:00Z")],
    notebooks: [CREDIT_NB],
  },
];

export const DEMO_ENV: EnvStatus = {
  profile: "numpy2",
  fingerprint: "9f3c2a71e4b8d605",
  layers: ["data", "viz", "analytics", "notebook"],
  packages: [
    { name: "numpy", version: "2.1.3", license: "BSD-3-Clause" },
    { name: "pandas", version: "2.2.3", license: "BSD-3-Clause" },
    { name: "pyarrow", version: "18.1.0", license: "Apache-2.0" },
    { name: "scipy", version: "1.14.1", license: "BSD-3-Clause" },
  ],
  license_warnings: [],
  kernelspec: "Python 3 (sandboxed)",
  kernels: [],
};

// ---- Outputs derived from the demo app generators ----
// The preview draws charts from the sample-app generators at the project's as_of; the text outputs
// next to them are computed from the very same runs, so a printed number can never disagree with
// the chart (SPEC-0016 review item 14). One run per (app, as_of), shared with the preview.

const runs = new Map<string, readonly DemoOutput[]>();
/** Cached runs kept at most (a few as_of values per app). */
const MAX_RUNS = 32;

/** The sample app's default run at `asOf` (cached; deterministic: seed = base + app index). */
export function demoAppRun(app: string, asOf: string): readonly DemoOutput[] | undefined {
  const key = `${app}|${asOf}`;
  const hit = runs.get(key);
  if (hit !== undefined) return hit;
  const def = findDemoApp(app);
  if (def === undefined) return undefined;
  const outputs = def.generate(initialValues(def.spec), { seed: DEMO_BASE_SEED + def.appIndex, asOf }).outputs;
  if (runs.size >= MAX_RUNS) runs.clear();
  runs.set(key, outputs);
  return outputs;
}

/** A decoded output of the sample app's default run at `asOf`. */
export function demoOutputTable(app: string, output: string, asOf: string): DecodedTable | undefined {
  const out = demoAppRun(app, asOf)?.find((o) => o.id === output);
  return out === undefined ? undefined : decodeArrow(out.arrow);
}

const isoDay = (ms: number): string => new Date(ms).toISOString().slice(0, 10);
const isoInstant = (ms: number): string => new Date(ms).toISOString().replace(/\.\d{3}Z$/, "Z");

/** Whitespace-aligned text table (data-frame style; the preview turns it into a kit table). */
function textTable(head: readonly string[], rows: readonly (readonly string[])[], index: boolean): string {
  const all = [head, ...rows].map((r, i) => (index ? [i === 0 ? "" : String(i - 1), ...r] : [...r]));
  const widths = (all[0] ?? []).map((_, ci) => Math.max(...all.map((r) => (r[ci] ?? "").length)));
  return all.map((r) => r.map((c, ci) => c.padEnd(widths[ci] ?? 0)).join("  ").trimEnd()).join("\n");
}

/** The value notebook's screen (`queries/value_screen.sqq`): P/E below `SCREEN_PE` and ROE above `SCREEN_ROE`. */
export const SCREEN_PE = 15;
export const SCREEN_ROE = 0.12;

/** Members passing the value screen, from the FSCORE raw-factor table at `asOf`. */
export function screenRows(asOf: string): { figi: string; pe: number; roe: number; sector: string }[] {
  const t = demoOutputTable("FSCORE", "quant", asOf);
  if (t === undefined) return [];
  const figi = strings(t, "figi");
  const pe = numbers(t, "pe");
  const roe = numbers(t, "roe");
  const sector = strings(t, "sector");
  return figi.map((f, i) => ({ figi: f, pe: pe[i] ?? Number.NaN, roe: roe[i] ?? Number.NaN, sector: sector[i] ?? "" })).filter((r) => r.pe < SCREEN_PE && r.roe > SCREEN_ROE);
}

/** `[derived: key]` text blocks, computed at the preview's as_of from the generator runs above. */
export const DERIVED_OUTPUTS: Readonly<Record<string, (asOf: string) => string>> = {
  // `%%sqq … select value, quality, momentum, sector` → the FSCORE sector-neutral z-scores.
  "fscore-zscores": (asOf) => {
    const t = demoOutputTable("FSCORE", "quant", asOf);
    if (t === undefined) return "";
    const figi = strings(t, "figi");
    const z = ["z_value", "z_quality", "z_momentum"].map((c) => numbers(t, c));
    const sector = strings(t, "sector");
    const day = asOf.slice(0, 10);
    const rows = [0, 1, 2].map((i) => [day, figi[i] ?? "", ...z.map((col) => (col[i] ?? 0).toFixed(2)), sector[i] ?? ""]);
    return `${textTable(["date", "figi", "value", "quality", "momentum", "sector"], rows, false)}\n… ${t.rows - 3} more rows (${t.rows} × 6)`;
  },
  // `scores.nlargest(5, "final")[["figi", "sector", "final"]]` → the FSCORE final ranking.
  "fscore-top5": (asOf) => {
    const t = demoOutputTable("FSCORE", "final", asOf);
    if (t === undefined) return "";
    const figi = strings(t, "figi");
    const sector = strings(t, "sector");
    const fin = numbers(t, "final");
    return textTable(["figi", "sector", "final"], [0, 1, 2, 3, 4].map((i) => [figi[i] ?? "", sector[i] ?? "", (fin[i] ?? 0).toFixed(2)]), true);
  },
  "screen-shape": (asOf) => `(${screenRows(asOf).length}, 5)`,
  "screen-head": (asOf) => {
    const rows = screenRows(asOf)
      .sort((a, b) => a.pe - b.pe || (a.figi < b.figi ? -1 : 1))
      .slice(0, 3);
    return textTable(["figi", "pe", "roe", "sector"], rows.map((r) => [r.figi, r.pe.toFixed(2), r.roe.toFixed(4), r.sector]), true);
  },
  // `sq.macro("CPI:BRA", …).tail(3)` → the ECODASH Brazil CPI series the chart draws, with each
  // print's knowledge instant (that country's release lag, read off the generator's latest row).
  "cpi-bra-tail": (asOf) => {
    const series = demoOutputTable("ECODASH", "series", asOf);
    const table = demoOutputTable("ECODASH", "table", asOf);
    if (series === undefined || table === undefined) return "";
    const time = numbers(series, "time");
    const value = numbers(series, "value");
    const known = numbers(table, "known_at")[strings(table, "iso3").indexOf("BRA")] ?? Number.NaN;
    const lag = known - (time[time.length - 1] ?? Number.NaN);
    const idx = [time.length - 3, time.length - 2, time.length - 1];
    return textTable(["observation_date", "value", "known_at"], idx.map((i) => [isoDay(time[i] ?? 0), (value[i] ?? 0).toFixed(1), isoInstant((time[i] ?? 0) + lag)]), false);
  },
};

/** Replaces each `[derived: key]` line of an output summary with its text at `asOf`. */
export function resolveDerivedOutputs(summary: string, asOf: string): string {
  return summary.replace(/^\[derived: ([a-z0-9-]+)\]$/gm, (line, key: string) => DERIVED_OUTPUTS[key]?.(asOf) ?? line);
}
