// Detached Launchpad window shell (SPEC-0020 A8): one peer OS window hosting a single panel.
// No leader election and no browser broadcast bus (Rule S4): this window subscribes directly to the
// Rust DataHub and syncs panel state / redock / link groups through Rust `AppState` commands and
// Tauri events. Reuses `PanelView`, `CommandBar`, `HelpSheet`, `StatusBar` and `WindowController`.
import { CommandBar } from "../command-bar/CommandBar";
import { mockIdentityResolver, planCommand, unresolvedIdentity } from "../command-bar/dispatcher";
import type { Registry } from "../registry/bootstrap";
import type { CanonicalIdentity, IdentityQuery } from "../registry/contracts";
import { type LogRecord, getLogger, recentLogs } from "../telemetry/logger";
import { Button } from "../ui/Button";
import { icon } from "../ui/icons";
import { closeAllPopovers, openPopover, type PopoverHandle } from "../ui/popover";
import {
  type DetachedPanelData,
  type DetachedWindowsClient,
  type LinkGroupBroadcast,
  createDetachedWindowsClient,
  detachedDataToPanelSpec,
  panelStateToDetachedData,
} from "./detached-client";
import { HelpSheet } from "./HelpSheet";
import { LayoutManager, type PanelState, type TickerGroup } from "./layout";
import { type PanelEnv, PanelView } from "./PanelView";
import { StatusBar, readHeapMb } from "./StatusBar";
import { countingDataHub } from "./throughput";
import { type ConnectionLabel, clockTime } from "./Titlebar";
import { type WindowController, createWindowController } from "./window-controller";

const log = getLogger("detached");

const NO_DRAG = "button, input, .cmdline, [data-no-drag]";
const NOTIFICATION_LIST = 20;
const STATUS_MESSAGE_MS = 5000;

export interface DetachedShellOptions {
  /** Tauri window label (`lp-...`). */
  windowId: string;
  registry: Registry;
  /** Optional initial panel data (tests); otherwise loaded from Rust via `get_detached_window`. */
  initialPanel?: DetachedPanelData;
  now?: () => number;
  wallClock?: () => number;
  keyTarget?: Document | HTMLElement;
  windowController?: WindowController;
  detachedClient?: DetachedWindowsClient;
  clock?: boolean;
}

function isEditable(t: EventTarget | null): boolean {
  if (!(t instanceof HTMLElement)) return false;
  return t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT" || t.isContentEditable;
}

function isCanonicalIdentity(v: unknown): v is CanonicalIdentity {
  if (typeof v !== "object" || v === null) return false;
  const o = v as Record<string, unknown>;
  const optStr = (x: unknown): boolean => x === undefined || typeof x === "string";
  return typeof o["figi"] === "string" && typeof o["symbolDisplay"] === "string" && optStr(o["exchange"]) && optStr(o["assetClass"]);
}

const isIssue = (r: LogRecord): boolean => r.level === "warn" || r.level === "error";

export class DetachedShell {
  readonly windowId: string;
  readonly root: HTMLElement;
  readonly stage: HTMLElement;
  readonly layout: LayoutManager;
  readonly commandBar: CommandBar;
  readonly statusBar: StatusBar;
  readonly helpSheet: HelpSheet;
  private readonly registry: Registry;
  private readonly throughput: ReturnType<typeof countingDataHub>;
  private readonly controller: WindowController;
  private readonly detachedClient: DetachedWindowsClient;
  private readonly now: () => number;
  private readonly wallClock: () => number;
  private readonly keyTarget: Document | HTMLElement;
  private readonly cmdline: HTMLButtonElement;
  private readonly maximizeButton: HTMLButtonElement;
  private readonly notifCount: HTMLElement;
  private readonly notifButton: HTMLButtonElement;
  private panelView: PanelView | undefined;
  private recentLines: string[] = [];
  private maximized = false;
  private destroyed = false;
  private applyingRemoteGroup = false;
  private lastSyncedSignature = "";
  private lastGroupSignature = "";
  private message: { text: string; until: number } | undefined;
  private notifSeenTs = Number.NEGATIVE_INFINITY;
  private notifPop: PopoverHandle | undefined;
  private tickTimer: ReturnType<typeof setInterval> | undefined;
  private tickAlign: ReturnType<typeof setTimeout> | undefined;
  private readonly pendingResolutions = new Set<Promise<void>>();
  private readonly unsubscribeLayout: () => void;
  private readonly unsubscribeLinkGroup: () => void;
  private readonly keyListener = (ev: Event): void => this.onKeyDown(ev as KeyboardEvent);
  private readonly onResize = (): void => {
    void this.refreshMaximized();
  };

  constructor(root: HTMLElement, opts: DetachedShellOptions) {
    this.windowId = opts.windowId;
    this.root = root;
    this.throughput = countingDataHub(opts.registry.dataHub);
    this.registry = { ...opts.registry, dataHub: this.throughput.client };
    this.controller = opts.windowController ?? createWindowController();
    this.detachedClient = opts.detachedClient ?? createDetachedWindowsClient(this.registry.dataHub, this.registry.usingMockDataHub);
    this.now = opts.now ?? (() => performance.now());
    this.wallClock = opts.wallClock ?? (() => Date.now());
    this.keyTarget = opts.keyTarget ?? document;
    this.layout = new LayoutManager({ preset: "16:9", idPrefix: `${opts.windowId}:` });

    root.classList.add("shell", "shell--detached");

    // --- 32px frameless detached titlebar ---
    const titlebar = document.createElement("header");
    titlebar.className = "titlebar titlebar--detached";

    const mark = document.createElement("div");
    mark.className = "tb-mark";
    const markText = document.createElement("span");
    markText.textContent = "SENTINEL";
    mark.append(markText);

    this.cmdline = document.createElement("button");
    this.cmdline.type = "button";
    this.cmdline.className = "cmdline cmdline--detached";
    this.cmdline.setAttribute("aria-label", "Open command palette");
    const ph = document.createElement("span");
    ph.className = "cmdline__ph";
    ph.textContent = "Search functions, securities, commands";
    const kbd = document.createElement("span");
    kbd.className = "kbd";
    kbd.textContent = "Ctrl K";
    this.cmdline.append(icon("search", 12), ph, kbd);
    this.cmdline.addEventListener("click", () => this.openPalette({ anchor: this.cmdline }));

    const drag = document.createElement("div");
    drag.className = "tb-drag";

    const actions = document.createElement("div");
    actions.className = "tb-detached-actions";

    const redockBtn = document.createElement("button");
    redockBtn.type = "button";
    redockBtn.className = "tb-act-btn";
    redockBtn.dataset["action"] = "redock";
    redockBtn.setAttribute("aria-label", "Re-dock to main window");
    redockBtn.append(icon("detach", 12), document.createTextNode("Re-dock"));
    redockBtn.addEventListener("click", () => void this.redock());

    const showMainBtn = document.createElement("button");
    showMainBtn.type = "button";
    showMainBtn.className = "tb-act-btn";
    showMainBtn.dataset["action"] = "show-main";
    showMainBtn.setAttribute("aria-label", "Show main window");
    showMainBtn.append(icon("desktop", 12), document.createTextNode("Main"));
    showMainBtn.addEventListener("click", () => void this.showMainWindow());

    actions.append(redockBtn, showMainBtn);

    const status = document.createElement("div");
    status.className = "tb-status";
    const conn = document.createElement("span");
    conn.className = "tb-conn";
    const connDot = document.createElement("span");
    const connLabelText: ConnectionLabel = this.registry.usingMockDataHub ? "Mock" : "Live";
    connDot.className = `dot ${connLabelText === "Live" ? "live" : "faint"}`;
    const connLabel = document.createElement("b");
    connLabel.className = "tb-conn__label";
    connLabel.textContent = connLabelText;
    conn.append(connDot, connLabel);

    this.notifButton = document.createElement("button");
    this.notifButton.type = "button";
    this.notifButton.className = "notif";
    this.notifButton.setAttribute("aria-label", "Notifications");
    this.notifCount = document.createElement("em");
    this.notifCount.hidden = true;
    this.notifButton.append(icon("bell", 12), this.notifCount);
    this.notifButton.addEventListener("click", () => this.openNotifications(this.notifButton));
    status.append(conn, this.notifButton);

    const winctl = document.createElement("div");
    winctl.className = "winctl";
    const minimize = this.control("minimize", "Minimize", () => void this.controller.minimize());
    this.maximizeButton = this.control("maximize", "Maximize", () => {
      void this.controller.toggleMaximize().then(() => this.refreshMaximized());
    });
    const close = this.control("close", "Close", () => void this.controller.close());
    close.classList.add("close");
    winctl.append(minimize, this.maximizeButton, close);

    titlebar.append(mark, this.cmdline, drag, actions, status, winctl);
    titlebar.addEventListener("mousedown", (ev) => this.onTitlebarMouseDown(ev));

    // --- Full-bleed panel stage ---
    this.stage = document.createElement("main");
    this.stage.className = "stage stage--detached";

    this.statusBar = new StatusBar({ onNotifications: (a) => this.openNotifications(a) });
    this.helpSheet = new HelpSheet(() => this.closeHelp());
    root.append(titlebar, this.stage, this.statusBar.el, this.helpSheet.el);

    this.commandBar = new CommandBar(root, {
      execute: (line, o) => this.executeInput(line, o),
      recentLines: () => this.recentLines,
    });

    this.unsubscribeLayout = this.layout.subscribe(() => this.renderPanel());
    this.unsubscribeLinkGroup = this.detachedClient.onLinkGroup((ev) => this.applyRemoteLinkGroup(ev));
    this.keyTarget.addEventListener("keydown", this.keyListener);
    window.addEventListener("resize", this.onResize);

    if (opts.initialPanel !== undefined) {
      this.mountPanelData(opts.initialPanel);
    } else {
      void this.loadInitialPanel();
    }

    this.tick();
    if (opts.clock !== false) this.startClock();
  }

  private control(glyph: "minimize" | "maximize" | "close", label: string, onClick: () => void): HTMLButtonElement {
    const b = document.createElement("button");
    b.type = "button";
    b.className = `winctl__btn winctl__btn--${glyph}`;
    b.setAttribute("aria-label", label);
    b.append(icon(glyph, 10));
    b.addEventListener("click", onClick);
    return b;
  }

  private onTitlebarMouseDown(ev: MouseEvent): void {
    if (ev.buttons !== 1) return;
    const target = ev.target instanceof Element ? ev.target : null;
    if (target !== null && target.closest(NO_DRAG) !== null) return;
    if (ev.detail === 2) {
      void this.controller.toggleMaximize().then(() => this.refreshMaximized());
    } else {
      void this.controller.startDragging();
    }
  }

  private async refreshMaximized(): Promise<boolean> {
    const max = await this.controller.isMaximized();
    if (max !== this.maximized) {
      this.maximized = max;
      this.maximizeButton.replaceChildren(icon(max ? "restore" : "maximize", 10));
      this.maximizeButton.setAttribute("aria-label", max ? "Restore" : "Maximize");
      this.maximizeButton.dataset["state"] = max ? "maximized" : "normal";
    }
    return max;
  }

  private async loadInitialPanel(): Promise<void> {
    try {
      const rec = await this.detachedClient.getDetachedWindow(this.windowId);
      if (this.destroyed) return;
      if (rec === null) {
        this.flash("Detached panel state not found.");
        return;
      }
      this.mountPanelData(rec.panel);
    } catch {
      if (!this.destroyed) {
        log.warn("failed to load detached window state", { windowId: this.windowId });
        this.flash("Could not load detached panel.");
      }
    }
  }

  /** Loads `data` as this window's single panel (clears any previous panel). */
  mountPanelData(data: DetachedPanelData): void {
    const live = !this.registry.usingMockDataHub;
    const spec = detachedDataToPanelSpec(data, { live });
    const prevIds = this.layout.panels.map((p) => p.id);
    const panel = this.layout.openPanel(spec);
    if (panel === undefined) return;
    for (const oldId of prevIds) {
      this.layout.closePanel(oldId);
    }
    if (data.figiOrigin === "verified" || (!live && data.figiOrigin === "mock")) {
      this.layout.markFigiOrigin(panel.id, data.figiOrigin);
    }
    if (typeof data.functionTab === "string" && data.functionTab !== "") {
      this.layout.setFunctionTab(panel.id, data.functionTab);
    }
    this.lastSyncedSignature = this.panelSignature(panel);
    this.lastGroupSignature = this.groupSignature(panel);
    this.renderPanel();
    if (live && panel.symbol !== undefined && panel.figiOrigin !== "verified") {
      this.resolveIdentityDetached(panel, {
        symbol: panel.symbol,
        ...(panel.exchange !== undefined ? { exchange: panel.exchange } : {}),
        ...(panel.assetClass !== undefined ? { assetClass: panel.assetClass } : {}),
      });
    }
  }

  private currentPanel(): PanelState | undefined {
    return this.layout.panels[0];
  }

  private panelSignature(p: PanelState): string {
    return JSON.stringify([
      p.commandCode,
      p.invokedCode,
      p.title,
      p.symbol ?? "",
      p.figi ?? "",
      p.figiOrigin ?? "",
      p.exchange ?? "",
      p.assetClass ?? "",
      p.modifier ?? "",
      p.group,
      p.functionTab ?? "",
    ]);
  }

  private groupSignature(p: PanelState): string {
    return `${p.group}|${p.symbol ?? ""}|${p.figi ?? ""}|${p.exchange ?? ""}|${p.assetClass ?? ""}`;
  }

  private renderPanel(): void {
    if (this.destroyed) return;
    const state = this.currentPanel();
    if (state === undefined) {
      this.panelView?.dispose();
      this.panelView = undefined;
      this.refreshStatus();
      return;
    }
    if (this.panelView === undefined || this.panelView.id !== state.id) {
      this.panelView?.dispose();
      const env: PanelEnv = {
        registry: this.registry,
        layout: this.layout,
        demo: false,
        detached: true,
        wallClock: () => this.wallClock(),
        clockText: () => clockTime(this.wallClock(), undefined),
        tabTitle: () => "Detached",
        openHelp: (id) => this.openHelp(id),
        execute: (line) => this.executeInput(line),
        resolveIdentity: (panelId, expectedSymbol, query) => {
          const p = this.layout.getPanel(panelId);
          if (p !== undefined && p.symbol === expectedSymbol) this.resolveIdentityDetached(p, query);
        },
        beginGesture: () => undefined,
        redockPanel: () => void this.redock(),
        showMainWindow: () => void this.showMainWindow(),
        quitApp: () => void this.quitApp(),
        buildWsBody: () => this.buildDetachedWsBody(),
      };
      this.panelView = new PanelView(state.id, env);
      this.stage.replaceChildren(this.panelView.element);
    }
    this.panelView.setMaximized(true);
    this.panelView.update(state);
    this.panelView.setVisible(true);
    this.syncDetachedStateToRust(state);
    this.refreshStatus();
  }

  private syncDetachedStateToRust(panel: PanelState): void {
    const sig = this.panelSignature(panel);
    if (sig !== this.lastSyncedSignature) {
      this.lastSyncedSignature = sig;
      if (this.detachedClient.supported) {
        void this.detachedClient.updateDetachedPanel(this.windowId, panelStateToDetachedData(panel)).catch(() => {
          log.warn("failed to persist detached panel update", { windowId: this.windowId });
        });
      }
    }
    const gSig = this.groupSignature(panel);
    if (gSig !== this.lastGroupSignature) {
      this.lastGroupSignature = gSig;
      if (!this.applyingRemoteGroup && panel.group !== "None" && panel.symbol !== undefined && this.detachedClient.supported) {
        void this.detachedClient
          .broadcastLinkGroup({
            sourceWindow: this.windowId,
            group: panel.group,
            symbol: panel.symbol,
            figi: panel.figi ?? null,
            exchange: panel.exchange ?? null,
            assetClass: panel.assetClass ?? null,
            figiOrigin: panel.figiOrigin ?? null,
          })
          .catch(() => {
            log.warn("link group broadcast failed", { windowId: this.windowId });
          });
      }
    }
  }

  private applyRemoteLinkGroup(ev: LinkGroupBroadcast): void {
    if (this.destroyed || ev.sourceWindow === this.windowId) return;
    const panel = this.currentPanel();
    if (panel === undefined || panel.group === "None" || panel.group !== ev.group) return;
    if (panel.symbol === ev.symbol && (panel.figi ?? null) === (ev.figi ?? null)) return;
    this.applyingRemoteGroup = true;
    try {
      const target: { symbol: string; figi?: string; exchange?: string; assetClass?: string; figiOrigin?: "mock" | "verified" } = {
        symbol: ev.symbol,
      };
      if (typeof ev.figi === "string" && ev.figi !== "") target.figi = ev.figi;
      if (typeof ev.exchange === "string" && ev.exchange !== "") target.exchange = ev.exchange;
      if (typeof ev.assetClass === "string" && ev.assetClass !== "") target.assetClass = ev.assetClass;
      if (ev.figiOrigin === "mock" || ev.figiOrigin === "verified") target.figiOrigin = ev.figiOrigin;
      this.layout.retargetSecurity(panel.id, target);
    } finally {
      this.applyingRemoteGroup = false;
    }
  }

  private buildDetachedWsBody(): { readonly el: HTMLElement; refresh(): void; destroy(): void } {
    const row = document.createElement("div");
    row.className = "ws-row";
    const showMain = Button({ label: "Show main window", variant: "primary", size: "sm", onClick: () => void this.showMainWindow() });
    const redock = Button({ label: "Re-dock", variant: "ghost", size: "sm", onClick: () => void this.redock() });
    const quit = Button({ label: "Quit Sentinel", variant: "ghost", size: "sm", onClick: () => void this.quitApp() });
    row.append(showMain.el, redock.el, quit.el);
    return {
      el: row,
      refresh: () => undefined,
      destroy: () => {
        showMain.destroy();
        redock.destroy();
        quit.destroy();
        row.remove();
      },
    };
  }

  /** Parses and executes a command line in this detached window (or opens a new detached window on Shift+Enter). */
  executeInput(line: string, opts: { target?: "current" | "new-tab" } = {}): string | undefined {
    const mock = this.registry.usingMockDataHub;
    const plan = planCommand(line, mock ? mockIdentityResolver : unresolvedIdentity);
    if (!plan.ok) return plan.error;
    const trimmed = line.trim();
    if (trimmed !== "") {
      this.recentLines = [trimmed, ...this.recentLines.filter((l) => l !== trimmed)].slice(0, 8);
    }
    const spec = plan.spec;
    const panelData: DetachedPanelData = {
      commandCode: spec.commandCode,
      invokedCode: spec.invokedCode ?? spec.commandCode,
      title: spec.title,
      symbol: spec.symbol ?? null,
      figi: spec.figi ?? null,
      figiOrigin: mock && spec.figi !== undefined ? "mock" : null,
      exchange: spec.exchange ?? null,
      assetClass: spec.assetClass ?? null,
      modifier: spec.modifier ?? null,
      group: this.currentPanel()?.group ?? "None",
      functionTab: null,
    };
    if (opts.target === "new-tab" && this.detachedClient.supported) {
      void this.detachedClient.detachPanel(panelData).catch(() => {
        this.flash("Could not open detached window.");
      });
      return undefined;
    }
    this.mountPanelData(panelData);
    if (this.detachedClient.supported) {
      const cur = this.currentPanel();
      if (cur !== undefined) {
        this.lastSyncedSignature = this.panelSignature(cur);
        void this.detachedClient.updateDetachedPanel(this.windowId, panelStateToDetachedData(cur)).catch(() => {
          log.warn("failed to update detached panel", { windowId: this.windowId });
        });
      }
    }
    return undefined;
  }

  private resolveIdentityDetached(panel: PanelState, query: IdentityQuery): void {
    const resolver = this.registry.resolveIdentity;
    const expectedSymbol = panel.symbol;
    if (resolver === undefined || expectedSymbol === undefined) return;
    const panelId = panel.id;
    const tracked: Promise<void> = new Promise<CanonicalIdentity | undefined>((resolve) => resolve(resolver(query)))
      .then(
        (identity) => {
          if (identity === undefined || this.destroyed) return;
          if (!isCanonicalIdentity(identity)) {
            log.warn("identity resolution returned an invalid identity; ignored", { panel: panelId });
            return;
          }
          this.layout.applyResolvedIdentity(panelId, expectedSymbol, identity);
        },
        () => {
          log.warn("identity resolution failed", { panel: panelId });
        },
      )
      .finally(() => {
        this.pendingResolutions.delete(tracked);
      });
    this.pendingResolutions.add(tracked);
  }

  async redock(): Promise<void> {
    if (!this.detachedClient.supported) return;
    try {
      await this.detachedClient.redockPanel(this.windowId);
    } catch {
      log.warn("redock failed", { windowId: this.windowId });
      this.flash("Could not re-dock panel.");
    }
  }

  async showMainWindow(): Promise<void> {
    if (!this.detachedClient.supported) return;
    try {
      await this.detachedClient.showMainWindow();
    } catch {
      log.warn("show main window failed", { windowId: this.windowId });
      this.flash("Could not open main window.");
    }
  }

  async quitApp(): Promise<void> {
    if (!this.detachedClient.supported) return;
    try {
      await this.detachedClient.quitApp();
    } catch {
      log.warn("quit app failed", { windowId: this.windowId });
    }
  }

  openPalette(o: { anchor?: HTMLElement; initial?: string; target?: "current" | "new-tab" } = {}): void {
    this.commandBar.open({
      anchor: o.anchor ?? this.cmdline,
      ...(o.initial !== undefined ? { initial: o.initial } : {}),
      ...(o.target !== undefined ? { target: o.target } : {}),
    });
  }

  get isHelpOpen(): boolean {
    return this.helpSheet.isOpen;
  }

  openHelp(panelId?: string): void {
    const panel = panelId !== undefined ? this.layout.getPanel(panelId) : this.currentPanel();
    this.helpSheet.open(panel?.commandCode, this.panelView?.help);
  }

  closeHelp(): void {
    this.helpSheet.close();
  }

  flash(text: string): void {
    this.message = { text, until: this.now() + STATUS_MESSAGE_MS };
    this.refreshStatus();
  }

  get statusMessage(): string | undefined {
    return this.message !== undefined && this.message.until > this.now() ? this.message.text : undefined;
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
    const list = recentLogs().filter(isIssue).slice(-NOTIFICATION_LIST).reverse();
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

  private refreshStatus(): void {
    const issues = recentLogs().filter(isIssue);
    const last = issues[issues.length - 1];
    this.statusBar.update({
      panels: this.layout.panels.length,
      layoutLabel: "Detached",
      live: !this.registry.usingMockDataHub,
      rate: this.throughput.ratePerSecond(),
      memMb: readHeapMb(),
      lastIssue: this.statusMessage ?? last?.message,
    });
    const unseen = issues.filter((r) => r.ts > this.notifSeenTs).length;
    this.notifCount.textContent = String(unseen);
    this.notifCount.hidden = unseen === 0;
  }

  private startClock(): void {
    const ms = 1000 - (Date.now() % 1000);
    this.tickAlign = setTimeout(() => {
      this.tickAlign = undefined;
      if (this.destroyed) return;
      this.tick();
      this.tickTimer = setInterval(() => this.tick(), 1000);
    }, ms);
  }

  tick(): void {
    if (this.destroyed) return;
    this.refreshStatus();
    this.panelView?.tick();
  }

  private onKeyDown(ev: KeyboardEvent): void {
    if (ev.defaultPrevented) return;
    const mod = ev.ctrlKey || ev.metaKey;
    const key = ev.key;
    const lower = key.length === 1 ? key.toLowerCase() : key;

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
    if (editable) return;

    if (mod && !ev.altKey && !ev.shiftKey && lower === "e") {
      if (this.panelView?.canExportCsv === true) {
        ev.preventDefault();
        this.panelView.runExport("csv");
      }
      return;
    }
    if (mod && !ev.altKey && !ev.shiftKey && lower === "q" && this.detachedClient.supported) {
      ev.preventDefault();
      void this.quitApp();
      return;
    }
  }

  /** Test seam: resolves once every in-flight identity resolution has settled. */
  async whenIdentityResolved(): Promise<void> {
    while (this.pendingResolutions.size > 0) {
      await Promise.allSettled([...this.pendingResolutions]);
    }
  }

  /** Test seam: current panel element if mounted. */
  get panelElement(): HTMLElement | undefined {
    return this.panelView?.element;
  }

  /** Test seam: current link group of the panel. */
  get group(): TickerGroup {
    return this.currentPanel()?.group ?? "None";
  }

  destroy(): void {
    if (this.destroyed) return;
    this.destroyed = true;
    if (this.tickAlign !== undefined) clearTimeout(this.tickAlign);
    if (this.tickTimer !== undefined) clearInterval(this.tickTimer);
    this.keyTarget.removeEventListener("keydown", this.keyListener);
    window.removeEventListener("resize", this.onResize);
    closeAllPopovers();
    this.unsubscribeLayout();
    this.unsubscribeLinkGroup();
    this.panelView?.dispose();
    this.panelView = undefined;
    this.commandBar.destroy();
    this.helpSheet.destroy();
    this.statusBar.destroy();
    this.throughput.dispose();
    this.root.classList.remove("shell", "shell--detached");
  }
}
