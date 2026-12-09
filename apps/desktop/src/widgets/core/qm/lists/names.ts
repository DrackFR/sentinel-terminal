// Quote-list names (SPEC-0008 §4.5.1 "Names"). Pure: no DOM.

/** A normalized list name: trimmed, upper-cased, 1–20 of `A-Z 0-9 _ -`. */
export const NAME_RE = /^[A-Z0-9_-]{1,20}$/;
export const NAME_MAX_LENGTH = 20;
export const NAME_STATEMENT = "Use 1–20 letters, digits, - or _.";

export type NameResult =
  | { readonly ok: true; readonly name: string }
  | { readonly ok: false; readonly statement: typeof NAME_STATEMENT };

/** Trims and upper-cases `raw`; fails with the §4.5.1 statement when the result is not a valid name. */
export function normalizeName(raw: string): NameResult {
  const name = String(raw).trim().toUpperCase();
  return NAME_RE.test(name) ? { ok: true, name } : { ok: false, statement: NAME_STATEMENT };
}

/**
 * `base` when it is free, else the first free `${base.slice(0, 20 − String(i).length − 1)}_${i}`
 * for i = 2 … 499; `null` when every candidate is taken.
 */
export function freeName(base: string, taken: ReadonlySet<string>): string | null {
  if (!taken.has(base)) return base;
  for (let i = 2; i <= 499; i += 1) {
    const suffix = String(i);
    const candidate = `${base.slice(0, NAME_MAX_LENGTH - suffix.length - 1)}_${suffix}`;
    if (!taken.has(candidate)) return candidate;
  }
  return null;
}
