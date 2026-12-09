// Studio tab of `QNT` (SPEC-0016 §4.3.2, M1 shell): toolbar, Project Library (left, resizable
// 180–360 px), notebook tabs with the read-only demo preview (centre), right rail (resizable
// 260–520 px) with Run console · SQQ Builder · SQQ Reference · Environment · Publish · Schedules ·
// extension tabs, and the host-rendered approval cards of the extension host (§4.8).
import { EmptyState, KeyValue, Statement, Tabs } from "../../../ui";
import { createApprovalQueue } from "../shared/approval";
import { Disposer, el } from "../shared/dom";
import type { EnvStatus, ProjectSummary, ProjectTree } from "../shared/dto";
import type { SquantTabEnv, TabMount } from "../shared/env";
import type { SqqBuilderMount, SqqEnv, SqqReferenceMount } from "../sqq/api";
import { mountSqqBuilder } from "../sqq/builder";
import { mountSqqReference } from "../sqq/reference";
import { DEMO_EXTENSIONS } from "../demo/inspector-extension";
import { DEMO_AS_OF } from "../demo/universe";
import { type RunConsole, mountRunConsole } from "./console";
import type { NotebookSnapshot, StudioExtension } from "./extension-contract";
import { type ExtensionContext, type StudioHostState, createStudioContext, discoverExtensions } from "./extensions";
import { createLibrary } from "./library";
import { createNotebookPreview } from "./notebook-preview";
import { mountEnvironment, mountPublish, mountSchedules, networkText } from "./rail-panels";
import { createSplitter } from "./splitter";
import { createStudioToolbar } from "./toolbar";

export interface StudioMount extends TabMount {
  openProject(projectId: string, path?: string): void;
  openSqqBuilder(initial?: { readonly text: string }): void;
}

export interface StudioOptions {
  /** Extensions to mount (tests); default = discovered + the demo fixture extension on the demo client. */
  readonly extensions?: readonly StudioExtension[];
}

type RailTab = "console" | "builder" | "reference" | "environment" | "publish" | "schedules" | `ext:${string}`;

export function mountStudio(container: HTMLElement, env: SquantTabEnv, opts: StudioOptions = {}): StudioMount {
  const d = new Disposer();
  const client = env.client;
  const root = el("div", "sq-studio");
  root.dataset["sqPanel"] = "studio";
  container.append(root);

  let projects: ProjectSummary[] = [];
  let project: ProjectSummary | undefined;
  let tree: ProjectTree | undefined;
  let openTabs: string[] = [];
  let activePath: string | undefined;
  let centreMode: { kind: "notebook" } | { kind: "commit"; id: string } | { kind: "file"; path: string } = { kind: "notebook" };
  let visible = true;
  let asOf = "now";
  let present = false;
  const snapshots = new Map<string, NotebookSnapshot>();
  const activeListeners = new Set<(p: string | undefined) => void>();
  let loadSeq = 0;
  let builderSeeded = false;

  // ---- toolbar ----
  const toolbar = d.own(
    createStudioToolbar(
      {
        onProject: (id) => openProject(id),
        onSqqEditor: () => openSqqBuilder(),
        onAsOf: (v) => {
          asOf = v;
          paintStatus();
          consoleLog("info", `as_of set to ${v === "now" ? "now (resolved per run)" : v}; a live kernel restarts after confirmation.`);
        },
        onPresent: (on) => {
          present = on;
          preview.setPresent(on);
        },
        onPublish: () => selectRail("publish"),
        onHelp: () => env.showTab("help"),
        onFeatured: () => env.showTab("featured"),
        onNewNotebook: () => consoleLog("warn", "New notebook from a template arrives with the Studio core (M2)."),
      },
      "Python 3 (sandboxed)",
    ),
  );

  // ---- layout ----
  const body = el("div", "sq-studio__body");
  const left = el("div", "sq-studio__left");
  const centre = el("div", "sq-studio__centre");
  const right = el("div", "sq-studio__right");
  const leftSplit = d.own(createSplitter({ target: left, min: 180, max: 360, initial: 220, side: "left", label: "Resize project library" }));
  const rightSplit = d.own(createSplitter({ target: right, min: 260, max: 520, initial: 460, side: "right", label: "Resize right rail" }));
  body.append(left, leftSplit.el, centre, rightSplit.el, right);
  // 20px status line; the panel's "Demo data" badge sits at its right end.
  const statusLine = el("div", "sq-studio__status");
  statusLine.setAttribute("role", "status");
  root.append(toolbar.el, body, statusLine);
  const paintStatus = (): void => {
    const parts = [project?.name ?? "No project", activePath ?? "no notebook", `as_of ${asOf === "now" ? "now" : asOf}`, "Python 3 (sandboxed) · preview"];
    if (env.demo) parts.push("Demo data — deterministic sample values, not market data");
    statusLine.textContent = parts.join(" · ");
  };

  // ---- library ----
  const library = d.own(
    createLibrary({
      onProject: (id) => openProject(id),
      onFile: (path) => openFile(path),
      onCommit: (id) => {
        centreMode = { kind: "commit", id };
        paintCentre();
      },
      onNewFromExample: () => env.openHelp("examples"),
    }),
  );
  left.append(library.el);

  // ---- centre ----
  const nbTabsHost = el("div", "sq-studio__nbtabs");
  const centreBody = el("div", "sq-studio__centre-body");
  centre.append(nbTabsHost, centreBody);
  const preview = d.own(createNotebookPreview());
  let nbTabs: ReturnType<typeof Tabs> | undefined;
  let centreExtra: { destroy(): void }[] = [];
  preview.onSelectionChange(() => undefined);

  // ---- right rail ----
  const approvals = d.own(createApprovalQueue());
  const railTabsHost = el("div", "sq-studio__railtabs");
  const railBody = el("div", "sq-studio__railbody");
  right.append(railTabsHost, approvals.el, railBody);
  const extensions = opts.extensions ?? [...discoverExtensions(), ...(env.demo ? DEMO_EXTENSIONS : [])];
  const railItems: { id: RailTab; label: string }[] = [
    { id: "console", label: "Console" },
    { id: "builder", label: "SQQ Builder" },
    { id: "reference", label: "Reference" },
    { id: "environment", label: "Env" },
    { id: "publish", label: "Publish" },
    { id: "schedules", label: "Schedules" },
    ...extensions.map((x) => ({ id: `ext:${x.id}` as RailTab, label: x.title })),
  ];
  let railActive: RailTab = "console";
  const railMounts = new Map<RailTab, TabMount>();
  const railBoxes = new Map<RailTab, HTMLElement>();
  const contexts: ExtensionContext[] = [];
  const railTabs = d.own(Tabs({ items: railItems, activeId: railActive, size: "function", onSelect: (id) => selectRail(id as RailTab) }));
  for (const b of railTabs.el.querySelectorAll<HTMLElement>("[data-id]")) b.dataset["sqRailTab"] = b.dataset["id"] ?? "";
  railTabsHost.append(railTabs.el);

  const consoleNow = (): string => (env.demo ? DEMO_AS_OF : new Date().toISOString());
  let runConsole: RunConsole | undefined;
  const pendingLogs: [("info" | "warn" | "error"), string][] = [];
  function consoleLog(level: "info" | "warn" | "error", msg: string): void {
    if (runConsole === undefined) pendingLogs.push([level, msg]);
    else runConsole.log(level, msg);
  }

  const sqqEnv: SqqEnv = {
    client,
    demo: env.demo,
    projectId: () => project?.id,
    defaultAsOf: () => (asOf === "now" ? (env.demo ? DEMO_AS_OF : new Date().toISOString().replace(/\.\d+Z$/, "Z")) : asOf),
    openInBuilder: (text) => openSqqBuilder({ text }),
    openReference: (name) => {
      selectRail("reference");
      (railMounts.get("reference") as SqqReferenceMount | undefined)?.show(name);
    },
  };

  const hostState: StudioHostState = {
    projectId: () => project?.id ?? "",
    activeNotebook: () => activePath,
    selection: () => (activePath === undefined ? undefined : { path: activePath, cellIds: preview.selection() }),
    onActiveNotebookChange: (cb) => {
      activeListeners.add(cb);
      return () => activeListeners.delete(cb);
    },
    refresh: (path) => void loadNotebook(path),
    openSqqEditor: (initial) => openSqqBuilder(initial),
    network: () => (project === undefined ? "denied" : networkText(project)),
    lastRunError: () => undefined,
    log: (level, msg) => consoleLog(level, msg),
  };

  const ensureRail = (id: RailTab): TabMount => {
    const hit = railMounts.get(id);
    if (hit !== undefined) return hit;
    const box = el("div", "sq-studio__railpane");
    box.dataset["railPane"] = id;
    railBody.append(box);
    railBoxes.set(id, box);
    let m: TabMount;
    if (id === "console") {
      runConsole = mountRunConsole(box, client, consoleNow);
      for (const [lvl, msg] of pendingLogs.splice(0)) runConsole.log(lvl, msg);
      m = runConsole;
    } else if (id === "builder") m = mountSqqBuilder(box, sqqEnv);
    else if (id === "reference") m = mountSqqReference(box, sqqEnv);
    else if (id === "environment") m = mountEnvironment(box, client, () => project);
    else if (id === "publish") m = mountPublish(box, client, () => project);
    else if (id === "schedules") m = mountSchedules(box, client);
    else {
      const ext = extensions.find((x) => `ext:${x.id}` === id) as StudioExtension;
      const ctx = createStudioContext({ client, approvals, requester: ext, state: hostState });
      contexts.push(ctx);
      try {
        m = ext.mount(box, ctx);
      } catch {
        box.append(d.own(Statement({ lead: `${ext.title} failed to start.`, rest: "The extension threw while mounting.", size: "sm" })).el);
        m = { setVisible: () => undefined, unmount: () => undefined };
      }
    }
    railMounts.set(id, m);
    return m;
  };

  function selectRail(id: RailTab): void {
    railActive = id;
    ensureRail(id);
    railTabs.update({ activeId: id });
    for (const b of railTabs.el.querySelectorAll<HTMLElement>("[data-id]")) b.dataset["sqRailTab"] = b.dataset["id"] ?? "";
    for (const [rid, box] of railBoxes) {
      box.hidden = rid !== id;
      railMounts.get(rid)?.setVisible(rid === id && visible);
    }
  }

  function openSqqBuilder(initial?: { readonly text: string }): void {
    selectRail("builder");
    const b = railMounts.get("builder") as SqqBuilderMount;
    if (initial !== undefined) b.load(initial.text);
    else if (!builderSeeded) {
      // SQQ Editor from the toolbar: start from the active notebook's first `%%sqq` cell, if any.
      const snap = activePath === undefined ? undefined : snapshots.get(activePath);
      const cell = snap?.cells.find((c) => c.type === "code" && /^%%sqq\b/.test(c.source));
      if (cell !== undefined) b.load(cell.source.split("\n").slice(1).join("\n"));
    }
    builderSeeded = true;
    b.focus();
  }

  // ---- centre painting ----
  const counts = (snap: NotebookSnapshot): Map<string, number> => {
    const m = new Map<string, number>();
    let n = 0;
    for (const c of snap.cells) if (c.type === "code") m.set(c.id, (n += 1));
    return m;
  };

  function paintCentre(): void {
    for (const c of centreExtra) c.destroy();
    centreExtra = [];
    nbTabs?.destroy();
    nbTabs = undefined;
    nbTabsHost.replaceChildren();
    if (openTabs.length > 0) {
      nbTabs = Tabs({
        items: openTabs.map((p) => ({ id: p, label: p.split("/").pop() ?? p })),
        activeId: centreMode.kind === "notebook" ? (activePath ?? openTabs[0] ?? "") : "",
        size: "title",
        onSelect: (id) => {
          centreMode = { kind: "notebook" };
          void showNotebook(id);
        },
      });
      for (const b of nbTabs.el.querySelectorAll<HTMLElement>("[data-id]")) b.dataset["sqNotebookTab"] = b.dataset["id"] ?? "";
      nbTabsHost.append(nbTabs.el);
    }
    centreBody.replaceChildren();
    if (centreMode.kind === "commit") {
      const id = centreMode.id;
      const c = tree?.history.find((x) => x.id === id);
      const kv = KeyValue({ groups: [{ title: "Commit", rows: [{ key: "Message", value: c?.message ?? id }, { key: "Author", value: c?.author ?? "—" }, { key: "Date", value: c?.at ?? "—" }, { key: "Id", value: id.slice(0, 12) }] }] });
      const st = Statement({ lead: "Diffs of the paired .py twins", rest: "arrive with the Studio core (M2).", size: "sm" });
      centreExtra.push(kv, st);
      const box = el("div", "sq-studio__info");
      box.append(kv.el, st.el);
      centreBody.append(box);
      return;
    }
    if (centreMode.kind === "file") {
      const st = Statement({ lead: centreMode.path, rest: "File previews other than notebooks arrive with the Studio core (M2).", size: "sm" });
      centreExtra.push(st);
      const box = el("div", "sq-studio__info");
      box.append(st.el);
      centreBody.append(box);
      return;
    }
    const snap = activePath === undefined ? undefined : snapshots.get(activePath);
    if (snap === undefined) {
      const empty = EmptyState({ lead: "No notebook open.", rest: "Open one from the Project Library or add an example from the Help Center.", actions: [{ label: "Browse examples", onClick: () => env.openHelp("examples") }] });
      centreExtra.push(empty);
      centreBody.append(empty.el);
      return;
    }
    preview.show(snap, counts(snap));
    preview.setPresent(present);
    centreBody.append(preview.el);
  }

  async function loadNotebook(path: string): Promise<void> {
    if (project === undefined) return;
    const pid = project.id;
    try {
      const snap = await client.control<NotebookSnapshot>("studio.notebook.read", { project_id: pid, path });
      if (d.disposed || project?.id !== pid) return;
      snapshots.set(path, snap);
      if (activePath === path && centreMode.kind === "notebook") paintCentre();
    } catch {
      consoleLog("error", `Could not read ${path}.`);
    }
  }

  async function showNotebook(path: string): Promise<void> {
    if (!openTabs.includes(path)) openTabs = [...openTabs, path];
    activePath = path;
    centreMode = { kind: "notebook" };
    for (const cb of activeListeners) cb(path);
    paintLibrary();
    paintCentre();
    if (!snapshots.has(path)) await loadNotebook(path);
  }

  function openFile(path: string): void {
    if (path.endsWith(".ipynb")) void showNotebook(path);
    else if (/\.sqq$/.test(path)) {
      centreMode = { kind: "file", path };
      paintCentre();
    } else {
      centreMode = { kind: "file", path };
      paintCentre();
    }
  }

  function paintLibrary(): void {
    paintStatus();
    if (project === undefined) return;
    const activeItem = centreMode.kind === "commit" ? `c:${centreMode.id}` : activePath !== undefined ? `f:${activePath}` : undefined;
    library.render(projects, project, tree, activeItem);
  }

  async function openProject(projectId: string, path?: string): Promise<void> {
    const seq = (loadSeq += 1);
    env.host?.setBusy(true);
    root.dataset["busy"] = "true";
    try {
      if (projects.length === 0 || !projects.some((p) => p.id === projectId)) projects = await client.control<ProjectSummary[]>("studio.project.list", {});
      const p = await client.control<ProjectSummary>("studio.project.open", { project_id: projectId });
      const t = await client.control<ProjectTree>("studio.project.tree", { project_id: projectId });
      if (d.disposed || seq !== loadSeq) return;
      const switched = project?.id !== p.id;
      project = p;
      tree = t;
      if (switched) {
        // Read grants and pending approvals never cross a project switch (§4.8.1).
        for (const c of contexts) c.resetReads();
        approvals.rejectAll();
        snapshots.clear();
        openTabs = [];
        activePath = undefined;
      }
      toolbar.setProjects(projects, p.id);
      toolbar.setProject(p);
      if (switched) consoleLog("info", `Opened project "${p.name}" · ${t.files.length} files · ${t.history.length} commits · network ${networkText(p)}`);
      asOf = p.as_of_default;
      const nb = path ?? (switched ? t.files.find((f) => f.path.endsWith(".ipynb"))?.path : activePath);
      paintLibrary();
      if (nb !== undefined) await showNotebook(nb);
      else paintCentre();
    } catch {
      consoleLog("error", "Could not open the project.");
    } finally {
      if (seq === loadSeq) {
        env.host?.setBusy(false);
        delete root.dataset["busy"];
      }
    }
  }

  // ---- keyboard ----
  d.on<KeyboardEvent>(root, "keydown", (ev) => {
    if (ev.ctrlKey && ev.shiftKey && (ev.key === "E" || ev.key === "e")) {
      ev.preventDefault();
      openSqqBuilder();
    }
  });

  // ---- boot ----
  selectRail("console");
  consoleLog("info", `Studio ready · kernel Python 3 (sandboxed) · ${env.demo ? "demo client" : "live client"}`);
  void client.control<EnvStatus>("studio.env.status", {}).then((e) => {
    if (d.disposed) return;
    toolbar.setEnv(e);
    consoleLog("info", `Environment ${e.profile} · ${e.fingerprint} verified · layers ${e.layers.join(", ")}`);
  });
  void (async () => {
    try {
      projects = await client.control<ProjectSummary[]>("studio.project.list", {});
      if (d.disposed) return;
      toolbar.setProjects(projects, projects[0]?.id ?? "");
      const first = projects[0];
      if (first !== undefined) await openProject(first.id);
      else paintCentre();
    } catch {
      consoleLog("error", "Project list unavailable.");
      paintCentre();
    }
  })();

  return {
    openProject: (id, path) => void openProject(id, path),
    openSqqBuilder,
    setVisible(v) {
      visible = v;
      root.hidden = !v;
      for (const [rid, m] of railMounts) m.setVisible(v && rid === railActive);
    },
    unmount() {
      for (const c of contexts) c.resetReads();
      for (const m of railMounts.values()) m.unmount();
      railMounts.clear();
      for (const c of centreExtra) c.destroy();
      nbTabs?.destroy();
      d.dispose();
      root.remove();
    },
  };
}
