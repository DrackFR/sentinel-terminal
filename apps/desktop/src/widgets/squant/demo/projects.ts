// Demo projects, files, history and notebooks served by the demo client (SPEC-0016 §4.3.2 M1 preview,
// §4.15). Deterministic: fixed ids, fixed timestamps, synthetic names only.
import type { CommitInfo, EnvStatus, ProjectFile, ProjectSummary } from "../shared/dto";

export interface DemoCell {
  readonly id: string;
  readonly type: "code" | "markdown" | "raw";
  readonly source: string;
  /** Execution count shown in the preview gutter (code cells). */
  readonly count?: number;
  /** Text-only output summary (≤ 2 KiB). */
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
      output:
        "date        figi                 value   quality  momentum  sector\n2026-12-07  FIGI:DMG00DEMO011    1.214    0.882     0.311  Sector A\n2026-12-07  FIGI:DMG00DEMO022   -0.407    1.106    -0.520  Sector B\n2026-12-07  FIGI:DMG00DEMO033    0.093   -0.231     1.447  Sector C\n… 47 more rows (50 × 6)\n[elapsed: 0.38 s]",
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
      output:
        "   figi                 sector     final\n0  FIGI:DMG00DEMO011    Sector A   78.41\n1  FIGI:DMG00DEMO277    Sector F   74.06\n2  FIGI:DMG00DEMO388    Sector H   71.92\n3  FIGI:DMG00DEMO144    Sector D   69.30\n4  FIGI:DMG00DEMO033    Sector C   68.75\n[elapsed: 0.06 s]",
    },
    {
      id: "c5b-chart",
      type: "code",
      count: 4,
      source: "@sq.viz.figure(height=220)\ndef distribution(s):\n    return sq.viz.bar(s, bins=20, title=\"Composite score distribution\")\n\ndistribution(scores[\"final\"])",
      output: "[chart: .FSCORE dist] Composite score distribution · 50 members, 5-point bins\n[elapsed: 0.21 s]",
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
    { id: "s1", type: "markdown", source: "# Value screen\n\nCheap, profitable members of the demo index. The query lives in `queries/value_screen.sqq`." },
    {
      id: "s2",
      type: "code",
      count: 1,
      source: "import squant as sq\n\ndf = sq.query(open(\"queries/value_screen.sqq\").read())\ndf.shape",
      output: "(12, 5)\n[elapsed: 0.44 s]",
    },
    { id: "s3", type: "code", count: 2, source: "df.sort_values(\"pe\").head(3)", output: "   figi                 pe     roe   sector\n0  FIGI:DMG00DEMO055   6.8   0.21   Sector E\n1  FIGI:DMG00DEMO166   7.4   0.18   Sector F\n2  FIGI:DMG00DEMO022   8.1   0.24   Sector B\n[elapsed: 0.01 s]" },
  ],
};

const MACRO_NB: DemoNotebook = {
  path: "notebooks/inflation_monitor.ipynb",
  cells: [
    { id: "m1", type: "markdown", source: "# Inflation monitor\n\nLatest CPI prints per country from point-in-time vintages (Rule D3): each value is shown as it was known at `as_of`." },
    { id: "m2", type: "code", count: 1, source: "cpi = sq.macro(\"CPI:BRA\", as_of_date=\"2026-12-05T21:00:00Z\")\ncpi.tail(3)", output: "observation_date  value  known_at\n2026-08-01        4.31   2026-09-10T12:00:00Z\n2026-09-01        4.42   2026-10-09T12:00:00Z\n2026-10-01        4.38   2026-11-11T12:00:00Z\n[elapsed: 0.27 s]" },
    { id: "m3", type: "code", count: 2, source: "sq.viz.line(cpi, title=\"Headline CPI, point in time\")", output: "[chart: .ECODASH series] Headline CPI, point in time\n[elapsed: 0.18 s]" },
  ],
};

const CREDIT_NB: DemoNotebook = {
  path: "notebooks/bond_pairs.ipynb",
  cells: [
    { id: "b1", type: "markdown", source: "# Bond pairs\n\nPairwise z-scores of spread differentials over a 90-day lookback. Demo data only: no bond-spread dataset exists in the catalog yet." },
    { id: "b2", type: "code", count: 1, source: "import squant as sq\nrun = sq.app.run(\"BONDRV\", lookback_days=90)\nrun.outputs", output: "['zmatrix', 'pair_spread', 'pair_z']\n[elapsed: 0.52 s]" },
    { id: "b3", type: "code", count: 2, source: "run.plot(\"pair_spread\")", output: "[chart: .BONDRV pair_spread] Pair spread differential, 90-day lookback\n[elapsed: 0.09 s]" },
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
