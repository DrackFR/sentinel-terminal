// Seeded demo `SquantClient` (SPEC-0016 §4.15): answers every op the M1 screens call from
// deterministic fixtures; Arrow payloads are real IPC streams built with `apache-arrow`.
import type { AppDescription, AppRunRequest, AppSummary, JobFinished, JobProgress } from "../apps/contracts";
import { JOB_TOPICS } from "../shared/wire";
import type { CreateFromExampleRequest, CreateFromExampleResult, ProjectSummary, ProjectTree } from "../shared/dto";
import { notebookRevision } from "../shared/revision";
import type { SquantClient, SquantEvent } from "../shared/squant-client";
import type { CellOp, NotebookSnapshot } from "../studio/extension-contract";
import { DEMO_APPS, type DemoOutput, findDemoApp } from "./apps";
import { DEMO_BASE_SEED } from "./apps/types";
import { demoDatasets, demoExamples, demoFields, demoFunctions, demoSqApi } from "./fixtures";
import { DEMO_ENV, DEMO_PROJECTS, type DemoCell, type DemoNotebook, type DemoProject } from "./projects";
import { compileDemo, runDemo } from "./query";
import { DEMO_AS_OF } from "./universe";

export const DEMO_SEED = DEMO_BASE_SEED;

export interface DemoClientOptions {
  readonly seed?: number;
  /** Delay before a run starts / between progress steps (ms). 0 in tests. */
  readonly stepMs?: number;
}

export class DemoOpError extends Error {
  constructor(
    readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = "DemoOpError";
  }
}

interface RunState {
  readonly id: string;
  outputs: readonly DemoOutput[] | undefined;
  cancelled: boolean;
  timer: ReturnType<typeof setTimeout> | undefined;
}

function cellsToPyPercent(cells: readonly DemoCell[]): string {
  return cells
    .map((c) => (c.type === "markdown" ? `# %% [markdown]\n${c.source.split("\n").map((l) => `# ${l}`.trimEnd()).join("\n")}` : `# %%\n${c.source}`))
    .join("\n\n");
}

function obj(payload: unknown): Record<string, unknown> {
  return typeof payload === "object" && payload !== null ? (payload as Record<string, unknown>) : {};
}

function str(payload: unknown, key: string): string {
  const v = obj(payload)[key];
  if (typeof v !== "string") throw new DemoOpError("E_PAYLOAD", `missing string field \`${key}\``);
  return v;
}

/** Wraps an async value so every op resolves on a later task (like real IPC). */
const later = <T>(v: () => T | Promise<T>): Promise<T> => new Promise((res, rej) => setTimeout(() => Promise.resolve().then(v).then(res, rej), 0));

export function createDemoSquantClient(opts: DemoClientOptions = {}): SquantClient & { readonly demoState: DemoState } {
  const seed = opts.seed ?? DEMO_SEED;
  const stepMs = opts.stepMs ?? (typeof window !== "undefined" && /jsdom/i.test(navigator.userAgent) ? 0 : 12);
  const state = new DemoState(seed);
  const listeners = new Set<(e: SquantEvent) => void>();
  const runs = new Map<string, RunState>();
  let runSeq = 0;
  const emit = (topic: string, payload: unknown): void => {
    for (const l of [...listeners]) l({ topic, payload });
  };

  const startRun = (req: AppRunRequest): { run_id: string } => {
    const app = findDemoApp(req.name);
    if (app === undefined) throw new DemoOpError("E_APP", `unknown app \`${req.name}\``);
    runSeq += 1;
    const run: RunState = { id: `run-${String(runSeq).padStart(4, "0")}`, outputs: undefined, cancelled: false, timer: undefined };
    runs.set(run.id, run);
    const asOf = req.as_of === "now" ? DEMO_AS_OF : req.as_of;
    const result = app.generate(req.params, { seed: DEMO_BASE_SEED + app.appIndex + (seed - DEMO_SEED), asOf });
    const total = result.progress?.total ?? 0;
    let done = 0;
    const finish = (): void => {
      if (run.cancelled) return;
      run.outputs = result.outputs;
      const fin: JobFinished = { run_id: run.id, status: "ok", outputs: result.outputs.map((o) => ({ id: o.id, kind: o.kind, rows: o.rows })) };
      emit(JOB_TOPICS.log, { run_id: run.id, level: "info", ts: asOf, message: `${app.spec.name} finished: ${result.outputs.length} outputs` });
      emit(JOB_TOPICS.finished, fin);
    };
    const step = (): void => {
      run.timer = undefined;
      if (run.cancelled) return;
      if (done < total) {
        done += 1;
        const p: JobProgress = { run_id: run.id, done, total, message: result.progress?.message(done, total) ?? `${done}/${total} completed` };
        emit(JOB_TOPICS.progress, p);
        run.timer = setTimeout(step, stepMs);
        return;
      }
      finish();
    };
    run.timer = setTimeout(() => {
      emit(JOB_TOPICS.started, { run_id: run.id, name: app.spec.name });
      emit(JOB_TOPICS.log, { run_id: run.id, level: "info", ts: asOf, message: `${app.spec.name}@${app.version} started (as_of ${asOf})` });
      step();
    }, stepMs);
    return { run_id: run.id };
  };

  const cancelRun = (runId: string): { cancelled: boolean } => {
    const run = runs.get(runId);
    if (run === undefined || run.outputs !== undefined || run.cancelled) return { cancelled: false };
    run.cancelled = true;
    if (run.timer !== undefined) clearTimeout(run.timer);
    run.timer = undefined;
    emit(JOB_TOPICS.finished, { run_id: runId, status: "cancelled", outputs: [] } satisfies JobFinished);
    return { cancelled: true };
  };

  const control = async (op: string, payload: unknown): Promise<unknown> => {
    switch (op) {
      case "studio.project.list":
        return state.projects.map((p) => p.summary);
      case "studio.project.open":
        return state.project(str(payload, "project_id")).summary;
      case "studio.project.tree": {
        const p = state.project(str(payload, "project_id"));
        return { project_id: p.summary.id, files: p.files, history: p.history } satisfies ProjectTree;
      }
      case "studio.project.create_from_example":
        return state.createFromExample(obj(payload) as unknown as CreateFromExampleRequest);
      case "studio.notebook.list":
        return state.project(str(payload, "project_id")).notebooks.map((n) => n.path);
      case "studio.notebook.read":
        return state.snapshot(str(payload, "project_id"), str(payload, "path"));
      case "studio.notebook.apply_ops": {
        const p = obj(payload);
        return state.applyOps(str(p, "project_id"), str(p, "path"), str(p, "base_revision"), (p["ops"] as readonly CellOp[] | undefined) ?? []);
      }
      case "studio.env.status":
        return DEMO_ENV;
      case "studio.examples.list":
        return demoExamples();
      case "studio.examples.get": {
        const id = str(payload, "example_id");
        const ex = demoExamples().find((e) => e.id === id);
        if (ex === undefined) throw new DemoOpError("E_EXAMPLE", `unknown example \`${id}\``);
        return ex;
      }
      case "studio.docs.sq_api":
        return demoSqApi();
      case "studio.app.list":
        return DEMO_APPS.map((a) => state.summary(a.spec.name));
      case "studio.app.describe":
        return state.describe(str(payload, "name"));
      case "studio.app.run":
        return startRun(obj(payload) as unknown as AppRunRequest);
      case "studio.job.cancel":
        return cancelRun(str(payload, "run_id"));
      case "studio.app.set_active":
      case "studio.app.rollback":
      case "studio.app.export":
        return { ok: true, demo: true };
      case "studio.app.unpublish":
        return state.hide(str(payload, "name"));
      case "studio.query.save": {
        const text = str(payload, "text");
        const res = compileDemo(text, demoFunctions(), demoFields());
        if (!res.ok && obj(payload)["save_with_errors"] !== true) return { saved: false, errors: res.errors };
        return { saved: true, path: str(payload, "path") };
      }
      case "catalog.functions":
        return demoFunctions();
      case "catalog.fields":
        return demoFields();
      case "catalog.datasets":
        // Nothing on the demo client is real data: every dataset is a seeded fixture (§4.15).
        return demoDatasets().map((d) => ({ ...d, available: false, state: "demo data only" as const }));
      case "query.compile":
        return compileDemo(str(payload, "text"), demoFunctions(), demoFields());
      default:
        throw new DemoOpError("E_OP", `demo client has no op \`${op}\``);
    }
  };

  const client = {
    demoState: state,
    control<TRes>(op: string, payload: unknown): Promise<TRes> {
      return later(() => control(op, payload) as Promise<TRes>);
    },
    arrow(op: string, payload: unknown): Promise<ArrayBuffer> {
      return later(() => {
        if (op === "studio.app.output") {
          const run = runs.get(str(payload, "run_id"));
          const out = run?.outputs?.find((o) => o.id === str(payload, "output_id"));
          if (out === undefined) throw new DemoOpError("E_OUTPUT", "unknown run or output");
          return out.arrow;
        }
        if (op === "query.run") {
          const text = str(payload, "text");
          const res = compileDemo(text, demoFunctions(), demoFields());
          if (!res.ok) throw new DemoOpError(res.errors[0]?.code ?? "E100", res.errors[0]?.message ?? "compile error");
          const limitRaw = obj(payload)["limit"];
          const asOf = /\bas_of\s+(\S+)/.exec(text)?.[1] ?? DEMO_AS_OF;
          return runDemo(text, typeof limitRaw === "number" ? limitRaw : 100, seed, asOf);
        }
        throw new DemoOpError("E_OP", `demo client has no arrow op \`${op}\``);
      });
    },
    events(onEvent: (e: SquantEvent) => void): Promise<() => Promise<void>> {
      listeners.add(onEvent);
      return Promise.resolve(() => {
        listeners.delete(onEvent);
        return Promise.resolve();
      });
    },
  };
  return client;
}

/** Mutable demo state (projects added from examples, in-memory notebook edits, hidden apps). */
export class DemoState {
  readonly projects: DemoProject[];
  private readonly hidden = new Set<string>();
  private readonly lastRun = new Map<string, string>();
  private created = 0;

  constructor(readonly seed: number) {
    this.projects = DEMO_PROJECTS.map((p) => ({ ...p, files: [...p.files], notebooks: p.notebooks.map((n) => ({ ...n, cells: [...n.cells] })) }));
  }

  project(id: string): DemoProject {
    const p = this.projects.find((x) => x.summary.id === id);
    if (p === undefined) throw new DemoOpError("E_PROJECT", `unknown project \`${id}\``);
    return p;
  }

  notebook(projectId: string, path: string): DemoNotebook {
    const nb = this.project(projectId).notebooks.find((n) => n.path === path);
    if (nb === undefined) throw new DemoOpError("E_NOTEBOOK", `unknown notebook \`${path}\``);
    return nb;
  }

  async snapshot(projectId: string, path: string): Promise<NotebookSnapshot> {
    const nb = this.notebook(projectId, path);
    return {
      path,
      revision: await notebookRevision(nb.cells),
      cells: nb.cells.map((c) => ({ id: c.id, type: c.type, source: c.source, ...(c.output !== undefined ? { outputSummary: c.output.slice(0, 2048) } : {}) })),
      pyPercent: cellsToPyPercent(nb.cells),
      open: false,
    };
  }

  /** Applies cell ops with the §4.8.1 revision rule (stale base → conflict, notebook untouched). */
  async applyOps(projectId: string, path: string, baseRevision: string, ops: readonly CellOp[]): Promise<{ status: "applied" | "conflict"; revision: string }> {
    const nb = this.notebook(projectId, path);
    const current = await notebookRevision(nb.cells);
    if (current !== baseRevision) return { status: "conflict", revision: current };
    if (ops.length < 1 || ops.length > 50) throw new DemoOpError("E_OPS", "1..=50 ops required");
    const cells = [...nb.cells];
    let seq = cells.length;
    for (const op of ops) {
      if (op.kind === "insert") {
        seq += 1;
        cells.splice(Math.max(0, Math.min(cells.length, op.index)), 0, { id: `ins-${seq}`, type: op.cellType, source: op.source });
      } else {
        const i = cells.findIndex((c) => c.id === op.cellId);
        if (i < 0) throw new DemoOpError("E_CELL", `unknown cell \`${op.cellId}\``);
        if (op.kind === "replace") cells[i] = { id: op.cellId, type: (cells[i] as DemoCell).type, source: op.source };
        else cells.splice(i, 1);
      }
    }
    const project = this.project(projectId);
    const idx = project.notebooks.findIndex((n) => n.path === path);
    (project.notebooks as DemoNotebook[])[idx] = { path, cells };
    return { status: "applied", revision: await notebookRevision(cells) };
  }

  createFromExample(req: CreateFromExampleRequest): CreateFromExampleResult {
    const ex = demoExamples().find((e) => e.id === req.example_id);
    if (ex === undefined) throw new DemoOpError("E_EXAMPLE", `unknown example \`${req.example_id}\``);
    const nbCells: DemoCell[] = [
      { id: "ex-1", type: "markdown", source: `# ${ex.title}\n\n${ex.description}` },
      { id: "ex-2", type: "code", source: `import squant as sq\n\nAS_OF = "${DEMO_AS_OF}"` },
    ];
    if (req.target === "new") {
      this.created += 1;
      const id = `01JF8Z6N4QDEM0EXAMP1E${String(this.created).padStart(5, "0")}`;
      const path = `notebooks/${ex.notebook}`;
      const summary: ProjectSummary = { id, name: ex.title, created_at: DEMO_AS_OF, profile: "numpy2", layers: ["data", "viz"], network: { policy: "denied" }, as_of_default: "now", allow_subprocess: false };
      this.projects.push({ summary, files: [{ path, folder: "notebooks" }], history: [{ id: "e".repeat(40), message: `Create from example ${ex.id}`, author: "Demo User", at: DEMO_AS_OF }], notebooks: [{ path, cells: nbCells }] });
      return { project_id: id, opened: [path] };
    }
    const project = this.project(req.target.project_id);
    const path = `examples/${ex.id}/${ex.notebook}`;
    if (!project.notebooks.some((n) => n.path === path)) {
      (project.files as { path: string; folder: string }[]).push({ path, folder: "examples" });
      (project.notebooks as DemoNotebook[]).push({ path, cells: nbCells });
    }
    return { project_id: project.summary.id, opened: [path] };
  }

  summary(name: string): AppSummary {
    const app = findDemoApp(name);
    if (app === undefined) throw new DemoOpError("E_APP", `unknown app \`${name}\``);
    const versions = app.origin === "builtin" ? [app.version] : ["1.0.0", "1.1.0", app.version];
    return {
      name: app.spec.name,
      title: app.spec.title,
      version: app.version,
      kind: "dot",
      origin: app.origin,
      pit: "guaranteed",
      signature: app.origin === "builtin" ? "unsigned" : "trusted",
      versions,
      last_run: this.lastRun.get(app.spec.name) ?? (app.origin === "builtin" ? null : "2026-12-07T14:10:00Z"),
      schedule: app.spec.name === "FSCORE" ? "0 22 * * 1-5 America/Sao_Paulo" : null,
      hidden: this.hidden.has(app.spec.name),
    };
  }

  describe(name: string): AppDescription {
    const app = findDemoApp(name);
    if (app === undefined) throw new DemoOpError("E_APP", `unknown app \`${name}\``);
    return { ...this.summary(name), commit: `b1d7e0${String(app.appIndex).padStart(2, "0")}c4a9f2e8d3b6a5c7e1f0d9b8a7c6e5f4d3c2b1a0`.slice(0, 40), env_fingerprint: DEMO_ENV.fingerprint, spec: app.spec };
  }

  hide(name: string): { hidden: boolean } {
    this.hidden.add(name.replace(/^\./, "").toUpperCase());
    return { hidden: true };
  }
}
