// Shape of the precomputed Featured thumbnail fixture (`thumb-fixture.json`, SPEC-0016 §4.12, §5):
// for each sample app, exactly the reduced data its miniature draws — the app's main view at default
// params and the app's run `as_of` (the demo as_of under the midnight rule) — so painting a
// thumbnail never runs a demo generator or decodes Arrow. `thumb-build.ts` derives it from the
// generators; `__tests__/featured-thumbs.test.ts` fails when the committed fixture drifts.

/** A finite number, or null (missing / not finite). */
export type Num = number | null;

export interface MiniCol {
  /** Header text as the app's table shows it (render label, else the humanized column name). */
  readonly label: string;
  readonly align: "l" | "r" | "c";
  /** Relative width. */
  readonly w: number;
  /** The column is heat-coloured in the app. */
  readonly heat: boolean;
}

export interface MiniRow {
  /** Cell texts, formatted as the app's table formats them. */
  readonly cells: readonly string[];
  /** Heat step (−3…3) of heated cells, null elsewhere. */
  readonly heat: readonly Num[];
  /** Sign (−1, 0, 1) of `tone: "signed"` cells, 0 elsewhere. */
  readonly tone: readonly number[];
}

export interface MiniTable {
  readonly cols: readonly MiniCol[];
  /** The first rows that fit the miniature. */
  readonly rows: readonly MiniRow[];
  /** Index of the selected row among `rows`, or −1. */
  readonly selected: number;
  /** Rows of the full output. */
  readonly total: number;
}

export interface MiniSeries {
  readonly label: string;
  /** Token name without the leading dashes (`series-1`, `text-muted`). */
  readonly colour: string;
  readonly ys: readonly Num[];
  readonly dash?: "dashed" | "dotted";
  readonly fill?: boolean;
}

interface Common {
  /** Run `as_of` the thumbnail was generated at (the app's default run). */
  readonly asOf: string;
  /** Last dated row (YYYY-MM-DD) of the dated outputs drawn, or null. */
  readonly lastDate: string | null;
}

export interface FscoreThumb extends Common {
  readonly title: string;
  readonly table: MiniTable;
}

export interface OscbtThumb extends Common {
  readonly kdeTitle: string;
  readonly barsTitle: string;
  readonly kde: { readonly x: readonly number[]; readonly series: readonly MiniSeries[]; readonly view: readonly [number, number]; readonly guide: Num };
  readonly bars: { readonly categories: readonly string[]; readonly series: readonly MiniSeries[]; readonly guide: Num };
}

export interface BondrvThumb extends Common {
  readonly matrixTitle: string;
  readonly matrix: { readonly labels: readonly string[]; readonly z: readonly (readonly Num[])[]; readonly steps: readonly (readonly Num[])[]; readonly selected: readonly [number, number] };
  readonly spreadTitle: string;
  readonly spread: readonly MiniSeries[];
  readonly zTitle: string;
  readonly z: MiniSeries;
}

export interface EqrvThumb extends Common {
  readonly tableTitle: string;
  readonly table: MiniTable;
  readonly historyTitle: string;
  readonly history: { readonly metric: readonly Num[]; readonly mean: readonly Num[]; readonly upper: readonly Num[]; readonly lower: readonly Num[]; readonly sector: readonly Num[] };
}

export interface EcodashThumb extends Common {
  readonly mapTitle: string;
  readonly map: { readonly iso3: readonly string[]; readonly values: readonly Num[]; readonly diverging: boolean; readonly mid: number; readonly unit: string; readonly dp: number; readonly legendTitle: string; readonly selected: string };
  readonly seriesTitle: string;
  readonly series: readonly MiniSeries[];
  readonly tableTitle: string;
  readonly table: MiniTable;
}

export interface TechaThumb extends Common {
  readonly title: string;
  readonly bars: {
    readonly o: readonly Num[];
    readonly h: readonly Num[];
    readonly l: readonly Num[];
    readonly c: readonly Num[];
    readonly v: readonly Num[];
    readonly fast: readonly Num[];
    readonly slow: readonly Num[];
    readonly upper: readonly Num[];
    readonly lower: readonly Num[];
    readonly rsi: readonly Num[];
    readonly macd: readonly Num[];
    readonly signal: readonly Num[];
    readonly hist: readonly Num[];
  };
}

export interface EarnmonThumb extends Common {
  readonly pendingTitle: string;
  readonly tableTitle: string;
  readonly table: MiniTable;
  readonly barsTitle: string;
  readonly bars: { readonly categories: readonly string[]; readonly values: readonly Num[] };
}

export interface ThumbFixture {
  readonly FSCORE: FscoreThumb;
  readonly OSCBT: OscbtThumb;
  readonly BONDRV: BondrvThumb;
  readonly EQRV: EqrvThumb;
  readonly ECODASH: EcodashThumb;
  readonly TECHA: TechaThumb;
  readonly EARNMON: EarnmonThumb;
}

export type ThumbCode = keyof ThumbFixture;

/** Fixture order = §4.12 card order. */
export const THUMB_CODES: readonly ThumbCode[] = ["FSCORE", "OSCBT", "BONDRV", "EQRV", "ECODASH", "TECHA", "EARNMON"];
