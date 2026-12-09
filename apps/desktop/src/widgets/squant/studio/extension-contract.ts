// Studio extension contract (frozen for SPEC-0018, SPEC-0016 §4.8.1). Re-exported by `extensions.ts`.
import type { SquantClient } from "../shared/squant-client";

export type CellOp =
  | { readonly kind: "insert"; readonly index: number; readonly cellType: "code" | "markdown"; readonly source: string; readonly metadata?: Readonly<Record<string, unknown>> }
  | { readonly kind: "replace"; readonly cellId: string; readonly source: string; readonly metadata?: Readonly<Record<string, unknown>> }
  | { readonly kind: "delete"; readonly cellId: string };
export interface NotebookCellView {
  readonly id: string;
  readonly type: "code" | "markdown" | "raw";
  readonly source: string;
  readonly outputSummary?: string; // text only, <= 2 KiB per cell, images/HTML replaced by placeholders, secrets redacted
}
export interface NotebookSnapshot {
  readonly path: string; // project-relative .ipynb
  readonly revision: string; // §4.8.2
  readonly cells: readonly NotebookCellView[];
  readonly pyPercent: string; // py:percent rendering for diffs and LLM context
  readonly open: boolean; // true when read from the live editor model
}
export interface NotebookSelection {
  readonly path: string;
  readonly cellIds: readonly string[];
  readonly text: string;
}
export interface NotebookEditProposal {
  readonly notebookPath: string; // project-relative .ipynb
  readonly baseRevision: string; // revision the ops were computed against
  readonly ops: readonly CellOp[]; // 1..=50 ops
  readonly summary: string;
  readonly runAfterApply: boolean; // runs only the touched code cells; separate run approval
}
export type RunOutcome = "started" | "rejected" | "unavailable";
export interface StudioContext {
  readonly client: SquantClient; // SPEC-0015 §4.10 type
  readonly projectId: string;
  readonly activeNotebook: string | undefined;
  readNotebook(path: string): Promise<NotebookSnapshot>; // host asks the user once per notebook per session
  readSelection(): Promise<NotebookSelection | undefined>; // same read approval as the notebook it belongs to
  proposeEdit(p: NotebookEditProposal): Promise<"applied" | "rejected" | "conflict">; // host shows a cell-level diff and requires explicit approval every time
  runCells(path: string, cellIds: readonly string[]): Promise<RunOutcome>; // explicit per-run approval; live kernel when open, else JobKind::Notebook
  lastRunError(): Promise<{ readonly path: string; readonly cellId?: string; readonly traceback: string } | undefined>; // redacted, no approval (local, no data rows)
  openSqqEditor(initial?: { readonly text: string; readonly insertAt?: { readonly path: string; readonly index: number } }): void; // opens UI only, no gate
  onActiveNotebookChange(cb: (path: string | undefined) => void): () => void;
}
export interface StudioExtension {
  readonly id: string;
  readonly title: string;
  mount(container: HTMLElement, ctx: StudioContext): { unmount(): void; setVisible(visible: boolean): void };
}
