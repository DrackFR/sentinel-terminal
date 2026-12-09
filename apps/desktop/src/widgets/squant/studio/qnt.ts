// `QNT` panel (SPEC-0016 §4.3.1): one launchpad panel whose function tabs (Panel Host API) are
// Studio · Help Center · Featured. The active tab is restored from `initialFunctionTab`; inactive
// tabs are mounted after first paint and only hidden on switch (< 50 ms, §5).
import "../shared/squant.css";
import { Button, DemoBadge, Statement, Tabs } from "../../../ui";
import { mountFeatured } from "../featured/featured";
import { type HelpCenterMount, mountHelpCenter } from "../help/help-center";
import { type PickedClient, pickSquantClient } from "../shared/client";
import { Disposer, el } from "../shared/dom";
import type { HelpSection, QntTab, SquantTabEnv, TabMount } from "../shared/env";
import { demoFreshness } from "../shared/freshness";
import type { SquantShell } from "../shared/host";
import type { LoadAppServices, MountedApp } from "../shared/services";
import { DEMO_AS_OF } from "../demo/universe";
import { type StudioMount, mountStudio } from "./studio";
import "./studio.css";

export const QNT_TABS: readonly { readonly id: QntTab; readonly label: string }[] = [
  { id: "studio", label: "Studio" },
  { id: "help", label: "Help Center" },
  { id: "featured", label: "Featured" },
];

export interface QntOptions {
  readonly client?: PickedClient;
  /** Mount inactive tabs eagerly (tests) instead of after first paint. */
  readonly eager?: boolean;
  /** Loads the `apps` chunk (in-place app overlay, notebook chart outputs); injected by the pack entry. */
  readonly loadApps?: LoadAppServices;
}

export interface QntMount {
  unmount(): void;
  setVisible(visible: boolean): void;
}

export function mountQnt(container: HTMLElement, shell: SquantShell, opts: QntOptions = {}): QntMount {
  const d = new Disposer();
  const host = shell.hosted ? shell : undefined;
  const picked = opts.client ?? pickSquantClient();
  const root = el("div", "sq-root sq-qnt");
  root.dataset["sqPanel"] = "qnt";
  const tabRow = el("div", "sq-qnt__tabs");
  const bodies = el("div", "sq-qnt__bodies");
  const overlay = el("div", "sq-qnt__overlay");
  overlay.hidden = true;
  root.append(tabRow, bodies, overlay);
  container.append(root);
  if (picked.demo) {
    host?.setDemoData(true);
    if (host === undefined) root.append(d.own(DemoBadge()).el);
    shell.reportFreshness(demoFreshness(DEMO_AS_OF));
    // Re-assert after the opener's own initial freshness stamp (the demo workspace stamps panels).
    const t = setTimeout(() => shell.reportFreshness(demoFreshness(DEMO_AS_OF)), 0);
    d.add(() => clearTimeout(t));
  }
  host?.setHelp({
    summary: "SQuant Studio: projects, notebooks, SQQ Builder and Reference, run console, publishing. Help Center and Featured are function tabs.",
    sections: [
      { title: "Keyboard", body: "F6 / Shift+F6 move between toolbar, library, notebook and rail; arrow keys move within each (Home/End jump). Ctrl+Shift+E opens and focuses the SQQ Builder. Esc rejects an open approval card." },
      { title: "Point in time", body: "Every run carries an explicit as_of (Rule D3). Change it from the toolbar selector." },
    ],
  });

  const restored = host?.initialFunctionTab;
  let active: QntTab = QNT_TABS.some((t) => t.id === restored) ? (restored as QntTab) : "studio";
  let visible = true;
  const mounts = new Map<QntTab, TabMount>();
  const boxes = new Map<QntTab, HTMLElement>();
  let overlayApp: MountedApp | undefined;
  let overlayToken: object | undefined;
  let fallbackTabs: ReturnType<typeof Tabs> | undefined;

  const env: SquantTabEnv = {
    client: picked.client,
    demo: picked.demo,
    shell,
    loadApps: opts.loadApps,
    panelId: shell.panelId,
    showTab: (id) => select(id, true),
    openInStudio: (projectId, path) => {
      select("studio", true);
      (ensure("studio") as StudioMount).openProject(projectId, path);
    },
    openSqqBuilder: (initial) => {
      select("studio", true);
      (ensure("studio") as StudioMount).openSqqBuilder(initial);
    },
    openHelp: (section: HelpSection, articleId?: string) => {
      select("help", true);
      (ensure("help") as HelpCenterMount).open(section, articleId);
    },
    // SPEC-0011 C3: open a new launchpad panel when the shell provides it; otherwise show in place.
    openCommand: (code) => {
      if (!shell.openFunction(code)) openOverlay(code);
    },
  };

  const ensure = (id: QntTab): TabMount => {
    const hit = mounts.get(id);
    if (hit !== undefined) return hit;
    const box = el("div", `sq-qnt__body sq-qnt__body--${id}`);
    box.dataset["qntTab"] = id;
    box.hidden = id !== active;
    bodies.append(box);
    boxes.set(id, box);
    const m = id === "studio" ? mountStudio(box, env) : id === "help" ? mountHelpCenter(box, env) : mountFeatured(box, env);
    mounts.set(id, m);
    m.setVisible(id === active && visible);
    return m;
  };

  const paint = (): void => {
    for (const [id, box] of boxes) {
      const on = id === active && overlayApp === undefined;
      box.hidden = !on;
      mounts.get(id)?.setVisible(on && visible);
    }
  };

  function select(id: QntTab, fromCode: boolean): void {
    closeOverlay();
    if (id === active && mounts.has(id)) return;
    active = id;
    ensure(id);
    if (fromCode) host?.setActiveFunctionTab(id);
    fallbackTabs?.update({ activeId: id });
    paint();
  }

  const openOverlay = (code: string): void => {
    closeOverlay();
    overlay.replaceChildren();
    const bar = el("div", "sq-qnt__overlay-bar");
    const back = d.own(Button({ label: "Back", icon: "back", variant: "ghost", size: "sm", onClick: () => closeOverlay() }));
    bar.append(back.el, el("span", "sq-qnt__overlay-code", code), el("span", "sq-qnt__overlay-hint", `Type ${code} in the command line to open it in its own panel.`));
    const box = el("div", "sq-qnt__overlay-body");
    overlay.append(bar, box);
    overlay.hidden = false;
    const token = {};
    overlayToken = token;
    // A placeholder app handle keeps the tab bodies hidden while the `apps` chunk loads.
    overlayApp = { unmount: () => undefined, setVisible: () => undefined };
    paint();
    const fail = (): void => {
      if (overlayToken !== token) return;
      box.replaceChildren(d.own(Statement({ lead: "App unavailable.", rest: `${code} cannot be shown inside this panel.`, size: "sm" })).el);
    };
    if (opts.loadApps === undefined) {
      fail();
      return;
    }
    opts.loadApps().then(
      (apps) => {
        if (overlayToken !== token) return;
        overlayApp = apps.mountApp(box, shell.inPlace(code), picked);
        overlayApp.setVisible(visible);
      },
      () => fail(),
    );
  };

  function closeOverlay(): void {
    if (overlayApp === undefined) return;
    overlayToken = undefined;
    overlayApp.unmount();
    overlayApp = undefined;
    overlay.hidden = true;
    overlay.replaceChildren();
    paint();
  }

  if (host !== undefined) {
    host.setFunctionTabs(
      QNT_TABS.map((t) => ({ id: t.id, label: t.label })),
      active,
      (id) => select(id as QntTab, false),
    );
  } else {
    fallbackTabs = d.own(Tabs({ items: QNT_TABS.map((t) => ({ id: t.id, label: t.label })), activeId: active, size: "function", onSelect: (id) => select(id as QntTab, false) }));
    tabRow.append(fallbackTabs.el);
  }
  ensure(active);
  paint();
  // Inactive tabs mount in idle slots, one tab per slot, so no long task lands when the user starts
  // interacting; selecting a tab that is not mounted yet mounts it on the spot (select → ensure).
  const rest = QNT_TABS.map((t) => t.id).filter((t) => t !== active);
  let cancelIdle: (() => void) | undefined;
  const schedule = (fn: () => void): (() => void) => {
    const w = globalThis as { requestIdleCallback?: (cb: () => void, o?: { timeout: number }) => number; cancelIdleCallback?: (h: number) => void };
    if (typeof w.requestIdleCallback === "function") {
      const h = w.requestIdleCallback(fn, { timeout: 2000 });
      return () => w.cancelIdleCallback?.(h);
    }
    const t = setTimeout(fn, 200);
    return () => clearTimeout(t);
  };
  const mountNextIdle = (): void => {
    const next = rest.find((t) => !mounts.has(t));
    if (next === undefined) {
      cancelIdle = undefined;
      return;
    }
    cancelIdle = schedule(() => {
      cancelIdle = undefined;
      if (!mounts.has(next)) {
        ensure(next);
        paint();
      }
      mountNextIdle();
    });
  };
  if (opts.eager === true) for (const t of rest) ensure(t);
  else mountNextIdle();

  return {
    unmount() {
      cancelIdle?.();
      closeOverlay();
      for (const m of mounts.values()) m.unmount();
      mounts.clear();
      host?.clearFunctionTabs();
      d.dispose();
      root.remove();
    },
    setVisible(v) {
      visible = v;
      root.hidden = !v;
      paint();
      overlayApp?.setVisible(v);
    },
  };
}
