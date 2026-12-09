// Per-list undo/redo (SPEC-0008 §4.5.1 "Undo/redo"). Pure. States compare as canonical JSON.

export const LIST_HISTORY_CAP = 40;

/** JSON with object keys sorted recursively (arrays keep their order; undefined members dropped). */
export function canonicalJson(value: unknown): string {
  return JSON.stringify(canonicalize(value)) ?? "null";
}

function canonicalize(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(canonicalize);
  if (value !== null && typeof value === "object") {
    const src = value as Record<string, unknown>;
    const out: Record<string, unknown> = {};
    for (const k of Object.keys(src).sort()) {
      if (src[k] !== undefined) out[k] = canonicalize(src[k]);
    }
    return out;
  }
  return value;
}

export interface ListHistory<T> {
  /** No-op when `state` equals the current state; else pushes the current one (cap 40) and clears redo. */
  track(state: T): void;
  /** Moves back one state and returns it, or null when there is nothing to undo. */
  undo(): T | null;
  /** Moves forward one state and returns it, or null when there is nothing to redo. */
  redo(): T | null;
  /** Drops both stacks and makes `state` the current one (e.g. on list switch). */
  reset(...state: [] | [state: T]): void;
  readonly canUndo: boolean;
  readonly canRedo: boolean;
  /** The current state, or null before the first `track` when created without `initial`. */
  readonly current: T | null;
}

interface Entry<T> {
  readonly value: T;
  readonly json: string;
}

/**
 * History of one list's `{ name, items, cols }` (any JSON value works). Without `initial`, the first
 * `track` sets the baseline and pushes nothing.
 */
export function createListHistory<T>(...args: [] | [initial: T]): ListHistory<T> {
  const entry = (value: T): Entry<T> => ({ value, json: canonicalJson(value) });
  let current: Entry<T> | null = args.length > 0 ? entry(args[0] as T) : null;
  let past: Entry<T>[] = [];
  let future: Entry<T>[] = [];

  return {
    track(state: T): void {
      const next = entry(state);
      if (current === null) {
        current = next;
        return;
      }
      if (next.json === current.json) return;
      past.push(current);
      if (past.length > LIST_HISTORY_CAP) past.splice(0, past.length - LIST_HISTORY_CAP);
      future = [];
      current = next;
    },
    undo(): T | null {
      const prev = past.pop();
      if (prev === undefined || current === null) return null;
      future.push(current);
      current = prev;
      return prev.value;
    },
    redo(): T | null {
      const next = future.pop();
      if (next === undefined || current === null) return null;
      past.push(current);
      current = next;
      return next.value;
    },
    reset(...r: [] | [state: T]): void {
      past = [];
      future = [];
      current = r.length > 0 ? entry(r[0] as T) : null;
    },
    get canUndo(): boolean {
      return past.length > 0;
    },
    get canRedo(): boolean {
      return future.length > 0;
    },
    get current(): T | null {
      return current === null ? null : current.value;
    },
  };
}
