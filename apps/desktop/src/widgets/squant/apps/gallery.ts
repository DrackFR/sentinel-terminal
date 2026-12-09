// `WIDGETS` gallery (SPEC-0016 §4.5, A1-r1: UI-kit DataTable, static list): registered apps with
// name, title, version, kind, origin (incl. builtin), PIT state, signature, last run and schedule;
// actions open · set active version · rollback · export · unpublish (hide for built-ins).
import { Button, Chip, DataTable, DemoBadge, KeyValue, Select, StatFigure, Statement, getPanelHost } from "../../../ui";
import type { WidgetMountContext } from "../../../registry/contracts";
import { DEMO_AS_OF } from "../demo/universe";
import { type PickedClient, pickSquantClient } from "../shared/client";
import { Disposer, el } from "../shared/dom";
import { demoFreshness } from "../shared/freshness";
import { arrowInfo, renderOptions } from "../shared/arrow";
import type { SquantEvent } from "../shared/squant-client";
import { type AppDescription, type AppRunStarted, type AppSummary, JOB_TOPICS, type OutputRendererHandle, type OutputSpec, type ParamSpec } from "./contracts";
import { mountDotApp } from "./host";
import { defaultValue, initialValues, kindName } from "./params";
import { findRenderer } from "./renderers";

export interface GalleryOptions {
  readonly client?: PickedClient;
}

function chip(text: string, tone: "neutral" | "accent" | "warn" | "up" = "neutral", kind: "tag" | "code" = "tag"): HTMLElement {
  return Chip({ text, kind, tone }).el;
}

/** SPEC-0016 §4.5 (A1-r4 proposed badge text): the manifest value stays guaranteed/unverified. */
function pitChip(pit: AppSummary["pit"]): HTMLElement {
  const c = chip(pit === "guaranteed" ? "PIT · lint-checked" : "UNVERIFIED", pit === "guaranteed" ? "up" : "warn");
  c.title = pit === "guaranteed" ? "Uses only point-in-time-guaranteed SQuant APIs, as far as the publish lint can see" : "Uses raw readers or other APIs the publish lint cannot verify as point-in-time";
  return c;
}

export function mountWidgetsGallery(container: HTMLElement, ctx: WidgetMountContext, opts: GalleryOptions = {}): { unmount(): void; setVisible(v: boolean): void } {
  const d = new Disposer();
  const host = getPanelHost(container);
  const picked = opts.client ?? pickSquantClient();
  const client = picked.client;
  const root = el("div", "sq-root sq-gallery");
  root.dataset["sqPanel"] = "widgets";
  const intro = d.own(Statement({ lead: "SQuant apps.", rest: "Published dot-apps and the seven built-in samples. Open one, pin a version or roll back.", size: "sm" }));
  const head = el("div", "sq-gallery__head");
  const stats = el("div", "sq-gallery__stats");
  head.append(intro.el, stats);
  let statParts: { destroy(): void }[] = [];
  const paintStats = (): void => {
    for (const p of statParts) p.destroy();
    statParts = [];
    const shown = apps.filter((a) => !a.hidden);
    const last = apps.map((a) => a.last_run).filter((x): x is string => x !== null).sort().at(-1);
    const figs: [string, string, string?][] = [
      ["Apps", String(shown.length), `${apps.length - shown.length} hidden`],
      ["Built-in", String(shown.filter((a) => a.origin === "builtin").length), "sample apps"],
      ["Local", String(shown.filter((a) => a.origin === "local").length), "published here"],
      ["Scheduled", String(shown.filter((a) => a.schedule !== null).length), "while Sentinel runs"],
      ["Last run", last === undefined ? "—" : last.slice(11, 16), last === undefined ? "no runs yet" : last.slice(0, 10)],
    ];
    stats.replaceChildren(
      ...figs.map(([label, value, sub]) => {
        const f = StatFigure({ label, value, size: "h3" });
        statParts.push(f);
        const cell = el("div", "sq-gallery__stat");
        cell.append(f.el);
        if (sub !== undefined) cell.append(el("div", "sq-gallery__stat-sub", sub));
        return cell;
      }),
    );
  };
  const actions = el("div", "sq-gallery__actions");
  const tableHost = el("div", "sq-gallery__table");
  const detail = el("aside", "sq-gallery__detail");
  const main = el("div", "sq-gallery__main");
  const leftCol = el("div", "sq-gallery__left");
  const previewBox = el("section", "sq-gallery__preview");
  leftCol.append(tableHost, previewBox);
  main.append(leftCol, detail);
  // ---- live preview of the selected app's main view (latest run with default params) ----
  let previewHandles: OutputRendererHandle[] = [];
  let previewRun: string | undefined;
  let previewSeq = 0;
  const clearPreview = (): void => {
    for (const h of previewHandles) h.dispose();
    previewHandles = [];
    previewBox.replaceChildren();
  };
  const previewEmpty = (lead: string, rest: string): void => {
    clearPreview();
    const st = Statement({ lead, rest, size: "sm" });
    detailParts.push(st);
    previewBox.append(st.el);
  };
  const paintPreview = async (desc: AppDescription): Promise<void> => {
    const seq = (previewSeq += 1);
    if (previewRun !== undefined) void client.control("studio.job.cancel", { run_id: previewRun }).catch(() => undefined);
    previewRun = undefined;
    if (!picked.demo) {
      previewEmpty("Live preview.", "Previews of the latest scheduled run arrive with the Studio core (M2).");
      return;
    }
    clearPreview();
    const head = el("header", "sq-gallery__preview-head");
    head.append(el("span", "sq-label", `Preview · .${desc.name}`), el("span", "sq-gallery__preview-sub", "default parameters · latest demo run"));
    const grid = el("div", "sq-gallery__preview-grid");
    previewBox.append(head, grid);
    const main = desc.spec.outputs.filter((o) => (o.tab ?? "") === "");
    const pick = (main.length > 0 ? main : desc.spec.outputs.filter((o) => o.tab === desc.spec.outputs[0]?.tab)).filter((o) => findRenderer(o.kind) !== undefined && o.kind !== "Text").slice(0, 2);
    const frames = pick.map((o) => {
      const f = el("div", "sq-gallery__preview-frame");
      f.append(el("div", "sq-gallery__preview-title", o.title ?? o.id), el("div", "sq-skel"));
      grid.append(f);
      return f;
    });
    try {
      const started = await client.control<AppRunStarted>("studio.app.run", { name: desc.name, version: desc.version, params: initialValues(desc.spec), as_of: "now" });
      if (seq !== previewSeq || d.disposed) return;
      previewRun = started.run_id;
      await new Promise<void>((resolve) => {
        const done = (e: SquantEvent): void => {
          const p = e.payload as { run_id?: string };
          if (e.topic === JOB_TOPICS.finished && p.run_id === started.run_id) {
            void unsub.then((u) => u());
            resolve();
          }
        };
        const unsub = client.events(done);
      });
      if (seq !== previewSeq || d.disposed) return;
      previewRun = undefined;
      for (const [i, o] of pick.entries()) {
        const buf = await client.arrow("studio.app.output", { run_id: started.run_id, output_id: o.id });
        if (seq !== previewSeq || d.disposed) return;
        const r = findRenderer(o.kind);
        const frame = frames[i];
        if (r === undefined || frame === undefined) continue;
        const body = el("div", "sq-gallery__preview-body");
        frame.replaceChildren(frame.firstChild ?? el("div"), body);
        previewHandles.push(r.render(body, buf, renderOptions(arrowInfo(buf).metadata)));
      }
    } catch {
      if (seq === previewSeq) previewEmpty("Preview unavailable.", "The app did not run.");
    }
  };
  d.add(() => {
    previewSeq += 1;
    if (previewRun !== undefined) void client.control("studio.job.cancel", { run_id: previewRun }).catch(() => undefined);
    clearPreview();
  });
  const overlay = el("div", "sq-gallery__overlay");
  overlay.hidden = true;
  root.append(head, actions, main, overlay);
  let detailParts: { destroy(): void }[] = [];
  let detailSeq = 0;
  const paintDetail = async (name: string | undefined): Promise<void> => {
    const seq = (detailSeq += 1);
    for (const p of detailParts) p.destroy();
    detailParts = [];
    detail.replaceChildren();
    if (name === undefined) {
      const st = Statement({ lead: "No app selected.", rest: "Select a row to see its parameters, outputs and provenance.", size: "sm" });
      detailParts.push(st);
      detail.append(st.el);
      previewEmpty("Select an app.", "Its main view previews here from the latest demo run with default parameters.");
      return;
    }
    let desc: AppDescription;
    try {
      desc = await client.control<AppDescription>("studio.app.describe", { name });
    } catch {
      return;
    }
    if (seq !== detailSeq || d.disposed) return;
    void paintPreview(desc);
    const kv = KeyValue({
      dense: true,
      groups: [
        {
          title: `.${desc.name} · ${desc.title}`,
          rows: [
            { key: "Version", value: `v${desc.version} (${desc.versions.length} published)` },
            { key: "Kind · origin", value: `${desc.kind} · ${desc.origin}` },
            { key: "PIT", value: desc.pit, tone: desc.pit === "guaranteed" ? "neutral" : "warn" },
            { key: "Signature", value: desc.signature },
            { key: "Commit", value: desc.commit.slice(0, 12) },
            { key: "Environment", value: desc.env_fingerprint },
            { key: "Run label", value: desc.spec.run_label ?? "Run" },
          ],
        },
      ],
    });
    const params = DataTable({
      columns: [
        { id: "id", header: "Param", width: "minmax(0, 1.1fr)", value: (p: ParamSpec) => p.id },
        { id: "kind", header: "Kind", width: "minmax(0, 0.9fr)", value: (p: ParamSpec) => kindName(p.kind) },
        { id: "default", header: "Default", width: "minmax(0, 1.2fr)", value: (p: ParamSpec) => (p.default_json === null ? "—" : String(defaultValue(p))) },
        { id: "group", header: "Group", width: "minmax(0, 1fr)", value: (p: ParamSpec) => p.group ?? "—" },
      ],
      rows: desc.spec.params,
      rowKey: (p) => p.id,
      size: "xs",
    });
    const outputs = DataTable({
      columns: [
        { id: "id", header: "Output", width: "minmax(0, 1.1fr)", value: (o: OutputSpec) => o.id },
        { id: "kind", header: "Kind", width: "minmax(0, 0.9fr)", value: (o: OutputSpec) => o.kind },
        { id: "tab", header: "Tab", width: "minmax(0, 1.2fr)", value: (o: OutputSpec) => o.tab ?? "main" },
        { id: "sel", header: "Selects", width: "minmax(0, 1fr)", value: (o: OutputSpec) => o.select_param ?? "—" },
      ],
      rows: desc.spec.outputs,
      rowKey: (o) => o.id,
      size: "xs",
    });
    detailParts.push(kv, params, outputs);
    detail.append(kv.el, el("div", "sq-label", "Parameters"), params.el, el("div", "sq-label", "Outputs"), outputs.el);
  };
  void paintDetail(undefined);
  container.append(root);
  if (picked.demo) {
    host?.setDemoData(true);
    if (host === undefined) root.append(d.own(DemoBadge()).el);
    ctx.onFreshnessChange(demoFreshness(DEMO_AS_OF));
    const t = setTimeout(() => ctx.onFreshnessChange(demoFreshness(DEMO_AS_OF)), 0);
    d.add(() => clearTimeout(t));
  }
  host?.setHelp({ summary: "SQuant apps: every published dot-app with its active version, provenance and schedule. Built-in samples can be hidden, not unpublished." });

  let apps: AppSummary[] = [];
  let selected: string | undefined;
  let table: ReturnType<typeof DataTable<AppSummary>> | undefined;
  let actionParts: { destroy(): void }[] = [];
  let app: { unmount(): void; setVisible(v: boolean): void } | undefined;
  let notice = "";

  const paintActions = (): void => {
    for (const p of actionParts) p.destroy();
    actionParts = [];
    actions.replaceChildren();
    const a = apps.find((x) => x.name === selected);
    if (a === undefined) {
      const st = Statement({ lead: "Select an app.", rest: picked.demo ? "Demo data — deterministic sample values, not market data." : "Its actions appear here.", size: "sm" });
      actionParts.push(st);
      actions.append(st.el);
      return;
    }
    const mk = (label: string, id: string, variant: "accent" | "glass" | "ghost" | "outline", onClick: () => void, disabled = false): HTMLElement => {
      const b = Button({ label, variant, size: "sm", disabled, onClick });
      b.el.dataset["sqAction"] = id;
      actionParts.push(b);
      return b.el;
    };
    const versions = Select({
      options: a.versions.map((v) => ({ value: v, label: `v${v}` })),
      value: a.version,
      label: "Active version",
      onChange: (v) => void call("studio.app.set_active", { name: a.name, version: v }, `.${a.name} pinned to v${v}.`),
    });
    actionParts.push(versions);
    actions.append(
      el("span", "sq-gallery__sel", `.${a.name}`),
      mk("Open", "open-app", "accent", () => openApp(a.name)),
      el("span", "sq-label", "Active"),
      versions.el,
      mk("Roll back", "rollback", "outline", () => void call("studio.app.rollback", { name: a.name }, `.${a.name} rolled back.`), a.versions.length < 2),
      mk("Export", "export", "outline", () => void call("studio.app.export", { name: a.name }, `.${a.name} export prepared (.sqapp).`)),
      mk(a.origin === "builtin" ? "Hide" : "Unpublish", "unpublish", "ghost", () => void call("studio.app.unpublish", { name: a.name }, a.origin === "builtin" ? `.${a.name} hidden.` : `.${a.name} unpublished.`)),
    );
    if (notice !== "") actions.append(el("span", "sq-gallery__notice", notice));
  };

  const call = async (op: string, payload: unknown, done: string): Promise<void> => {
    try {
      await client.control(op, payload);
      notice = picked.demo ? `${done} (demo)` : done;
      await load();
    } catch {
      notice = "Action failed.";
      paintActions();
    }
  };

  const openApp = (name: string): void => {
    // SPEC-0011 C3: a new launchpad panel when the shell provides `openFunction`; else in place.
    if (ctx.openFunction !== undefined) {
      ctx.openFunction(`.${name}`);
      return;
    }
    app?.unmount();
    overlay.replaceChildren();
    const bar = el("div", "sq-qnt__overlay-bar");
    const back = Button({
      label: "Back",
      icon: "back",
      variant: "ghost",
      size: "sm",
      onClick: () => {
        app?.unmount();
        app = undefined;
        back.destroy();
        overlay.hidden = true;
        overlay.replaceChildren();
      },
    });
    bar.append(back.el, el("span", "sq-qnt__overlay-code", `.${name}`), el("span", "sq-qnt__overlay-hint", `Type .${name} in the command line to open it in its own panel.`));
    const box = el("div", "sq-qnt__overlay-body");
    overlay.append(bar, box);
    overlay.hidden = false;
    app = mountDotApp(box, { ...ctx, invokedCode: `.${name}`, commandCode: `.${name}`, panelId: `${ctx.panelId}:.${name}` }, { client: picked });
  };

  const paintTable = (): void => {
    const rows = apps.filter((a) => !a.hidden);
    const props = {
      rows,
      rowKey: (a: AppSummary) => a.name,
      ...(selected !== undefined ? { selectedKey: selected } : {}),
      sort: { columnId: "origin", dir: "asc" as const },
      onSelect: (k: string) => {
        selected = k;
        notice = "";
        paintActions();
        void paintDetail(k);
      },
      onActivate: (k: string) => openApp(k),
      columns: [
        { id: "name", header: "App", width: "110px", value: (a: AppSummary) => `.${a.name}`, render: (a: AppSummary) => el("span", "sq-gallery__code", `.${a.name}`) },
        { id: "title", header: "Title", width: "minmax(180px, 2fr)", value: (a: AppSummary) => a.title },
        { id: "version", header: "Version", width: "72px", align: "right" as const, value: (a: AppSummary) => a.version },
        { id: "kind", header: "Kind", width: "64px", value: (a: AppSummary) => a.kind },
        { id: "origin", header: "Origin", width: "84px", value: (a: AppSummary) => a.origin, render: (a: AppSummary) => chip(a.origin, a.origin === "builtin" ? "neutral" : "accent") },
        { id: "pit", header: "PIT", width: "132px", value: (a: AppSummary) => a.pit, render: (a: AppSummary) => pitChip(a.pit) },
        { id: "signature", header: "Signature", width: "104px", value: (a: AppSummary) => a.signature },
        { id: "last", header: "Last run", width: "140px", align: "right" as const, value: (a: AppSummary) => (a.last_run === null ? "—" : a.last_run.replace("T", " ").slice(0, 16)) },
        { id: "schedule", header: "Schedule", width: "minmax(140px, 1fr)", value: (a: AppSummary) => a.schedule ?? "—" },
      ],
    };
    if (table === undefined) {
      table = DataTable<AppSummary>(props);
      tableHost.append(table.el);
    } else table.update(props);
  };

  const load = async (): Promise<void> => {
    host?.setBusy(true);
    try {
      apps = await client.control<AppSummary[]>("studio.app.list", {});
      if (d.disposed) return;
      paintTable();
      paintStats();
      paintActions();
    } catch {
      tableHost.replaceChildren(d.own(Statement({ lead: "App registry unavailable.", rest: "The SQuant runtime did not answer.", size: "sm" })).el);
    } finally {
      host?.setBusy(false);
    }
  };
  void load();

  return {
    unmount() {
      app?.unmount();
      for (const p of actionParts) p.destroy();
      for (const p of detailParts) p.destroy();
      for (const p of statParts) p.destroy();
      table?.destroy();
      d.dispose();
      root.remove();
    },
    setVisible(v) {
      root.hidden = !v;
      app?.setVisible(v);
    },
  };
}
