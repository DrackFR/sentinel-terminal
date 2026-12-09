// Demo fixture `StudioExtension` ("Inspector"): exercises every StudioContext call against the
// demo notebooks so the host's approval gates are visible and testable in M1. Mounted by the Studio
// only on the demo client (not exported as `STUDIO_EXTENSIONS`, so it is never auto-discovered).
import { Button, Statement } from "../../../ui";
import { Disposer, el } from "../shared/dom";
import type { StudioContext, StudioExtension } from "../studio/extension-contract";

export const INSPECTOR_EXTENSION: StudioExtension = {
  id: "inspector",
  title: "Inspector",
  mount(container: HTMLElement, ctx: StudioContext) {
    const d = new Disposer();
    const root = el("div", "sq-inspector");
    root.dataset["sqPanel"] = "inspector";
    const intro = d.own(Statement({ lead: "Inspector.", rest: "A demo extension: every read, edit and run below asks for your approval first.", size: "sm" }));
    const active = el("div", "sq-inspector__active");
    const out = el("pre", "sq-code sq-inspector__out");
    const status = el("div", "sq-inspector__status");
    const paintActive = (p: string | undefined): void => {
      active.textContent = p === undefined ? "No active notebook" : `Active: ${p}`;
    };
    paintActive(ctx.activeNotebook);
    d.add(ctx.onActiveNotebookChange(paintActive));
    const act = (label: string, id: string, fn: () => Promise<string>): HTMLElement => {
      const b = d.own(
        Button({
          label,
          variant: "outline",
          size: "sm",
          onClick: () => {
            status.textContent = "Waiting for approval…";
            void fn().then(
              (s) => {
                status.textContent = s;
              },
              () => {
                status.textContent = "Rejected.";
              },
            );
          },
        }),
      );
      b.el.dataset["sqAction"] = id;
      return b.el;
    };
    const actions = el("div", "sq-inspector__actions");
    actions.append(
      act("Read notebook", "inspect-read", async () => {
        const path = ctx.activeNotebook;
        if (path === undefined) return "Open a notebook first.";
        const snap = await ctx.readNotebook(path);
        out.textContent = snap.pyPercent.slice(0, 1600);
        return `${snap.cells.length} cells · revision ${snap.revision.slice(0, 12)}`;
      }),
      act("Explain selection", "inspect-selection", async () => {
        const sel = await ctx.readSelection();
        if (sel === undefined) return "Select a cell in the notebook first.";
        out.textContent = sel.text;
        return `${sel.cellIds.length} cell(s) selected`;
      }),
      act("Add a notes cell", "inspect-edit", async () => {
        const path = ctx.activeNotebook;
        if (path === undefined) return "Open a notebook first.";
        const snap = await ctx.readNotebook(path);
        const sel = await ctx.readSelection();
        const at = sel === undefined ? snap.cells.length : Math.max(...sel.cellIds.map((id) => snap.cells.findIndex((c) => c.id === id))) + 1;
        const r = await ctx.proposeEdit({
          notebookPath: path,
          baseRevision: snap.revision,
          ops: [{ kind: "insert", index: at, cellType: "markdown", source: "### Notes\n\nReviewed in the Inspector (demo)." }],
          summary: "Insert a notes cell",
          runAfterApply: false,
        });
        return `Edit ${r}.`;
      }),
      act("Run selected cells", "inspect-run", async () => {
        const sel = await ctx.readSelection();
        if (sel === undefined) return "Select a cell in the notebook first.";
        return `Run ${await ctx.runCells(sel.path, sel.cellIds)}.`;
      }),
      act("Open in SQQ Editor", "inspect-sqq", () => {
        ctx.openSqqEditor({ text: 'universe members("IDX:DEMO50") | select pe = val.pe | as_of 2026-12-07T21:00:00Z' });
        return Promise.resolve("Builder opened.");
      }),
    );
    root.append(intro.el, active, actions, status, out);
    container.append(root);
    return {
      setVisible(v) {
        root.hidden = !v;
      },
      unmount() {
        d.dispose();
        root.remove();
      },
    };
  },
};

export const DEMO_EXTENSIONS: readonly StudioExtension[] = [INSPECTOR_EXTENSION];
