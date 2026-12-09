// Studio extension host (frozen for SPEC-0018, SPEC-0016 §4.8.1). Extensions are discovered from
// `../*/studio-extension.ts` (export `STUDIO_EXTENSIONS`). Every Read / Edit / Run an extension asks
// for passes a host-rendered approval card first; the host, never the extension, enforces the gates.
// M1 applies edits to the demo client's in-memory notebooks with the §4.8.2 revision rule.
import type { ApprovalQueue } from "../shared/approval";
import { el } from "../shared/dom";
import type { SquantClient } from "../shared/squant-client";
import type { CellOp, NotebookEditProposal, NotebookSelection, NotebookSnapshot, RunOutcome, StudioContext, StudioExtension } from "./extension-contract";

export type { CellOp, NotebookCellView, NotebookEditProposal, NotebookSelection, NotebookSnapshot, RunOutcome, StudioContext, StudioExtension } from "./extension-contract";

const discovered: Readonly<Record<string, unknown>> = import.meta.glob("../*/studio-extension.ts", { eager: true });

function isExtension(v: unknown): v is StudioExtension {
  return typeof v === "object" && v !== null && typeof (v as StudioExtension).id === "string" && typeof (v as StudioExtension).title === "string" && typeof (v as StudioExtension).mount === "function";
}

/** `STUDIO_EXTENSIONS` of every module in the map (path order), invalid entries skipped. */
export function discoverExtensions(modules: Readonly<Record<string, unknown>> = discovered): StudioExtension[] {
  const out: StudioExtension[] = [];
  for (const path of Object.keys(modules).sort()) {
    const mod = modules[path];
    const list = typeof mod === "object" && mod !== null ? (mod as Record<string, unknown>)["STUDIO_EXTENSIONS"] : undefined;
    if (Array.isArray(list)) for (const x of list) if (isExtension(x) && !out.some((e) => e.id === x.id)) out.push(x);
  }
  return out;
}

/** What the Studio shell exposes to the extension host. */
export interface StudioHostState {
  projectId(): string;
  activeNotebook(): string | undefined;
  /** Selected cells of the active notebook, if any. */
  selection(): { readonly path: string; readonly cellIds: readonly string[] } | undefined;
  onActiveNotebookChange(cb: (path: string | undefined) => void): () => void;
  /** Re-reads a notebook after an applied edit. */
  refresh(path: string): void;
  openSqqEditor(initial?: { readonly text: string; readonly insertAt?: { readonly path: string; readonly index: number } }): void;
  /** Human-readable project network policy for Run cards ("denied" / "2 hosts"). */
  network(): string;
  lastRunError(): { readonly path: string; readonly cellId?: string; readonly traceback: string } | undefined;
  log(level: "info" | "warn" | "error", message: string): void;
}

export interface ExtensionContext extends StudioContext {
  /** Forgets Read grants (project switch, QNT unmount). */
  resetReads(): void;
}

const bytes = (s: string): number => new TextEncoder().encode(s).length;

/** Source lines with a +/− gutter (one row per line; `is-before` = removed, `is-after` = added). */
function codeBlock(text: string, cls: string): HTMLElement {
  const box = el("div", `sq-code sq-diff__src ${cls}`);
  const mark = cls === "is-before" ? "−" : "+";
  for (const line of text.split(/\r?\n/)) {
    const row = el("div", "sq-diff__line");
    row.append(el("span", "sq-diff__g", mark), el("span", "sq-diff__t", line === "" ? " " : line));
    box.append(row);
  }
  return box;
}

/** Cell-level diff body of an Edit card: before/after source in the code font, insert/delete markers. */
export function diffBody(snapshot: NotebookSnapshot, ops: readonly CellOp[]): HTMLElement {
  const box = el("div", "sq-diff");
  for (const op of ops) {
    const row = el("div", `sq-diff__op sq-diff__op--${op.kind}`);
    if (op.kind === "insert") {
      row.append(el("div", "sq-diff__label", `Insert ${op.cellType} cell at position ${op.index + 1}`), codeBlock(op.source, "is-after"));
    } else {
      const i = snapshot.cells.findIndex((c) => c.id === op.cellId);
      const before = snapshot.cells[i]?.source ?? "";
      if (op.kind === "replace") row.append(el("div", "sq-diff__label", `Replace cell ${i + 1}`), codeBlock(before, "is-before"), codeBlock(op.source, "is-after"));
      else row.append(el("div", "sq-diff__label", `Delete cell ${i + 1}`), codeBlock(before, "is-before"));
    }
    box.append(row);
  }
  return box;
}

export function createStudioContext(o: { readonly client: SquantClient; readonly approvals: ApprovalQueue; readonly requester: StudioExtension; readonly state: StudioHostState }): ExtensionContext {
  const { client, approvals, state } = o;
  const who = o.requester.title;
  const granted = new Set<string>();
  const read = (path: string): Promise<NotebookSnapshot> => client.control<NotebookSnapshot>("studio.notebook.read", { project_id: state.projectId(), path });

  const ensureRead = async (path: string): Promise<NotebookSnapshot> => {
    const snap = await read(path);
    const key = `${state.projectId()}|${path}`;
    if (granted.has(key)) return snap;
    const ok = await approvals.request({
      kind: "read",
      requester: who,
      title: `Read ${path}`,
      facts: [
        ["Notebook", path],
        ["Cells", String(snap.cells.length)],
        ["Size", `${bytes(snap.pyPercent).toLocaleString("en-US")} bytes`],
      ],
      approveLabel: "Allow for this session",
    });
    if (!ok) throw new Error("read rejected");
    granted.add(key);
    return snap;
  };

  const runCells = async (path: string, cellIds: readonly string[]): Promise<RunOutcome> => {
    let snap: NotebookSnapshot;
    try {
      snap = await read(path);
    } catch {
      return "unavailable";
    }
    const idx = cellIds.map((id) => snap.cells.findIndex((c) => c.id === id));
    if (idx.length === 0 || idx.some((i) => i < 0)) return "unavailable";
    const k = Math.max(...idx);
    const requested = [...idx].sort((a, b) => a - b).map((i) => String(i + 1));
    const ok = await approvals.request({
      kind: "run",
      requester: who,
      title: `Run ${cellIds.length} cell${cellIds.length === 1 ? "" : "s"} of ${path}`,
      facts: [
        ["Where", "Headless job (notebook not open in a live editor)"],
        ["Cells", `runs cells 1–${k + 1} (requested: ${requested.join(", ")})`],
        ["Network", state.network()],
      ],
      approveLabel: "Run",
    });
    if (!ok) return "rejected";
    state.log("info", `${who}: run of cells 1–${k + 1} of ${path} approved (demo: no kernel in this build)`);
    return "started";
  };

  const ctx: ExtensionContext = {
    client,
    get projectId() {
      return state.projectId();
    },
    get activeNotebook() {
      return state.activeNotebook();
    },
    readNotebook: (path) => ensureRead(path),
    async readSelection(): Promise<NotebookSelection | undefined> {
      const sel = state.selection();
      if (sel === undefined || sel.cellIds.length === 0) return undefined;
      const snap = await ensureRead(sel.path);
      const text = snap.cells
        .filter((c) => sel.cellIds.includes(c.id))
        .map((c) => c.source)
        .join("\n\n");
      return { path: sel.path, cellIds: [...sel.cellIds], text };
    },
    async proposeEdit(p: NotebookEditProposal) {
      if (p.ops.length < 1 || p.ops.length > 50) return "rejected";
      const snap = await read(p.notebookPath);
      if (snap.revision !== p.baseRevision) return "conflict";
      const ok = await approvals.request({
        kind: "edit",
        requester: who,
        title: p.summary,
        facts: [
          ["Notebook", p.notebookPath],
          ["Operations", String(p.ops.length)],
          ["Base revision", p.baseRevision.slice(0, 12)],
        ],
        body: diffBody(snap, p.ops),
        approveLabel: "Apply",
      });
      if (!ok) return "rejected";
      const res = await client.control<{ status: "applied" | "conflict"; revision: string }>("studio.notebook.apply_ops", {
        project_id: state.projectId(),
        path: p.notebookPath,
        base_revision: p.baseRevision,
        ops: p.ops,
      });
      if (res.status === "conflict") return "conflict";
      state.refresh(p.notebookPath);
      state.log("info", `${who}: applied "${p.summary}" to ${p.notebookPath} (revision ${res.revision.slice(0, 12)})`);
      if (p.runAfterApply) {
        const after = await read(p.notebookPath);
        const touched = p.ops.flatMap((op) => (op.kind === "replace" ? [op.cellId] : []));
        const inserted = after.cells.filter((c) => !snap.cells.some((s) => s.id === c.id)).map((c) => c.id);
        const code = [...touched, ...inserted].filter((id) => after.cells.find((c) => c.id === id)?.type === "code");
        if (code.length > 0) void runCells(p.notebookPath, code);
      }
      return "applied";
    },
    runCells,
    lastRunError: () => Promise.resolve(state.lastRunError()),
    openSqqEditor: (initial) => state.openSqqEditor(initial),
    onActiveNotebookChange: (cb) => state.onActiveNotebookChange(cb),
    resetReads() {
      granted.clear();
    },
  };
  return ctx;
}
