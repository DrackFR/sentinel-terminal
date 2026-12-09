// Dot-app host (SPEC-0016 §4.5): `.NAME [key=value …]` → `studio.app.describe` → generated control
// bar → `studio.app.run` (one run in flight; a newer run cancels the older) → each output fetched as
// Arrow through `studio.app.output` and rendered by its `OutputRenderer`. Outputs with a `tab` render
// in function tabs (main view first); `select_param` outputs set the param on click and re-run.
import "../shared/squant.css";
import { DemoBadge, EmptyState, Statement, Tabs, openPopover } from "../../../ui";
import type { SquantShell } from "../shared/host";
import { arrowInfo, decodeArrow, renderOptions } from "../shared/arrow";
import { type PickedClient, pickSquantClient } from "../shared/client";
import { Disposer, el } from "../shared/dom";
import { runFreshness } from "../shared/freshness";
import { effectiveParamsMeta, metaValue, subtitleMeta } from "../shared/wire";
import type { SquantEvent } from "../shared/squant-client";
import {
  type AppDescription,
  type AppRunStarted,
  JOB_TOPICS,
  type JobFinished,
  type JobProgress,
  META,
  type OutputKind,
  type OutputRenderer,
  type OutputRendererHandle,
  type OutputSpec,
} from "./contracts";
import { type ControlBar, createControlBar } from "./control-bar";
import { PARAM_VALIDATORS, layoutFor } from "./layouts";
import { type ParamValue, initialValues, parseModifier, selectionParams } from "../shared/params";
import { findRenderer } from "./renderers";
import { specViolations } from "./spec-validation";

export interface DotAppHostOptions {
  readonly client?: PickedClient;
  /** Renderer lookup (tests inject fakes). */
  readonly renderers?: (kind: OutputKind) => OutputRenderer | undefined;
  readonly now?: () => number;
}

export interface Mounted {
  unmount(): void;
  setVisible(visible: boolean): void;
}

const MAIN_VIEW = "main";
/** Page-unique ids for output titles/subtitles (charts are named by them). */
let outputSeq = 0;
/** Accordion state per panel (survives remounts within the session). */
const collapsedByPanel = new Map<string, Set<string>>();

interface View {
  readonly id: string;
  readonly label: string;
  readonly outputs: readonly OutputSpec[];
  readonly el: HTMLElement;
}

interface Slot {
  readonly spec: OutputSpec;
  readonly body: HTMLElement;
  readonly meta: HTMLElement;
  readonly sub: HTMLElement;
  handle: OutputRendererHandle | undefined;
  unavailable: { destroy(): void } | undefined;
}

/** Static loading placeholder shaped like the output kind (no motion). */
function skeleton(kind: OutputKind): HTMLElement {
  const box = el("div", `sq-skel sq-skel--${kind.toLowerCase()}`);
  box.setAttribute("aria-hidden", "true");
  const n = kind === "Kpi" ? 4 : kind === "Table" ? 8 : kind === "Text" ? 2 : 1;
  for (let i = 0; i < n; i += 1) box.append(el("span", "sq-skel__bar"));
  return box;
}

function appNameOf(shell: SquantShell): string {
  return shell.invokedCode.replace(/^\./, "").toUpperCase();
}

function errorText(e: unknown): string {
  return e instanceof Error ? e.message : "request failed";
}

export function mountDotApp(container: HTMLElement, shell: SquantShell, opts: DotAppHostOptions = {}): Mounted {
  const d = new Disposer();
  // Panel-header services exist only when a shell panel hosts this mount (else in-pack fallbacks).
  const host: SquantShell | undefined = shell.hosted ? shell : undefined;
  const picked = opts.client ?? pickSquantClient();
  const client = picked.client;
  const rendererFor = opts.renderers ?? findRenderer;
  const name = appNameOf(shell);
  const root = el("div", "sq-app");
  root.dataset["sqApp"] = name;
  const notices = el("div", "sq-app__notices");
  const barHost = el("div", "sq-app__bar");
  const viewsHost = el("div", "sq-app__views");
  const footer = el("button", "sq-app__prov");
  footer.type = "button";
  footer.hidden = true;
  const tabRow = el("div", "sq-app__tabs");
  tabRow.hidden = true;
  root.append(barHost, tabRow, notices, viewsHost, footer);
  container.append(root);
  if (picked.demo) {
    host?.setDemoData(true);
    if (host === undefined) root.append(d.own(DemoBadge()).el);
  }

  let desc: AppDescription | undefined;
  let bar: ControlBar | undefined;
  let views: View[] = [];
  let activeView = MAIN_VIEW;
  const slots = new Map<string, Slot>();
  let currentRun: string | undefined;
  let runAsOf = "now";
  let visible = true;
  let disposed = false;
  let lastMetas: ReadonlyMap<string, string>[] = [];
  let lastRunId: string | undefined;
  let lastProgress = "";
  let pendingToken: object | undefined;

  // The pack root also carries `data-busy` so capture tooling that waits on a busy descendant of the
  // panel body sees runs in flight.
  const setBusy = (b: boolean): void => {
    host?.setBusy(b);
    if (b) root.dataset["busy"] = "true";
    else delete root.dataset["busy"];
  };

  const showError = (lead: string, rest: string): void => {
    const st = d.own(EmptyState({ lead, rest }));
    viewsHost.replaceChildren(st.el);
  };

  // ---- events ----
  const onEvent = (e: SquantEvent): void => {
    if (disposed) return;
    const p = e.payload as { run_id?: string };
    if (p.run_id === undefined || p.run_id !== currentRun) return;
    if (e.topic === JOB_TOPICS.progress) {
      const pr = e.payload as JobProgress;
      bar?.setProgress(pr.done, pr.total, pr.message);
      lastProgress = pr.message;
    } else if (e.topic === JOB_TOPICS.finished) {
      const fin = e.payload as JobFinished;
      currentRun = undefined;
      if (fin.status === "ok") void fetchOutputs(fin);
      else {
        bar?.setRunning(false);
        setBusy(false);
        if (fin.status === "error") showNotice("Run failed.", fin.error ?? "The job reported an error.");
      }
    }
  };
  let unsubscribe: (() => Promise<void>) | undefined;
  const subscribed = client.events(onEvent).then((u) => {
    if (disposed) void u();
    else unsubscribe = u;
  });

  const showNotice = (lead: string, rest: string): void => {
    const st = d.own(Statement({ lead, rest, size: "sm" }));
    notices.replaceChildren(st.el);
  };

  // ---- views ----
  const buildViews = (spec: AppDescription["spec"]): void => {
    const main = spec.outputs.filter((o) => o.tab === undefined || o.tab === null || o.tab === "");
    const tabLabels: string[] = [];
    for (const o of spec.outputs) if (typeof o.tab === "string" && o.tab !== "" && !tabLabels.includes(o.tab)) tabLabels.push(o.tab);
    views = [];
    if (main.length > 0) views.push({ id: MAIN_VIEW, label: "Main", outputs: main, el: el("div", "sq-app__view") });
    for (const t of tabLabels) views.push({ id: t, label: t, outputs: spec.outputs.filter((o) => o.tab === t), el: el("div", "sq-app__view") });
    viewsHost.replaceChildren();
    for (const v of views) {
      v.el.dataset["view"] = v.id;
      const layout = layoutFor(spec.name, v.id === MAIN_VIEW ? "" : v.id);
      if (layout !== undefined) {
        v.el.classList.add("sq-app__view--grid");
        v.el.style.setProperty("grid-template-columns", layout.columns);
        v.el.style.setProperty("grid-template-rows", layout.rows);
      } else v.el.classList.add("sq-app__view--auto");
      for (const o of v.outputs) {
        const frame = el("section", `sq-out sq-out--${o.kind.toLowerCase()}`);
        frame.dataset["output"] = o.id;
        const area = layout?.areas[o.id];
        if (area !== undefined) frame.style.setProperty("grid-area", area);
        const head = el("header", "sq-out__head");
        outputSeq += 1;
        const title = el("span", "sq-out__title", o.title ?? o.id);
        title.title = o.title ?? o.id;
        title.id = `sq-out-${outputSeq}-title`;
        // The subtitle may truncate: its full text is also its title (set with the text).
        const sub = el("span", "sq-out__sub");
        sub.id = `sq-out-${outputSeq}-sub`;
        head.append(title, sub);
        const meta = el("span", "sq-out__meta");
        head.append(meta);
        if (o.select_param !== undefined && o.select_param !== null) head.append(el("span", "sq-out__hint", "Click to select"));
        const body = el("div", "sq-out__body");
        // Chart renderers name their focus stop by the output title and subtitle (a11y.ts).
        body.dataset["sqLabelledby"] = `${title.id} ${sub.id}`;
        body.append(skeleton(o.kind));
        frame.append(head, body);
        v.el.append(frame);
        slots.set(o.id, { spec: o, body, meta, sub, handle: undefined, unavailable: undefined });
      }
      viewsHost.append(v.el);
    }
    const restored = host?.initialFunctionTab;
    activeView = views.some((v) => v.id === restored) ? (restored as string) : (views[0]?.id ?? MAIN_VIEW);
    if (views.length > 1 || (views.length === 1 && views[0]?.id !== MAIN_VIEW)) {
      const items = views.map((v) => ({ id: v.id, label: v.label }));
      if (host !== undefined) {
        host.setFunctionTabs(items, activeView, (id) => showView(id));
        tagShellTabs();
      } else {
        // Not hosted by a panel (e.g. inside QNT): the kit Tabs carry the output views.
        const tag = (): void => {
          for (const b of tabRow.querySelectorAll<HTMLElement>("[data-id]")) b.dataset["sqOutputTab"] = b.dataset["id"] ?? "";
        };
        const tabs = d.own(
          Tabs({
            items,
            activeId: activeView,
            size: "function",
            onSelect: (id) => {
              showView(id);
              tag();
            },
          }),
        );
        tabRow.replaceChildren(tabs.el);
        tabRow.hidden = false;
        tag();
      }
    }
    showView(activeView);
  };

  /** Marks the shell's function tabs with `data-sq-output-tab` (capture selector of §6). */
  const tagShellTabs = (): void => {
    const panel = container.closest(".panel");
    if (panel === null) return;
    for (const b of panel.querySelectorAll<HTMLElement>(".panel__ftab[data-id]")) b.dataset["sqOutputTab"] = b.dataset["id"] ?? "";
  };

  const showView = (id: string): void => {
    activeView = id;
    for (const v of views) {
      const on = v.id === id;
      v.el.hidden = !on;
      for (const o of v.outputs) slots.get(o.id)?.handle?.setVisible(on && visible);
    }
  };

  // ---- runs ----
  const startRun = async (): Promise<void> => {
    if (desc === undefined || bar === undefined || disposed) return;
    if (Object.keys(bar.errors()).length > 0) return;
    const previous = currentRun;
    currentRun = undefined;
    if (previous !== undefined) void client.control("studio.job.cancel", { run_id: previous }).catch(() => undefined);
    const values = bar.values();
    const asOfParam = desc.spec.params.find((p) => p.kind === "AsOf");
    runAsOf = asOfParam !== undefined && typeof values[asOfParam.id] === "string" ? (values[asOfParam.id] as string) : "now";
    bar.setRunning(true);
    setBusy(true);
    notices.replaceChildren();
    const token = {};
    pendingToken = token;
    try {
      const res = await client.control<AppRunStarted>("studio.app.run", { name: desc.name, version: desc.version, params: values, as_of: runAsOf });
      if (disposed || pendingToken !== token) {
        void client.control("studio.job.cancel", { run_id: res.run_id }).catch(() => undefined);
        return;
      }
      currentRun = res.run_id;
    } catch (e) {
      if (pendingToken !== token) return;
      bar.setRunning(false);
      setBusy(false);
      showNotice("Run failed.", errorText(e));
    }
  };
  const cancelRun = (): void => {
    bar?.setStatus("Cancelled");
    const id = currentRun;
    currentRun = undefined;
    pendingToken = undefined;
    bar?.setRunning(false);
    setBusy(false);
    if (id !== undefined) void client.control("studio.job.cancel", { run_id: id }).catch(() => undefined);
  };

  const fetchOutputs = async (fin: JobFinished): Promise<void> => {
    if (desc === undefined) return;
    const token = pendingToken;
    const ids = desc.spec.outputs.map((o) => o.id);
    try {
      const bufs = await Promise.all(ids.map((id) => client.arrow("studio.app.output", { run_id: fin.run_id, output_id: id })));
      if (disposed || token !== pendingToken) return;
      const metas: ReadonlyMap<string, string>[] = [];
      ids.forEach((id, i) => {
        const buf = bufs[i] as ArrayBuffer;
        const info = arrowInfo(buf);
        metas.push(info.metadata);
        renderSlot(id, buf, info.rows, info.metadata);
      });
      lastMetas = metas;
      showEffective(metas);
      bar?.setStatus(`Completed${lastProgress !== "" ? ` · ${lastProgress.replace(/ completed$/, "")}` : ""} · ${ids.length} outputs`);
      lastProgress = "";
      lastRunId = fin.run_id;
      shell.reportFreshness(runFreshness(metas, runAsOf, (opts.now ?? Date.now)()));
      paintFooter(metas);
      showView(activeView);
    } catch (e) {
      showNotice("Outputs unavailable.", errorText(e));
    } finally {
      if (token === pendingToken) {
        bar?.setRunning(false);
        // Busy clears once layout has settled and the renderers' resize-driven, frame-coalesced
        // repaints have landed (a few frames).
        let frames = 4;
        const settle = (): void => {
          if (disposed || token !== pendingToken) return;
          frames -= 1;
          if (frames > 0 && typeof requestAnimationFrame === "function") requestAnimationFrame(settle);
          else setBusy(false);
        };
        settle();
      }
    }
  };

  const renderSlot = (id: string, buf: ArrayBuffer, rows: number, meta: ReadonlyMap<string, string>): void => {
    const slot = slots.get(id);
    if (slot === undefined || desc === undefined) return;
    slot.handle?.dispose();
    slot.handle = undefined;
    slot.unavailable?.destroy();
    slot.unavailable = undefined;
    slot.body.replaceChildren();
    slot.meta.textContent = `${rows.toLocaleString("en-US")} rows`;
    const subtitle = subtitleMeta(meta) ?? "";
    slot.sub.textContent = subtitle;
    if (subtitle !== "") slot.sub.title = subtitle;
    else slot.sub.removeAttribute("title");
    const r = rendererFor(slot.spec.kind);
    if (r === undefined) {
      const st = Statement({ lead: "renderer unavailable", rest: `· ${rows.toLocaleString("en-US")} rows`, size: "sm" });
      st.el.classList.add("sq-out__unavailable");
      slot.unavailable = st;
      slot.body.append(st.el);
      return;
    }
    const selectParam = slot.spec.select_param ?? undefined;
    const current = selectParam !== undefined ? bar?.values()[selectParam] : undefined;
    const options: Record<string, unknown> = { ...renderOptions(meta), ...(typeof current === "string" && current !== "" ? { selected: current } : {}) };
    const onSelect =
      selectParam !== undefined && selectParam !== null
        ? (s: { key: string }) => {
            select(selectParam, s.key);
          }
        : undefined;
    try {
      slot.handle = r.render(slot.body, buf, options, onSelect);
    } catch {
      const st = Statement({ lead: "Output failed to render.", rest: slot.spec.id, size: "sm" });
      slot.unavailable = st;
      slot.body.append(st.el);
    }
  };

  const select = (paramId: string, key: string): void => {
    if (bar === undefined) return;
    bar.setValue(paramId, key as ParamValue);
    void startRun();
  };

  /** Effective selection params of the run (META.effective), shown in the bar's selection chips. */
  const showEffective = (metas: readonly ReadonlyMap<string, string>[]): void => {
    if (desc === undefined || bar === undefined) return;
    const eff: Readonly<Record<string, string>> = metas.map((m) => effectiveParamsMeta(m)).find((v) => v !== undefined) ?? {};
    for (const id of selectionParams(desc.spec)) {
      const v = eff[id];
      bar.showEffective(id, v !== undefined && v !== "" ? v : undefined);
    }
  };

  const paintFooter = (metas: readonly ReadonlyMap<string, string>[]): void => {
    if (desc === undefined) return;
    const hashes = [...new Set(metas.map((m) => metaValue(m, META.queryHash)).filter((x): x is string => x !== undefined))].map((h) => h.slice(0, 8));
    const demo = metas.length > 0 && metas.every((m) => metaValue(m, META.demo) === "true");
    const asOf = metas.map((m) => metaValue(m, META.asOf)).find((v) => v !== undefined) ?? runAsOf;
    // Readable provenance: dim labels, bright values, hairline separators (text stays one line).
    const seg = (label: string | undefined, value: string, cls = ""): HTMLElement => {
      const s = el("span", `sq-prov__seg${cls}`);
      if (label !== undefined) s.append(el("span", "sq-prov__k", label), " ");
      s.append(el("span", "sq-prov__v", value));
      return s;
    };
    const parts: HTMLElement[] = [
      seg(undefined, `${desc.name}@${desc.version}`, " sq-prov__seg--app"),
      seg("commit", desc.commit.slice(0, 7)),
      seg("env", desc.env_fingerprint.slice(0, 8)),
      seg("query", hashes.join(", ") || "—"),
      seg("as_of", asOf),
    ];
    if (demo) parts.push(seg(undefined, "Demo data", " sq-prov__seg--demo"));
    footer.replaceChildren();
    parts.forEach((p, i) => {
      if (i > 0) footer.append(el("span", "sq-prov__sep", " · "));
      footer.append(p);
    });
    footer.title = "Provenance · click for the explain view";
    footer.hidden = false;
  };

  d.on(footer, "click", () => {
    if (desc === undefined) return;
    const box = el("div", "sq-explain");
    box.append(el("div", "sq-label", "Explain"));
    const hashes = lastMetas.map((m) => metaValue(m, META.queryHash) ?? "").filter((h) => h !== "");
    const lines = [
      `app        ${desc.name}@${desc.version} (${desc.origin}, pit ${desc.pit})`,
      `commit     ${desc.commit}`,
      `env        ${desc.env_fingerprint}`,
      `as_of      ${runAsOf}`,
      ...hashes.map((h, i) => `query[${i}]   ${h}`),
    ];
    box.append(el("pre", "sq-code", lines.join("\n")));
    openPopover(footer, box, { width: 420 });
  });

  // ---- mount ----
  setBusy(true);
  void (async () => {
    try {
      desc = await client.control<AppDescription>("studio.app.describe", { name });
    } catch (e) {
      if (disposed) return;
      setBusy(false);
      showError(`.${name} is unavailable.`, errorText(e));
      return;
    }
    if (disposed) return;
    const violations = specViolations(desc.spec);
    if (violations.length > 0) {
      setBusy(false);
      showError(`.${name} has an invalid app spec.`, violations.slice(0, 3).join("; "));
      return;
    }
    const spec = desc.spec;
    host?.setTitleSuffix(spec.title);
    host?.setHelp({ summary: `${spec.title} (.${spec.name}@${desc.version}). Set the parameters and press ${spec.run_label ?? "Run"}.` });
    host?.setExportHandler(async () => exportCsv(), ["csv"]);
    const mod = parseModifier(spec, shell.modifier);
    if (mod.errors.length > 0) showNotice("Some parameters were ignored.", mod.errors.join("; "));
    const overrides = { ...mod.values };
    // Ticker-group sync: a required Figi param follows the panel's canonical FIGI (Rule D1).
    const figiParam = spec.params.find((p) => p.kind === "Figi" && p.required && !(p.id in overrides));
    if (figiParam !== undefined && shell.canonicalFigi !== undefined) overrides[figiParam.id] = shell.canonicalFigi;
    const panelKey = shell.panelId;
    const collapsed = collapsedByPanel.get(panelKey) ?? new Set<string>();
    collapsedByPanel.set(panelKey, collapsed);
    bar = d.own(
      createControlBar({
        spec,
        values: initialValues(spec, overrides),
        selectionParams: selectionParams(spec),
        validators: PARAM_VALIDATORS,
        collapsedGroups: collapsed,
        onToggleGroup: (g, c) => {
          if (c) collapsed.add(g);
          else collapsed.delete(g);
        },
        onChange: () => {
          if (spec.refresh === "OnParamChange") void startRun();
        },
        onRun: () => void startRun(),
        onCancel: cancelRun,
      }),
    );
    barHost.append(bar.el);
    buildViews(spec);
    await subscribed;
    if (!disposed) void startRun();
  })();

  const exportCsv = async (): Promise<{ filename: string; mime: string; data: string }> => {
    const view = views.find((v) => v.id === activeView);
    const table = view?.outputs.find((o) => o.kind === "Table");
    if (table === undefined || desc === undefined) return { filename: `${name.toLowerCase()}.csv`, mime: "text/csv", data: "" };
    const runId = lastRunId;
    const buf = runId !== undefined ? await client.arrow("studio.app.output", { run_id: runId, output_id: table.id }) : undefined;
    if (buf === undefined) return { filename: `${name.toLowerCase()}-${table.id}.csv`, mime: "text/csv", data: "" };
    const t = decodeArrow(buf);
    const esc = (v: unknown): string => {
      const s = v === null || v === undefined ? "" : String(v);
      return /[",\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
    };
    const lines = [t.columns.map((c) => esc(c.name)).join(",")];
    for (let i = 0; i < t.rows; i += 1) lines.push(t.columns.map((c) => esc(c.values[i])).join(","));
    return { filename: `${name.toLowerCase()}-${table.id}.csv`, mime: "text/csv", data: `${lines.join("\n")}\n` };
  };

  return {
    unmount() {
      disposed = true;
      if (currentRun !== undefined) void client.control("studio.job.cancel", { run_id: currentRun }).catch(() => undefined);
      currentRun = undefined;
      pendingToken = undefined;
      if (unsubscribe !== undefined) void unsubscribe();
      for (const s of slots.values()) {
        s.handle?.dispose();
        s.handle = undefined;
        s.unavailable?.destroy();
      }
      slots.clear();
      d.dispose();
      root.remove();
    },
    setVisible(v) {
      visible = v;
      root.hidden = !v;
      showView(activeView);
    },
  };
}
