// Demo fixture `StudioExtension` ("Inspector"): exercises every StudioContext call against the
// demo notebooks so the host's approval gates are visible and testable in M1. Mounted by the Studio
// only on the demo client (not exported as `STUDIO_EXTENSIONS`, so it is never auto-discovered).
import { Button, Statement, icon } from "../../../ui";
import { Disposer, el } from "../shared/dom";
import type { StudioContext, StudioExtension } from "../studio/extension-contract";

type Gate = "Read" | "Edit" | "Run" | "No gate";

export const INSPECTOR_EXTENSION: StudioExtension = {
  id: "inspector",
  title: "Inspector",
  mount(container: HTMLElement, ctx: StudioContext) {
    const d = new Disposer();
    const root = el("div", "sq-inspector");
    root.dataset["sqPanel"] = "inspector";
    const head = el("div", "sq-railhead");
    const desc = el("span", "sq-railhead__desc", "demo extension");
    desc.title = "demo extension";
    head.append(el("span", "sq-railhead__title", "Inspector"), desc, el("span", "sq-railhead__meta", "host-gated"));
    const intro = d.own(Statement({ lead: "Every read, edit and run asks first.", rest: "Approval cards open above the rail; nothing happens until you approve.", size: "sm" }));
    const active = el("div", "sq-inspector__active");
    const activeText = el("span", "sq-inspector__path");
    active.append(icon("doc", 12), activeText);
    const out = el("pre", "sq-code sq-inspector__out");
    const status = el("div", "sq-inspector__status");
    status.setAttribute("role", "status");
    const paintActive = (p: string | undefined): void => {
      activeText.textContent = p === undefined ? "No active notebook" : p;
      active.title = p ?? "";
      active.classList.toggle("is-empty", p === undefined);
    };
    paintActive(ctx.activeNotebook);
    d.add(ctx.onActiveNotebookChange(paintActive));
    const act = (label: string, id: string, gate: Gate, fn: () => Promise<string>): HTMLElement => {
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
      const row = el("div", "sq-inspector__act");
      row.append(b.el, el("span", `sq-inspector__gate${gate === "No gate" ? " is-free" : ""}`, gate));
      return row;
    };
    const actions = el("div", "sq-inspector__actions");
    actions.append(
      act("Read notebook", "inspect-read", "Read", async () => {
        const path = ctx.activeNotebook;
        if (path === undefined) return "Open a notebook first.";
        const snap = await ctx.readNotebook(path);
        out.textContent = snap.pyPercent.slice(0, 1600);
        return `${snap.cells.length} cells · revision ${snap.revision.slice(0, 12)}`;
      }),
      act("Explain selection", "inspect-selection", "Read", async () => {
        const sel = await ctx.readSelection();
        if (sel === undefined) return "Select a cell in the notebook first.";
        out.textContent = sel.text;
        return `${sel.cellIds.length} cell(s) selected`;
      }),
      act("Add a notes cell", "inspect-edit", "Edit", async () => {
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
      act("Run selected cells", "inspect-run", "Run", async () => {
        const sel = await ctx.readSelection();
        if (sel === undefined) return "Select a cell in the notebook first.";
        return `Run ${await ctx.runCells(sel.path, sel.cellIds)}.`;
      }),
      act("Open in SQQ Editor", "inspect-sqq", "No gate", () => {
        ctx.openSqqEditor({ text: 'universe members("IDX:DEMO50") | select pe = val.pe | as_of 2026-12-07T21:00:00Z' });
        return Promise.resolve("Builder opened.");
      }),
    );
    root.append(head, intro.el, active, actions, status, out);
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
