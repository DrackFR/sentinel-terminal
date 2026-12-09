// Read-only SQQ code view (the Builder output): the SQQ mode plus error-span marks set from
// `query.compile` diagnostics.
import { EditorState, StateEffect, StateField } from "@codemirror/state";
import { Decoration, type DecorationSet, EditorView } from "@codemirror/view";
import { sqqExtensions } from "./language";

const setMarks = StateEffect.define<readonly (readonly [number, number])[]>();
const errMark = Decoration.mark({ class: "sqq-err" });

const marks = StateField.define<DecorationSet>({
  create: () => Decoration.none,
  update(value, tr) {
    let v = value.map(tr.changes);
    for (const e of tr.effects) {
      if (!e.is(setMarks)) continue;
      const len = tr.state.doc.length;
      const ranges = e.value
        .map(([a, b]) => [Math.max(0, Math.min(len, a)), Math.max(0, Math.min(len, b))] as const)
        .filter(([a, b]) => b > a)
        .sort((x, y) => x[0] - y[0])
        .map(([a, b]) => errMark.range(a, b));
      v = Decoration.set(ranges, true);
    }
    return v;
  },
  provide: (f) => EditorView.decorations.from(f),
});

export interface SqqCodeView {
  readonly el: HTMLElement;
  text(): string;
  setText(text: string): void;
  /** Marks error spans (string indices); an empty list clears them. */
  mark(spans: readonly (readonly [number, number])[], reveal?: number): void;
  destroy(): void;
}

export function createSqqCodeView(label: string): SqqCodeView {
  const host = document.createElement("div");
  host.className = "sqq-view";
  const view = new EditorView({
    parent: host,
    state: EditorState.create({ doc: "", extensions: [...sqqExtensions(), marks, EditorView.contentAttributes.of({ "aria-label": label, tabindex: "0" })] }),
  });
  return {
    el: host,
    text: () => view.state.doc.toString(),
    setText(text) {
      if (text === view.state.doc.toString()) return;
      view.dispatch({ changes: { from: 0, to: view.state.doc.length, insert: text }, effects: setMarks.of([]) });
    },
    mark(spans, reveal) {
      const effects: StateEffect<unknown>[] = [setMarks.of(spans)];
      if (reveal !== undefined && host.isConnected && typeof host.getClientRects === "function" && host.getClientRects().length > 0) {
        effects.push(EditorView.scrollIntoView(Math.min(reveal, view.state.doc.length), { y: "nearest" }));
      }
      view.dispatch({ effects });
    },
    destroy() {
      view.destroy();
      host.remove();
    },
  };
}
