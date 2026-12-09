// QM header sort (SPEC-0008 §4.5.1 "Sort"). Pure data functions: no DOM, no Perspective import.

export type SortDirection = "desc" | "asc";
/** Active sort, or null for list order. */
export type SortState = { readonly key: string; readonly dir: SortDirection } | null;
export type SortValue = number | string | null | undefined;

/** Hidden column holding each row's position in the list (sorted last, ascending). */
export const LIST_INDEX_COLUMN = "list_index";
const MISSING_PREFIX = "__missing_";

/** A header click: desc → asc → list order on the same header; another header starts at desc. */
export function nextSort(state: SortState, key: string): SortState {
  if (state === null || state.key !== key) return { key, dir: "desc" };
  return state.dir === "desc" ? { key, dir: "asc" } : null;
}

/** null, undefined and NaN are missing. */
export function isMissingValue(v: SortValue): v is null | undefined {
  return v === null || v === undefined || (typeof v === "number" && Number.isNaN(v));
}

/**
 * Returns a new array sorted by `state`: rows with a missing value stay last in both directions,
 * ties (and the missing rows) keep list order (= the input order). `state` null → list order.
 */
export function sortRows<T>(rows: readonly T[], state: SortState, get: (row: T, key: string) => SortValue): T[] {
  if (state === null) return rows.slice();
  const sign = state.dir === "desc" ? -1 : 1;
  const keyed = rows.map((row, index) => ({ row, index, v: get(row, state.key) }));
  keyed.sort((a, b) => {
    const am = isMissingValue(a.v);
    const bm = isMissingValue(b.v);
    if (am || bm) return am === bm ? a.index - b.index : am ? 1 : -1;
    const av = a.v as number | string;
    const bv = b.v as number | string;
    if (av < bv) return -sign;
    if (av > bv) return sign;
    return a.index - b.index;
  });
  return keyed.map((k) => k.row);
}

export type PerspectiveSortDir = "asc" | "desc";

/** The Perspective `ViewConfigUpdate` pieces implementing `state` (merge into the view config). */
export interface PerspectiveSortConfig {
  /** Expression columns to add (`{}` for list order). */
  readonly expressions: Readonly<Record<string, string>>;
  /** `sort` array: [[missingFlag, "asc"], [key, dir], ["list_index", "asc"]], or list order only. */
  readonly sort: [string, PerspectiveSortDir][];
}

/** Name of the missing-flag expression column for `key`. */
export function missingFlagColumn(key: string): string {
  return `${MISSING_PREFIX}${key}`;
}

/** Perspective 5 ExprTK: 1 when the column is null, else 0 (so missing rows sort last). */
export function missingFlagExpression(key: string): string {
  const quoted = key.replace(/\\/g, "\\\\").replace(/"/g, '\\"');
  return `if (is_null("${quoted}")) { 1 } else { 0 }`;
}

export function perspectiveSort(state: SortState): PerspectiveSortConfig {
  if (state === null) return { expressions: {}, sort: [[LIST_INDEX_COLUMN, "asc"]] };
  const flag = missingFlagColumn(state.key);
  return {
    expressions: { [flag]: missingFlagExpression(state.key) },
    sort: [
      [flag, "asc"],
      [state.key, state.dir],
      [LIST_INDEX_COLUMN, "asc"],
    ],
  };
}
