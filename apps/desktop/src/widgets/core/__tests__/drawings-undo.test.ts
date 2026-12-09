import { describe, expect, it } from "vitest";
import { createBarIndex, createDrawing, moveDrawing, setLocked } from "../chart/drawings/model";
import type { Drawing } from "../chart/drawings/types";
import { beginDrag, canonicalJson, createUndoStack } from "../chart/drawings/undo";

const STYLE = { color: "series-1", width: 1, dash: "solid" } as const;
const line = (id: string, p: number): Drawing =>
  createDrawing({ id, kind: "trend", points: [{ t: 0, p }, { t: 86_400, p: p + 1 }], style: STYLE });

describe("undo stack (§4.4.2)", () => {
  it("vector: A → B → C; undo → B; redo → C; undo, then a new edit D → redo is empty", () => {
    const A: readonly Drawing[] = [];
    const B = [line("1", 1)];
    const C = [line("1", 1), line("2", 2)];
    const D = [line("1", 1), line("3", 3)];
    const s = createUndoStack();
    let cur: readonly Drawing[] = A;
    s.push(cur);
    cur = B;
    s.push(cur);
    cur = C;
    cur = s.undo(cur) as readonly Drawing[];
    expect(cur).toEqual(B);
    cur = s.redo(cur) as readonly Drawing[];
    expect(cur).toEqual(C);
    cur = s.undo(cur) as readonly Drawing[];
    expect(cur).toEqual(B);
    expect(s.canRedo()).toBe(true);
    s.push(cur);
    cur = D;
    expect(s.canRedo()).toBe(false);
    expect(s.redo(cur)).toBeNull();
    expect(s.undo(cur)).toEqual(B);
    expect(s.undo(B)).toEqual(A);
    expect(s.undo(A)).toBeNull();
  });

  it("a push canonically identical to the top entry is ignored", () => {
    const s = createUndoStack();
    expect(s.push([line("1", 1)])).toBe(true);
    const sameReordered = [{ ...line("1", 1), style: { dash: "solid" as const, width: 1 as const, color: "series-1" } }];
    expect(s.push(sameReordered)).toBe(false);
    expect(s.undoSize).toBe(1);
    expect(canonicalJson({ b: 1, a: [1, { d: 2, c: 3 }] })).toBe('{"a":[1,{"c":3,"d":2}],"b":1}');
  });

  it("the 101st push drops the oldest", () => {
    const s = createUndoStack<number>(100);
    for (let i = 0; i < 101; i++) s.push(i);
    expect(s.undoSize).toBe(100);
    let cur = 999;
    const seen: number[] = [];
    for (;;) {
      const v = s.undo(cur);
      if (v === null) break;
      seen.push(v);
      cur = v;
    }
    expect(seen[0]).toBe(100);
    expect(seen[seen.length - 1]).toBe(1);
    expect(seen).not.toContain(0);
  });

  it("clear() empties both stacks (security or scope change)", () => {
    const s = createUndoStack<number>();
    s.push(1);
    s.push(2);
    s.undo(3);
    expect(s.canUndo()).toBe(true);
    expect(s.canRedo()).toBe(true);
    s.clear();
    expect(s.canUndo()).toBe(false);
    expect(s.canRedo()).toBe(false);
  });

  it("covers create, move, delete and lock", () => {
    const s = createUndoStack();
    const bi = createBarIndex(Float64Array.from([0, 86_400, 172_800]), 86_400);
    let cur: readonly Drawing[] = [];
    const edit = (next: readonly Drawing[]): void => {
      s.push(cur);
      cur = next;
    };
    edit([line("1", 1)]); // create
    edit([moveDrawing(cur[0] as Drawing, { dl: 1, dp: 0 }, bi)]); // move
    edit([setLocked(cur[0] as Drawing, true)]); // lock
    edit([]); // delete (after unlock in the UI; snapshot semantics only here)
    const states: (readonly Drawing[])[] = [];
    for (;;) {
      const v = s.undo(cur);
      if (v === null) break;
      states.push(v);
      cur = v;
    }
    expect(states.map((x) => x.length)).toEqual([1, 1, 1, 0]);
    expect(states[0]?.[0]?.locked).toBe(true);
    expect(states[1]?.[0]?.locked).toBe(false);
    expect(states[1]?.[0]?.points[0]?.t).toBe(86_400);
    expect(states[2]?.[0]?.points[0]?.t).toBe(0);
  });
});

describe("drag sessions (§4.4.2)", () => {
  const bi = createBarIndex(Float64Array.from(Array.from({ length: 50 }, (_, i) => i * 86_400)), 86_400);

  it("a 30-event drag pushes exactly one entry at pointer-up", () => {
    const s = createUndoStack();
    const before = [line("1", 10)];
    const drag = beginDrag(s, before);
    let cur: readonly Drawing[] = before;
    for (let i = 1; i <= 30; i++) {
      cur = [moveDrawing(before[0] as Drawing, { dl: i * 0.1, dp: i * 0.5 }, bi)];
      drag.move(cur);
    }
    expect(s.undoSize).toBe(0);
    expect(drag.end()).toBe(true);
    expect(s.undoSize).toBe(1);
    expect(drag.end()).toBe(false);
    expect(s.undo(cur)).toEqual(before);
  });

  it("a click without movement pushes none (also when moved back to the start)", () => {
    const s = createUndoStack();
    const before = [line("1", 10)];
    const click = beginDrag(s, before);
    expect(click.end()).toBe(false);
    const back = beginDrag(s, before);
    back.move([moveDrawing(before[0] as Drawing, { dl: 1, dp: 1 }, bi)]);
    back.move([line("1", 10)]);
    expect(back.end()).toBe(false);
    expect(s.undoSize).toBe(0);
  });

  it("cancel pushes nothing", () => {
    const s = createUndoStack();
    const before = [line("1", 10)];
    const drag = beginDrag(s, before);
    drag.move([line("1", 11)]);
    drag.cancel();
    expect(drag.end()).toBe(false);
    expect(s.undoSize).toBe(0);
  });
});
