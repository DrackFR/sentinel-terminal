// Root orchestrator (SPEC-0020 §4.4): custom titlebar with workspace tabs, the launchpad host of the
// active page (or the New-tab page), the launchpad toolbar, status bar, command palette and help
// sheet, plus the global keyboard map (§4.8). The shell never fetches and never logs user text.
import { CommandBar } from "../command-bar/CommandBar";
import { mockIdentityResolver, planCommand, unresolvedIdentity } from "../command-bar/dispatcher";
import type { Registry } from "../registry/bootstrap";
import type { CanonicalIdentity, IdentityQuery } from "../registry/contracts";
import { type LogRecord, getLogger, recentLogs } from "../telemetry/logger";
import { DemoBadge } from "../ui/DemoBadge";
import { renderKitGallery } from "../ui/gallery";
import { closeAllPopovers, openPopover, type PopoverHandle } from "../ui/popover";
import { openAddComponentPicker, panelSpecFromCatalog } from "./AddComponentPicker";
import { DEMO_FROZEN_UTC, DEMO_METRICS, DEMO_NOTIFICATIONS, type DemoOptions, buildDemoWorkspace } from "./demo/demo-workspace";
import {
  type DetachedPanelData,
  type DetachedWindowsClient,
  type LinkGroupBroadcast,
  createDetachedWindowsClient,
  detachedDataToPanelSpec,
  panelStateToDetachedData,
} from "./detached-client";
import type { WindowRect } from "./detached-geometry";
import { HelpSheet } from "./HelpSheet";
import { LaunchpadToolbar, buildLaunchpadControls } from "./LaunchpadToolbar";
import { LaunchpadView, ZOOM_STEPS } from "./LaunchpadView";
import type { Direction, LayoutManager, PanelState, PresetId } from "./layout";
import { NewTabPage } from "./NewTabPage";
import { openPageMenu } from "./PageMenu";
import { type WorkspacePersistence, createLocalStoragePersistence, createMemoryPersistence } from "./persistence";
import { getWorkspaceBridge, registerWorkspaceBridge } from "./workspace-bridge";
import { openWorkspacesMenu, type LayoutStore } from "./WorkspacesMenu";
import { getHostServices } from "./host-services";
import { openSaveScreen, openScreensMenu } from "./ScreensMenu";
import { StatusBar, readHeapMb } from "./StatusBar";
import { TabStrip } from "./TabStrip";
import { countingDataHub } from "./throughput";
import { CLOCK_ZONES, type ConnectionLabel, Titlebar, clockTime, zoneById } from "./Titlebar";
import { type WindowController, createWindowController } from "./window-controller";
import { MAX_MOUNTED_PANELS, MAX_TABS, type PageModel, type TabModel, WorkspaceModel } from "./workspace";

const log = getLogger("shell");

export const DOUBLE_ESC_MS = 350;
export const PAGE_FULL_MESSAGE = "Page full (12 panels). Add a page or close a panel.";
export const TAB_LIMIT_MESSAGE = `Tab limit reached (${MAX_TABS} tabs). Close a tab first.`;
export const STATUS_MESSAGE_MS = 5000;
export const NOTIFICATION_LIST = 20;

export interface ShellOptions {
  registry: Registry;
  /** Tile preset of the first page (default "32:9"). */
  preset?: PresetId;
  /** Monotonic ms (double-Esc), injectable. */
  now?: () => number;
  /** Epoch ms for the titlebar clock (demo freezes it). */
  wallClock?: () => number;
  keyTarget?: Document | HTMLElement;
  /** Default: createLocalStoragePersistence(); tests: createMemoryPersistence(). */
  persistence?: WorkspacePersistence;
  /** Default: createWindowController(). */
  windowController?: WindowController;
  /** Detached Launchpad windows client (SPEC-0020 A8). */
  detachedClient?: DetachedWindowsClient;
  /** `?demo=1` (§4.14). */
  demo?: DemoOptions;
  /** Host size override for the launchpad (tests). */
  measureHost?: (host: HTMLElement) => { width: number; height: number };
  /** Frame scheduler for pointer gestures (tests). */
  raf?: (cb: FrameRequestCallback) => number;
  /** Background one-second clock (default true); tests pass false and drive `tick()` themselves. */
  clock?: boolean;
  /** Debounced workspace autosave (default: on outside demo mode). */
  autosave?: boolean;
}

function isEditable(t: EventTarget | null): boolean {
  if (!(t instanceof HTMLElement)) return false;
  return t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT" || t.isContentEditable;
}

/** Runtime shape check of an identity returned across the ipc boundary. */
function isCanonicalIdentity(v: unknown): v is CanonicalIdentity {
  if (typeof v !== "object" || v === null) return false;
  const o = v as Record<string, unknown>;
  const optionalString = (x: unknown): boolean => x === undefined || typeof x === "string";
  return typeof o["figi"] === "string" && typeof o["symbolDisplay"] === "string" && optionalString(o["exchange"]) && optionalString(o["assetClass"]);
}

function arrowDirection(key: string): Direction | undefined {
  switch (key) {
    case "ArrowLeft":
      return "left";
    case "ArrowRight":
      return "right";
    case "ArrowUp":
      return "up";
    case "ArrowDown":
      return "down";
    default:
      return undefined;
  }
}

const isIssue = (r: LogRecord): boolean => r.level === "warn" || r.level === "error";

export class Shell {
  readonly tabs: WorkspaceModel;
  readonly commandBar: CommandBar;
  readonly titlebar: Titlebar;
  readonly tabStrip: TabStrip;
  readonly toolbar: LaunchpadToolbar;
  readonly statusBar: StatusBar;
  readonly helpSheet: HelpSheet;
  readonly root: HTMLElement;
  readonly stage: HTMLElement;
  private readonly registry: Registry;
  private readonly throughput: ReturnType<typeof countingDataHub>;
  private readonly now: () => number;
  private readonly wallClock: () => number;
  private readonly keyTarget: Document | HTMLElement;
  private readonly demo: DemoOptions | undefined;
  private readonly opts: ShellOptions;
  private readonly views = new Map<string, LaunchpadView>();
  private readonly visitedAt = new Map<string, number>();
  private visitSeq = 0;
  private newTabPage: NewTabPage | undefined;
  private gallery: { el: HTMLElement; dispose(): void } | undefined;
  private demoBadge: { el: HTMLElement; destroy(): void } | undefined;
  private activeLayoutSub: (() => void) | undefined;
  private activeLayoutRef: LayoutManager | undefined;
  private readonly unsubscribeWs: () => void;
  private alertNotifier: { stop(): void } | undefined;
  private layoutStore: LayoutStore | undefined;
  private readonly unsubscribeRestored: () => void;
  private readonly detachedClient: DetachedWindowsClient;
  private readonly unsubscribeRedock: () => void;
  private readonly unsubscribeLinkGroup: () => void;
  private readonly lastGroupState = new Map<string, string>();
  private applyingRemoteGroup = false;
  private lastEscAt = Number.NEGATIVE_INFINITY;
  private tickTimer: ReturnType<typeof setTimeout> | ReturnType<typeof setInterval> | undefined;
  private tickAlign: ReturnType<typeof setTimeout> | undefined;
  private message: { text: string; until: number } | undefined;
  private notifSeenTs = Number.NEGATIVE_INFINITY;
  private notifPop: PopoverHandle | undefined;
  private destroyed = false;
  private syncing = false;
  /** In-flight live identity resolutions (each removes itself once settled). */
  private readonly pendingResolutions = new Set<Promise<void>>();
  private readonly keyListener = (ev: Event): void => this.onKeyDown(ev as KeyboardEvent);
  private readonly onHidden = (): void => {
    if (document.visibilityState === "hidden") this.tabs.flush();
  };
  private readonly onPageHide = (): void => {
    this.tabs.flush();
  };

  constructor(root: HTMLElement, opts: ShellOptions) {
    this.opts = opts;
    this.demo = opts.demo;
    this.throughput = countingDataHub(opts.registry.dataHub);
    this.registry = { ...opts.registry, dataHub: this.throughput.client };
    this.now = opts.now ?? (() => performance.now());
    const frozen = this.demo !== undefined ? Date.parse(DEMO_FROZEN_UTC) : undefined;
    this.wallClock = opts.wallClock ?? (frozen !== undefined ? () => frozen : () => Date.now());
    this.keyTarget = opts.keyTarget ?? document;
    const persistence = this.demo !== undefined ? createMemoryPersistence() : (opts.persistence ?? createLocalStoragePersistence());
    this.tabs = new WorkspaceModel({
      persistence,
      now: this.wallClock,
      live: !this.registry.usingMockDataHub,
      canvas: () => this.lastCanvas(),
      preset: opts.preset ?? "32:9",
      autosave: this.demo === undefined && opts.autosave !== false,
    });

    this.root = root;
    root.classList.add("shell");
    if (this.demo !== undefined) root.classList.add("is-demo");
    const connection: ConnectionLabel = this.demo !== undefined ? "Demo" : this.registry.usingMockDataHub ? "Mock" : "Live";
    this.tabStrip = new TabStrip(this.tabs, {
      onNewTab: () => this.newTab(),
      isLive: (tab) => this.isTabLive(tab),
    });
    this.titlebar = new Titlebar({
      controller: opts.windowController ?? createWindowController(),
      tabStrip: this.tabStrip.el,
      connection,
      onCommandLine: (anchor) => this.openPalette({ anchor }),
      onNotifications: (anchor) => this.openNotifications(anchor),
      onClockClick: () => this.cycleClockZone(),
    });
    this.toolbar = new LaunchpadToolbar({
      ws: this.tabs,
      saveScreen: (a) => this.saveScreen(a),
      openScreens: (a) => this.openScreens(a),
      addComponent: (a) => this.openPicker(a),
      openPageMenu: (a) => void openPageMenu(a, this.tabs),
    });
    this.stage = document.createElement("main");
    this.stage.className = "stage";
    this.statusBar = new StatusBar({ onNotifications: (a) => this.openNotifications(a) });
    this.helpSheet = new HelpSheet(() => this.closeHelp());
    root.append(this.titlebar.el, this.toolbar.el, this.stage, this.statusBar.el, this.helpSheet.el);
    if (this.demo !== undefined) {
      this.demoBadge = DemoBadge();
      this.demoBadge.el.classList.add("app-demo");
      root.append(this.demoBadge.el);
    }

    this.commandBar = new CommandBar(root, {
      execute: (line, o) => this.executeInput(line, o),
      recentLines: () => this.tabs.recent,
    });
    this.detachedClient =
      opts.detachedClient ?? createDetachedWindowsClient(this.registry.dataHub, this.demo !== undefined || this.registry.usingMockDataHub);
    this.unsubscribeRedock = this.detachedClient.supported
      ? this.detachedClient.onRedock((panel) => {
          this.acceptRedockedPanel(panel);
        })
      : () => undefined;
    this.unsubscribeLinkGroup = this.detachedClient.supported
      ? this.detachedClient.onLinkGroup((ev) => {
          this.applyRemoteLinkGroup(ev);
        })
      : () => undefined;
    this.unsubscribeWs = this.tabs.subscribe(() => this.sync());
    if (this.demo === undefined) {
      registerWorkspaceBridge({
        snapshot: () => this.tabs.toPersisted(),
        apply: (ws) => this.tabs.replaceAll(ws),
        execute: (line) => this.executeInput(line),
      });
    }
    if (this.hostBacked()) {
      // AL: announce alerts the data host triggers (toast + WebView notification when granted).
      this.alertNotifier = getHostServices()?.startAlertNotifier({ openAlerts: () => void this.executeInput("AL") });
    }
    this.unsubscribeRestored = this.tabs.onPagesRestored((pages) => this.resolvePages(pages));
    try {
      this.keyTarget.addEventListener("keydown", this.keyListener);
      document.addEventListener("visibilitychange", this.onHidden);
      window.addEventListener("pagehide", this.onPageHide);

      if (this.demo !== undefined) {
        this.applyDemo(this.demo);
      } else {
        this.sync();
        this.resolveRestored();
        if (this.detachedClient.supported) {
          void this.detachedClient
            .takePendingRedocks()
            .then((list) => {
              if (this.destroyed) return;
              for (const p of list) this.acceptRedockedPanel(p);
            })
            .catch(() => undefined);
        }
      }
      this.tick();
      if (opts.clock !== false) this.startClock();
    } catch (e) {
      // A half-built shell must not survive as a zombie: its key, visibility
      // and pagehide listeners would keep flushing the broken workspace over
      // the recovery shell's. Destroy the model first so teardown never saves.
      try {
        this.tabs.destroy();
        this.destroy();
      } catch {
        // Keep the original error.
      }
      throw e;
    }
  }

  // --- accessors (test compatibility) ----------------------------------------
  /** Active page of the active tab. */
  get layout(): LayoutManager {
    return this.tabs.activePage.layout;
  }

  get activeView(): LaunchpadView {
    return this.ensureView(this.tabs.activePage);
  }

  /** Active page canvas element. */
  get canvas(): HTMLElement {
    return this.activeView.canvas;
  }

  get panelElements(): readonly HTMLElement[] {
    return this.activeView.panelElements;
  }

  get newTabPageElement(): HTMLElement | undefined {
    return this.newTabPage?.el;
  }

  get isNewTabShown(): boolean {
    return this.newTabPage !== undefined && !this.newTabPage.el.hidden;
  }

  get mountedPanelCount(): number {
    let n = 0;
    for (const v of this.views.values()) n += v.mountedCount;
    return n;
  }

  /** Test seam: the current upd/s figure. */
  get updatesPerSecond(): number {
    return this.throughput.ratePerSecond();
  }

  viewOfPage(pageId: string): LaunchpadView | undefined {
    return this.views.get(pageId);
  }

  // --- commands -----------------------------------------------------------
  /** Parses and executes one command line. Returns an error message on failure. */
  executeInput(line: string, opts: { target?: "current" | "new-tab" } = {}): string | undefined {
    // S4/D2: synthetic FIGIs exist only on the mock path; a live DataHub gets a FIGI only
    // from verified identity resolution.
    const mock = this.registry.usingMockDataHub;
    const plan = planCommand(line, mock ? mockIdentityResolver : unresolvedIdentity);
    if (!plan.ok) {
      return plan.error;
    }
    if (opts.target === "new-tab") {
      if (this.tabs.newTab() === undefined) {
        this.flash(TAB_LIMIT_MESSAGE);
        return TAB_LIMIT_MESSAGE;
      }
    }
    const layout = this.layout;
    const panel = layout.openPanel(plan.spec);
    if (panel === undefined) {
      this.flash(PAGE_FULL_MESSAGE);
      return PAGE_FULL_MESSAGE;
    }
    if (mock && panel.figi !== undefined) layout.markFigiOrigin(panel.id, "mock");
    this.tabs.addRecent(line);
    // Dot-command names are user text (S5): log the kind only.
    log.info("panel opened", { kind: plan.parsed.kind, panel: panel.id });
    if (!mock && plan.parsed.kind === "security") {
      const parsed = plan.parsed;
      this.resolveIdentityDetached(layout, panel, {
        symbol: parsed.symbol,
        ...(parsed.exchange !== undefined ? { exchange: parsed.exchange } : {}),
        ...(parsed.assetClass !== undefined ? { assetClass: parsed.assetClass } : {}),
      });
    }
    return undefined;
  }

  /**
   * Live path (D1): the panel opened unresolved (its only undo entry). A detached resolution then
   * applies the canonical identity without an undo entry. Rejections and `undefined` results change
   * nothing; the symbol and command text are never logged (S5).
   */
  private resolveIdentityDetached(layout: LayoutManager, panel: PanelState, query: IdentityQuery): void {
    const resolver = this.registry.resolveIdentity;
    const expectedSymbol = panel.symbol;
    if (resolver === undefined || expectedSymbol === undefined) return;
    const panelId = panel.id;
    const tracked: Promise<void> = new Promise<CanonicalIdentity | undefined>((resolve) => resolve(resolver(query)))
      .then(
        (identity) => {
          if (identity === undefined) {
            layout.markIdentityUnresolved(panelId, expectedSymbol);
            return;
          }
          if (!isCanonicalIdentity(identity)) {
            log.warn("identity resolution returned an invalid identity; ignored", { panel: panelId });
            layout.markIdentityUnresolved(panelId, expectedSymbol);
            return;
          }
          layout.applyResolvedIdentity(panelId, expectedSymbol, identity);
        },
        () => {
          log.warn("identity resolution failed", { panel: panelId });
          layout.markIdentityUnresolved(panelId, expectedSymbol);
        },
      )
      .finally(() => {
        this.pendingResolutions.delete(tracked);
      });
    this.pendingResolutions.add(tracked);
  }

  /** §4.9 D5/S4 on restore: symbol-bearing panels without a verified FIGI are re-resolved (live only). */
  private resolveRestored(): void {
    for (const tab of this.tabs.tabs) this.resolvePages(tab.pages);
  }

  /** Same rule for pages rebuilt later: a reopened tab (Ctrl+Shift+T) or a loaded screen. */
  private resolvePages(pages: readonly PageModel[]): void {
    if (this.registry.usingMockDataHub || this.registry.resolveIdentity === undefined) return;
    for (const page of pages) {
      for (const p of page.layout.panels) {
        if (p.symbol !== undefined && p.figiOrigin !== "verified") {
          this.resolveIdentityDetached(page.layout, p, {
            symbol: p.symbol,
            ...(p.exchange !== undefined ? { exchange: p.exchange } : {}),
            ...(p.assetClass !== undefined ? { assetClass: p.assetClass } : {}),
          });
        }
      }
    }
  }

  /** Test seam: resolves once every in-flight identity resolution has settled. */
  async whenIdentityResolved(): Promise<void> {
    while (this.pendingResolutions.size > 0) {
      await Promise.allSettled([...this.pendingResolutions]);
    }
  }

  setPreset(id: PresetId): void {
    this.layout.setPreset(id);
  }

  // --- tabs -----------------------------------------------------------------
  /** Ctrl+T / "+": a fresh "New tab" (refused past 16 with a status message). */
  newTab(): boolean {
    const tab = this.tabs.newTab();
    if (tab === undefined) {
      this.flash(TAB_LIMIT_MESSAGE);
      return false;
    }
    this.newTabPage?.focusLauncher();
    return true;
  }

  private isTabLive(tab: TabModel): boolean {
    const page = tab.pages[tab.activePageIndex];
    return page !== undefined && page.layout.panels.some((p) => p.freshness.code === "A");
  }

  // --- palette, picker, screens ----------------------------------------------
  openPalette(o: { anchor?: HTMLElement; initial?: string; target?: "current" | "new-tab" } = {}): void {
    this.commandBar.open({ anchor: o.anchor ?? this.titlebar.cmdline, ...(o.initial !== undefined ? { initial: o.initial } : {}), ...(o.target !== undefined ? { target: o.target } : {}) });
  }

  openPicker(anchor: HTMLElement = this.toolbar.addButton): void {
    openAddComponentPicker(anchor, {
      registry: this.registry,
      recentLines: () => this.tabs.recent,
      onPick: (entry) => {
        const layout = this.layout;
        const focused = layout.focusedPanel;
        const panel = layout.openPanel(panelSpecFromCatalog(entry, focused));
        if (panel === undefined) {
          this.flash(PAGE_FULL_MESSAGE);
          return;
        }
        if (this.registry.usingMockDataHub && panel.figi !== undefined) layout.markFigiOrigin(panel.id, "mock");
      },
    });
  }

  saveScreen(anchor?: HTMLElement): void {
    openSaveScreen(anchor ?? this.toolbar.el.querySelector<HTMLElement>(".tbtn") ?? this.toolbar.el, this.tabs);
  }

  openScreens(anchor: HTMLElement): void {
    openScreensMenu(anchor, this.tabs);
  }

  // --- help ---------------------------------------------------------------
  get isHelpOpen(): boolean {
    return this.helpSheet.isOpen;
  }

  openHelp(panelId?: string): void {
    const layout = this.layout;
    const panel = panelId !== undefined ? layout.getPanel(panelId) : layout.focusedPanel;
    const help = panel === undefined ? undefined : this.activeView.viewOf(panel.id)?.help;
    this.helpSheet.open(panel?.commandCode, help);
  }

  closeHelp(): void {
    this.helpSheet.close();
  }

  // --- zoom ---------------------------------------------------------------
  /** Ctrl+Alt+Up/Down: launchpad zoom step; returns the numeric scale now in effect. */
  stepZoom(delta: 1 | -1): number {
    const layout = this.layout;
    const i = ZOOM_STEPS.indexOf(layout.zoom);
    const next = ZOOM_STEPS[Math.min(ZOOM_STEPS.length - 1, Math.max(0, (i < 0 ? 2 : i) + delta))] ?? 1;
    layout.setZoom(next);
    return this.activeView.zoomScale;
  }

  // --- notifications and status -------------------------------------------------
  private issues(): readonly LogRecord[] {
    return recentLogs().filter(isIssue);
  }

  private openNotifications(anchor: HTMLElement): void {
    if (this.notifPop !== undefined) {
      this.notifPop.close();
      return;
    }
    const box = document.createElement("div");
    box.className = "notif-pop";
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-label", "Notifications");
    const head = document.createElement("div");
    head.className = "ui-menu__label";
    head.textContent = "Notifications";
    box.append(head);
    const list = this.issues().slice(-NOTIFICATION_LIST).reverse();
    if (list.length === 0) {
      const empty = document.createElement("div");
      empty.className = "notif-pop__empty";
      empty.textContent = "No warnings or errors.";
      box.append(empty);
    }
    for (const r of list) {
      const row = document.createElement("div");
      row.className = `notif-pop__row is-${r.level}`;
      const t = document.createElement("span");
      t.className = "notif-pop__time";
      t.textContent = clockTime(r.ts, undefined);
      const s = document.createElement("span");
      s.className = "notif-pop__scope";
      s.textContent = r.scope;
      const m = document.createElement("span");
      m.className = "notif-pop__msg";
      m.textContent = r.message;
      row.append(t, s, m);
      box.append(row);
    }
    this.notifSeenTs = Date.now();
    this.notifPop = openPopover(anchor, box, { width: 360, align: "end", autoFocus: false, onClose: () => (this.notifPop = undefined) });
    this.refreshStatus();
  }

  /** Transient status message (status bar issue slot). Never user text. */
  /** True when a real data host backs this shell (not the demo workspace, not the mock DataHub). */
  private hostBacked(): boolean {
    return this.demo === undefined && !this.registry.usingMockDataHub && getHostServices() !== undefined;
  }

  private openWorkspaces(anchor: HTMLElement): void {
    const bridge = getWorkspaceBridge();
    const services = getHostServices();
    if (bridge === undefined || services === undefined) return;
    this.layoutStore ??= services.layoutStore();
    openWorkspacesMenu(anchor, this.layoutStore, bridge, (t) => this.flash(t));
  }

  flash(text: string): void {
    this.message = { text, until: this.now() + STATUS_MESSAGE_MS };
    this.refreshStatus();
  }

  get statusMessage(): string | undefined {
    return this.message !== undefined && this.message.until > this.now() ? this.message.text : undefined;
  }

  private refreshStatus(): void {
    const layout = this.layout;
    const demo = this.demo;
    const issues = this.issues();
    const last = issues[issues.length - 1];
    const live = !this.registry.usingMockDataHub || demo !== undefined;
    const galleryOn = this.gallery !== undefined && this.tabs.activeTab === this.tabs.tabs[0] && demo?.screen === "00";
    const nt = this.isNewTabShown;
    this.statusBar.update({
      panels: galleryOn ? 4 : layout.panels.length,
      layoutLabel: galleryOn ? "Kitchen sink" : nt ? "Start page" : layout.preset.label,
      live,
      rate: demo !== undefined ? DEMO_METRICS[demo.screen].rate : this.throughput.ratePerSecond(),
      memMb: demo !== undefined ? DEMO_METRICS[demo.screen].memMb : readHeapMb(),
      lastIssue: this.statusMessage ?? (demo !== undefined ? undefined : last?.message),
    });
    const unseen = demo !== undefined ? DEMO_NOTIFICATIONS : issues.filter((r) => r.ts > this.notifSeenTs).length;
    this.titlebar.setNotifications(unseen);
  }

  private cycleClockZone(): void {
    const i = CLOCK_ZONES.findIndex((z) => z.id === this.tabs.marketClockZone);
    const next = CLOCK_ZONES[(i + 1) % CLOCK_ZONES.length] ?? CLOCK_ZONES[0];
    if (next !== undefined) this.tabs.setMarketClockZone(next.id);
    this.renderClock();
  }

  private renderClock(): void {
    const t = this.wallClock();
    const zone = zoneById(this.tabs.marketClockZone);
    this.titlebar.setClock(zone.label, clockTime(t, zone.timeZone), clockTime(t, "UTC"));
  }

  /** One timer aligned to the second: clock, status bar, panel phases, New-tab line, live dots. */
  private startClock(): void {
    const ms = 1000 - (Date.now() % 1000);
    this.tickAlign = setTimeout(() => {
      this.tickAlign = undefined;
      if (this.destroyed) return;
      this.tick();
      this.tickTimer = setInterval(() => this.tick(), 1000);
    }, ms);
  }

  /** One-second tick (also called directly by tests). */
  tick(): void {
    if (this.destroyed) return;
    this.renderClock();
    this.refreshStatus();
    this.views.get(this.tabs.activePage.id)?.tick();
    this.newTabPage?.render();
    this.tabStrip.render();
  }

  // --- reconcile ------------------------------------------------------------
  private lastCanvas(): { width: number; height: number } {
    const page = this.tabsReady() ? this.tabs.activePage : undefined;
    return page?.layout.canvasSize ?? { width: 1920, height: 1000 };
  }

  private tabsReady(): boolean {
    return (this as { tabs?: WorkspaceModel }).tabs !== undefined && this.tabs.tabs.length > 0;
  }

  private ensureView(page: PageModel): LaunchpadView {
    let view = this.views.get(page.id);
    if (view === undefined) {
      view = new LaunchpadView(page, {
        registry: this.registry,
        demo: this.demo !== undefined,
        wallClock: () => this.wallClock(),
        clockText: () => clockTime(this.wallClock(), zoneById(this.tabs.marketClockZone).timeZone),
        tabTitle: () => this.tabs.tabOf(page)?.title ?? "",
        openHelp: (panelId) => this.openHelp(panelId),
        execute: (line) => this.executeInput(line),
        ...(this.detachedClient.supported ? { detachPanel: (panelId, rect) => void this.detachPanel(panelId, rect) } : {}),
        resolveIdentity: (panelId, expectedSymbol, query) => {
          const p = page.layout.getPanel(panelId);
          if (p !== undefined && p.symbol === expectedSymbol) this.resolveIdentityDetached(page.layout, p, query);
        },
        buildWsBody: () =>
          buildLaunchpadControls({
            ws: this.tabs,
            saveScreen: (a) => this.saveScreen(a),
            openScreens: (a) => this.openScreens(a),
            addComponent: (a) => this.openPicker(a),
            openPageMenu: (a) => void openPageMenu(a, this.tabs),
            ...(this.hostBacked() ? { openWorkspaces: (a: HTMLElement) => this.openWorkspaces(a) } : {}),
          }),
        ...(this.opts.measureHost !== undefined ? { measureHost: this.opts.measureHost } : {}),
        ...(this.opts.raf !== undefined ? { raf: this.opts.raf } : {}),
      });
      view.el.hidden = true;
      this.views.set(page.id, view);
      this.stage.append(view.el);
    }
    return view;
  }

  /** Re-reads the workspace: tab strip, the active page's view (mount policy), New-tab page, toolbar. */
  sync(): void {
    if (this.destroyed || this.syncing) return;
    this.syncing = true;
    try {
      const page = this.tabs.activePage;
      const known = new Set<string>();
      for (const t of this.tabs.tabs) for (const p of t.pages) known.add(p.id);
      for (const [id, v] of this.views) {
        if (!known.has(id)) {
          v.destroy();
          this.views.delete(id);
          this.visitedAt.delete(id);
        }
      }
      const active = this.ensureView(page);
      for (const [id, v] of this.views) {
        if (id !== page.id && !v.el.hidden) v.setActive(false);
      }
      if (this.visitedAt.get(page.id) === undefined || active.el.hidden || !active.isHydrated) {
        this.visitSeq += 1;
        this.visitedAt.set(page.id, this.visitSeq);
      }
      if (active.el.hidden || !active.isHydrated) active.setActive(true);
      this.enforceMountCap(page.id);
      this.watchActiveLayout(page.layout);
      this.syncPage();
      this.tabStrip.render();
    } finally {
      this.syncing = false;
    }
  }

  /** §4.3 mount policy: beyond MAX_MOUNTED_PANELS, the least-recently-visited pages are dehydrated. */
  private enforceMountCap(activeId: string): void {
    let total = this.mountedPanelCount;
    if (total <= MAX_MOUNTED_PANELS) return;
    const order = [...this.views.entries()]
      .filter(([id, v]) => id !== activeId && v.isHydrated)
      .sort((a, b) => (this.visitedAt.get(a[0]) ?? 0) - (this.visitedAt.get(b[0]) ?? 0));
    for (const [, v] of order) {
      if (total <= MAX_MOUNTED_PANELS) break;
      total -= v.mountedCount;
      v.dehydrate();
    }
  }

  private watchActiveLayout(layout: LayoutManager): void {
    if (this.activeLayoutRef === layout) return;
    this.activeLayoutSub?.();
    this.activeLayoutRef = layout;
    this.snapshotGroupState(layout);
    this.activeLayoutSub = layout.subscribe(() => {
      this.syncPage();
      this.detectAndBroadcastGroupChanges(layout);
    });
  }

  // --- detached windows (SPEC-0020 A8) --------------------------------------
  /** Detaches `panelId` from the active page into its own peer native OS window. */
  async detachPanel(panelId: string, rect?: WindowRect): Promise<boolean> {
    if (!this.detachedClient.supported || this.destroyed) return false;
    const layout = this.layout;
    if (layout.locked) return false;
    const panel = layout.getPanel(panelId);
    if (panel === undefined) return false;
    const payload = panelStateToDetachedData(panel);
    try {
      await this.detachedClient.detachPanel(payload, rect);
      if (!this.destroyed) {
        layout.closePanel(panelId);
        this.tabs.flush();
      }
      return true;
    } catch {
      if (!this.destroyed) {
        log.warn("detach panel failed", { panel: panelId });
        this.flash("Could not open detached window.");
      }
      return false;
    }
  }

  /** Accepts a panel re-docked from a detached window into the active Launchpad page. */
  acceptRedockedPanel(data: DetachedPanelData): PanelState | undefined {
    if (this.destroyed) return undefined;
    const live = !this.registry.usingMockDataHub;
    const spec = detachedDataToPanelSpec(data, { live });
    let layout = this.layout;
    let panel = layout.openPanel(spec);
    if (panel === undefined) {
      if (this.tabs.addPage() !== undefined || this.tabs.newTab() !== undefined) {
        layout = this.layout;
        panel = layout.openPanel(spec);
      }
    }
    if (panel === undefined) {
      this.flash(PAGE_FULL_MESSAGE);
      return undefined;
    }
    if (data.figiOrigin === "verified" || (!live && data.figiOrigin === "mock")) {
      layout.markFigiOrigin(panel.id, data.figiOrigin);
    }
    if (typeof data.functionTab === "string" && data.functionTab !== "") {
      layout.setFunctionTab(panel.id, data.functionTab);
    }
    if (live && panel.symbol !== undefined && panel.figiOrigin !== "verified") {
      this.resolveIdentityDetached(layout, panel, {
        symbol: panel.symbol,
        ...(panel.exchange !== undefined ? { exchange: panel.exchange } : {}),
        ...(panel.assetClass !== undefined ? { assetClass: panel.assetClass } : {}),
      });
    }
    this.tabs.flush();
    return panel;
  }

  private snapshotGroupState(layout: LayoutManager): void {
    this.lastGroupState.clear();
    for (const p of layout.panels) {
      if (p.group !== "None" && p.symbol !== undefined) {
        this.lastGroupState.set(p.group, `${p.symbol}|${p.figi ?? ""}`);
      }
    }
  }

  private detectAndBroadcastGroupChanges(layout: LayoutManager): void {
    if (!this.detachedClient.supported || this.applyingRemoteGroup) {
      this.snapshotGroupState(layout);
      return;
    }
    for (const p of layout.panels) {
      if (p.group === "None" || p.symbol === undefined) continue;
      const sig = `${p.symbol}|${p.figi ?? ""}`;
      if (this.lastGroupState.get(p.group) !== sig) {
        this.lastGroupState.set(p.group, sig);
        void this.detachedClient
          .broadcastLinkGroup({
            sourceWindow: "main",
            group: p.group,
            symbol: p.symbol,
            figi: p.figi ?? null,
            exchange: p.exchange ?? null,
            assetClass: p.assetClass ?? null,
            figiOrigin: p.figiOrigin ?? null,
          })
          .catch(() => undefined);
      }
    }
  }

  private applyRemoteLinkGroup(ev: LinkGroupBroadcast): void {
    if (this.destroyed || ev.sourceWindow === "main" || ev.group === "None") return;
    const layout = this.layout;
    const match = layout.panels.find((p) => p.group === ev.group);
    if (match === undefined) return;
    if (match.symbol === ev.symbol && (match.figi ?? null) === (ev.figi ?? null)) return;
    this.applyingRemoteGroup = true;
    try {
      const target: { symbol: string; figi?: string; exchange?: string; assetClass?: string; figiOrigin?: "mock" | "verified" } = {
        symbol: ev.symbol,
      };
      if (typeof ev.figi === "string" && ev.figi !== "") target.figi = ev.figi;
      if (typeof ev.exchange === "string" && ev.exchange !== "") target.exchange = ev.exchange;
      if (typeof ev.assetClass === "string" && ev.assetClass !== "") target.assetClass = ev.assetClass;
      if (ev.figiOrigin === "mock" || ev.figiOrigin === "verified") target.figiOrigin = ev.figiOrigin;
      layout.retargetSecurity(match.id, target);
      this.snapshotGroupState(layout);
    } finally {
      this.applyingRemoteGroup = false;
    }
  }

  /** Active-page dependent chrome: New-tab page vs canvas, toolbar, status bar. */
  private syncPage(): void {
    if (this.destroyed) return;
    const page = this.tabs.activePage;
    const galleryOn = this.gallery !== undefined && this.tabs.activeTab === this.tabs.tabs[0];
    const empty = page.layout.panels.length === 0 && !galleryOn;
    if (empty && this.newTabPage === undefined) {
      this.newTabPage = new NewTabPage({
        ws: this.tabs,
        demo: this.demo !== undefined,
        wallClock: () => this.wallClock(),
        execute: (line) => this.executeInput(line),
        openPalette: (anchor, initial) => this.openPalette({ anchor, initial }),
        openHelp: () => this.openHelp(),
        ...(this.demo?.screen === "03" ? { initialLauncher: "PETR4 B3 EQ" } : {}),
      });
      this.stage.append(this.newTabPage.el);
    }
    if (this.newTabPage !== undefined) {
      this.newTabPage.el.hidden = !empty;
      if (empty) this.newTabPage.render();
    }
    if (this.gallery !== undefined) this.gallery.el.hidden = !galleryOn;
    const view = this.views.get(page.id);
    if (view !== undefined) view.el.classList.toggle("is-covered", empty || galleryOn);
    this.root.classList.toggle("is-newtab", empty);
    this.root.classList.toggle("is-gallery", galleryOn);
    this.toolbar.el.hidden = empty || galleryOn;
    this.toolbar.refresh();
    this.refreshStatus();
    // The tab's live dot follows its panels' freshness.
    this.tabStrip.render();
  }

  // --- demo (§4.14) -----------------------------------------------------------
  private applyDemo(demo: DemoOptions): void {
    if (demo.screen === "00" && demo.fn === undefined) {
      const g = document.createElement("div");
      g.className = "gallery-host";
      const dispose = renderKitGallery(g);
      this.gallery = { el: g, dispose };
      this.stage.append(g);
    }
    this.sync();
    const out = buildDemoWorkspace(this, demo);
    this.sync();
    if (demo.overlay === "palette") {
      this.openPalette({ initial: "AAPL D" });
    } else if (demo.overlay === "picker") {
      this.openPicker();
    } else if (out.menuPanelId !== undefined) {
      const view = this.activeView.viewOf(out.menuPanelId);
      view?.openOptions("settings");
    } else if (out.actionPanelId !== undefined) {
      this.activeView.viewOf(out.actionPanelId)?.openHeaderAction();
    }
  }

  // --- keyboard -----------------------------------------------------------
  private focusedView(): ReturnType<LaunchpadView["viewOf"]> {
    return this.activeView.viewOf(this.layout.focusedPanelId);
  }

  private onKeyDown(ev: KeyboardEvent): void {
    // Widgets consume keys first (bubble phase); a handled event never reaches the shell.
    if (ev.defaultPrevented) return;
    const mod = ev.ctrlKey || ev.metaKey;
    const key = ev.key;
    const lower = key.length === 1 ? key.toLowerCase() : key;

    // Auto-repeat keydowns must never count as a second tap (double-Esc).
    if (key === "Escape" && ev.repeat) return;

    if (this.isHelpOpen) {
      if (key === "Escape" || key === "F1") {
        ev.preventDefault();
        this.closeHelp();
      }
      return;
    }

    if (this.commandBar.isOpen) {
      if (mod && !ev.altKey && lower === "k") {
        ev.preventDefault();
        this.commandBar.close();
        return;
      }
      if (!mod && this.commandBar.handleKey(ev)) {
        ev.preventDefault();
        this.lastEscAt = Number.NEGATIVE_INFINITY;
      }
      return;
    }

    const editable = isEditable(ev.target);

    if (mod && !ev.altKey && !ev.shiftKey && lower === "k") {
      ev.preventDefault();
      this.openPalette();
      return;
    }
    if (!mod && !ev.altKey && !editable && (key === "`" || key === "§" || ev.code === "Backquote")) {
      ev.preventDefault();
      this.openPalette();
      return;
    }
    if (key === "F1") {
      ev.preventDefault();
      this.openHelp();
      return;
    }
    if (mod && !ev.altKey && !ev.shiftKey && lower === "t") {
      ev.preventDefault();
      this.newTab();
      return;
    }
    if (editable) return;

    const layout = this.layout;
    // Tabs and pages (not layout-undo entries).
    if (mod && !ev.altKey) {
      if (ev.shiftKey && lower === "t") {
        ev.preventDefault();
        this.tabs.reopenClosedTab();
        return;
      }
      if (!ev.shiftKey && lower === "w") {
        ev.preventDefault();
        this.tabs.closeTab(this.tabs.activeTab.id);
        return;
      }
      if (key === "Tab") {
        ev.preventDefault();
        this.tabs.cycleTab(ev.shiftKey ? -1 : 1);
        return;
      }
      if (!ev.shiftKey && /^[1-9]$/.test(key)) {
        ev.preventDefault();
        this.tabs.activateTabIndex(key === "9" ? -1 : Number(key) - 1);
        return;
      }
      if (ev.shiftKey && (key === "PageUp" || key === "PageDown")) {
        ev.preventDefault();
        const t = this.tabs.activeTab;
        const i = this.tabs.tabs.indexOf(t);
        this.tabs.moveTab(t.id, i + (key === "PageUp" ? -1 : 1));
        return;
      }
    }
    if (key === "F2" && !mod && !ev.altKey) {
      ev.preventDefault();
      this.tabStrip.startRename(this.tabs.activeTab.id);
      return;
    }
    if (ev.altKey && !mod && (key === "PageUp" || key === "PageDown")) {
      ev.preventDefault();
      this.tabs.cyclePage(key === "PageUp" ? -1 : 1);
      return;
    }

    if (key === "Escape") {
      if (layout.maximizedId !== undefined) {
        ev.preventDefault();
        layout.restoreMaximized();
        this.lastEscAt = Number.NEGATIVE_INFINITY;
        return;
      }
      const t = this.now();
      if (t - this.lastEscAt <= DOUBLE_ESC_MS) {
        this.lastEscAt = Number.NEGATIVE_INFINITY;
        layout.closeFocused();
      } else {
        this.lastEscAt = t;
      }
      return;
    }
    if (key === "Tab" && !mod && !ev.altKey) {
      ev.preventDefault();
      layout.cycleFocus(ev.shiftKey ? -1 : 1);
      return;
    }
    if (mod && !ev.altKey) {
      if (!ev.shiftKey && lower === "z") {
        ev.preventDefault();
        layout.undo();
        return;
      }
      if ((ev.shiftKey && lower === "z") || (!ev.shiftKey && lower === "y")) {
        ev.preventDefault();
        layout.redo();
        return;
      }
      if (ev.shiftKey && lower === "m") {
        ev.preventDefault();
        const id = layout.focusedPanelId;
        if (id !== undefined) layout.toggleMaximize(id);
        return;
      }
      if (ev.shiftKey && lower === "l") {
        ev.preventDefault();
        layout.setLocked(!layout.locked);
        return;
      }
      if (!ev.shiftKey && lower === "s") {
        ev.preventDefault();
        this.saveScreen();
        return;
      }
      if (!ev.shiftKey && lower === "e") {
        const v = this.focusedView();
        if (v !== undefined && v.canExportCsv) {
          ev.preventDefault();
          v.runExport("csv");
        }
        return;
      }
      if (!ev.shiftKey && lower === "q" && this.detachedClient.supported) {
        ev.preventDefault();
        this.tabs.flush();
        void this.detachedClient.quitApp();
        return;
      }
    }
    const dir = arrowDirection(key);
    if (dir === undefined) return;
    if (mod && ev.altKey) {
      if (dir === "up" || dir === "down") {
        ev.preventDefault();
        this.stepZoom(dir === "up" ? 1 : -1);
      }
      return;
    }
    const id = layout.focusedPanelId;
    if (id === undefined) return;
    if (ev.altKey && !mod) {
      ev.preventDefault();
      layout.resizePanel(id, dir, ev.shiftKey);
    } else if (ev.shiftKey && !ev.altKey) {
      ev.preventDefault();
      layout.movePanel(id, dir, mod);
    }
  }

  // --- teardown -------------------------------------------------------------
  destroy(): void {
    if (this.destroyed) return;
    this.tabs.flush();
    this.destroyed = true;
    if (this.demo === undefined) registerWorkspaceBridge(undefined);
    this.alertNotifier?.stop();
    if (this.tickAlign !== undefined) clearTimeout(this.tickAlign);
    if (this.tickTimer !== undefined) clearInterval(this.tickTimer);
    this.keyTarget.removeEventListener("keydown", this.keyListener);
    document.removeEventListener("visibilitychange", this.onHidden);
    window.removeEventListener("pagehide", this.onPageHide);
    closeAllPopovers();
    this.unsubscribeRedock();
    this.unsubscribeLinkGroup();
    this.unsubscribeWs();
    this.unsubscribeRestored();
    this.activeLayoutSub?.();
    for (const v of this.views.values()) v.destroy();
    this.views.clear();
    this.newTabPage?.destroy();
    this.gallery?.dispose();
    this.demoBadge?.destroy();
    this.commandBar.destroy();
    this.helpSheet.destroy();
    this.toolbar.destroy();
    this.tabStrip.destroy();
    this.titlebar.destroy();
    this.statusBar.destroy();
    this.tabs.destroy();
    this.throughput.dispose();
    this.root.classList.remove("shell", "is-demo", "is-newtab", "is-gallery");
  }
}

