// Drawing undo/redo (SPEC-0008 §4.4 "Undo/redo", §4.4.2 entry rules). Pure; not persisted.
// An entry is the full snapshot of the scope's items BEFORE the edit.
import type { Drawing } from "./types";

export const UNDO_CAP = 100;

/**
 * Canonical JSON: object keys sorted, `undefined` members omitted, non-finite numbers as null
 * (JSON semantics). Used to compare snapshots.
 */
export function canonicalJson(value: unknown): string {
  if (value === null || typeof value !== "object") {
    const s = JSON.stringify(value);
    return s === undefined ? "null" : s;
  }
  if (Array.isArray(value)) {
    return `[${value.map((v) => (v === undefined ? "null" : canonicalJson(v))).join(",")}]`;
  }
  const obj = value as Record<string, unknown>;
  const keys = Object.keys(obj)
    .filter((k) => obj[k] !== undefined && typeof obj[k] !== "function")
    .sort();
  return `{${keys.map((k) => `${JSON.stringify(k)}:${canonicalJson(obj[k])}`).join(",")}}`;
}

export interface UndoStack<S = readonly Drawing[]> {
  /** Records the snapshot taken before an edit. Ignored (returns false) when canonically equal to
   * the top entry. Any accepted push clears redo. Over the cap, the oldest entry is dropped. */
  push(snapshot: S): boolean;
  /** Returns the snapshot to restore, moving `current` to the redo stack; null when empty. */
  undo(current: S): S | null;
  /** Returns the snapshot to restore, moving `current` back to the undo stack; null when empty. */
  redo(current: S): S | null;
  canUndo(): boolean;
  canRedo(): boolean;
  /** Clears both stacks (security or scope change). */
  clear(): void;
  readonly undoSize: number;
  readonly redoSize: number;
}

interface Entry<S> {
  readonly value: S;
  readonly key: string;
}

export function createUndoStack<S = readonly Drawing[]>(cap: number = UNDO_CAP): UndoStack<S> {
  const limit = Math.max(1, Math.floor(cap));
  const undoStack: Entry<S>[] = [];
  const redoStack: Entry<S>[] = [];
  const entry = (value: S): Entry<S> => ({ value, key: canonicalJson(value) });
  const pushCapped = (stack: Entry<S>[], e: Entry<S>): void => {
    stack.push(e);
    if (stack.length > limit) stack.splice(0, stack.length - limit);
  };
  return {
    push(snapshot: S): boolean {
      const e = entry(snapshot);
      const top = undoStack[undoStack.length - 1];
      if (top !== undefined && top.key === e.key) return false;
      pushCapped(undoStack, e);
      redoStack.length = 0;
      return true;
    },
    undo(current: S): S | null {
      const e = undoStack.pop();
      if (e === undefined) return null;
      pushCapped(redoStack, entry(current));
      return e.value;
    },
    redo(current: S): S | null {
      const e = redoStack.pop();
      if (e === undefined) return null;
      pushCapped(undoStack, entry(current));
      return e.value;
    },
    canUndo: () => undoStack.length > 0,
    canRedo: () => redoStack.length > 0,
    clear(): void {
      undoStack.length = 0;
      redoStack.length = 0;
    },
    get undoSize() {
      return undoStack.length;
    },
    get redoSize() {
      return redoStack.length;
    },
  };
}

export interface DragSession<S = readonly Drawing[]> {
  /** Records the latest state during the drag (pushes nothing). */
  move(current: S): void;
  /** Pointer-up: pushes the pre-drag snapshot once, only if the final state differs canonically.
   * Returns true when an entry was pushed. Further calls are no-ops. */
  end(final?: S): boolean;
  /** Abandons the drag without an entry. */
  cancel(): void;
}

/** Starts a drag over `before` (the items at pointer-down). */
export function beginDrag<S = readonly Drawing[]>(stack: UndoStack<S>, before: S): DragSession<S> {
  let latest: S = before;
  let done = false;
  const beforeKey = canonicalJson(before);
  return {
    move(current: S): void {
      if (!done) latest = current;
    },
    end(final?: S): boolean {
      if (done) return false;
      done = true;
      const last = final === undefined ? latest : final;
      if (canonicalJson(last) === beforeKey) return false;
      return stack.push(before);
    },
    cancel(): void {
      done = true;
    },
  };
}
