// Panel chrome + widget mount lifecycle (SPEC-0020 §4.6). Header, left to right:
// [drag] [CODE chip] [Title + suffix] ··· [security ▾] [link square] ··· [freshness] [Options] [max] [close]
// The WS system panel renders before any registry lookup and has no chip, selector, link or badge.
import { resolveCommand } from "../command-bar/catalog";
import { mockIdentityResolver, planCommand, unresolvedIdentity } from "../command-bar/dispatcher";
import type { Registry } from "../registry/bootstrap";
import type { IdentityQuery, WidgetMountContext } from "../registry/contracts";
import { getLogger } from "../telemetry/logger";
import { DemoBadge } from "../ui/DemoBadge";
import { EmptyState } from "../ui/EmptyState";
import { fmtDate } from "../ui/format";
import { icon } from "../ui/icons";
import { KeyValue, type KeyValueRow } from "../ui/KeyValue";
import { MARKET_PHASE_LABEL, marketPhase, sessionStateAt } from "../ui/market-phase";
import { Button } from "../ui/Button";
import { getHostServices } from "./host-services";
import {
  type ExportFormat,
  type ExportResult,
  type FunctionTab,
  type PanelHelp,
  type PanelHost,
  registerPanelHost,
  setPanelCsvExporter,
} from "../ui/panel-host";
import { openPopover, type PopoverHandle } from "../ui/popover";
import { Statement } from "../ui/Statement";
import { renderTags } from "../ui/Tag";
import { attachTooltip } from "../ui/Tooltip";
import {
  EPOCH_UTC,
  FRESHNESS_DESCRIPTION,
  type FreshnessMeta,
  createFreshnessBadge,
  isPlausibleTimestamp,
  msUntilNextThreshold,
  PENDING_SOURCE,
  pendingFreshness,
  updateFreshnessBadge,
} from "./FreshnessBadge";
import { RESIZE_HANDLES, type ResizeHandle } from "./interaction";
import type { DemoHeaderAction, LayoutManager, PanelState, TickerGroup } from "./layout";
import { openLinkGroupMenu } from "./LinkGroupMenu";
import { openPanelOptionsMenu } from "./PanelOptionsMenu";
import { SecuritySelector } from "./SecuritySelector";

const log = getLogger("panel");

export const WS_CODE = "WS";
export const MOUNT_FAILED_LEAD = "This function failed to load.";
/** The WS control panel renders compact (header 26 + one 30px row + borders), whatever its model height. */
export const WS_PANEL_HEIGHT_PX = 58;

interface Mounted {
  unmount(): void;
  setVisible(visible: boolean): void;
}

/** Everything a panel needs from its page and the shell. */
export interface PanelEnv {
  readonly registry: Registry;
  readonly layout: LayoutManager;
  readonly demo: boolean;
  wallClock(): number;
  /** The titlebar's market clock (hh:mm:ss in the selected zone) for the WS header. */
  clockText(): string;
  tabTitle(): string;
  openHelp(panelId: string): void;
  /** Live path: resolves identity after a selector re-target (no undo entry). */
  resolveIdentity(panelId: string, expectedSymbol: string, query: IdentityQuery): void;
  /** Starts a pointer gesture (header move or a resize handle). */
  beginGesture(panelId: string, kind: "move" | ResizeHandle, ev: MouseEvent): void;
  /** True when hosted inside a detached OS window (SPEC-0020 A8). */
  readonly detached?: boolean;
  /** Detaches this panel into its own native OS window (main Launchpad only). */
  detachPanel?(panelId: string, rect?: { x: number; y: number; w: number; h: number }): void;
  /** Re-docks this detached window's panel back into the main Launchpad. */
  redockPanel?(): void;
  /** Brings up or reopens the main Launchpad window. */
  showMainWindow?(): void;
  /** Quits Sentinel cleanly while keeping detached windows persisted. */
  quitApp?(): void;
  /** Shell-owned body of the WS launchpad control panel. */
  buildWsBody(): { readonly el: HTMLElement; refresh(): void; destroy(): void };
  /** Runs one command line in this window (C3 openFunction). Returns an error message on failure. */
  execute?(line: string): string | undefined;
}

/** C3: the command line a widget's openFunction(code, target) runs ("AAPL US DES", or just "HELP"). */
export function openFunctionLine(code: string, target?: { readonly symbolDisplay?: string; readonly modifier?: string }): string {
  const sym = target?.symbolDisplay?.trim() ?? "";
  const mod = target?.modifier?.trim() ?? "";
  return [sym, code.trim(), mod].filter((p) => p !== "").join(" ");
}

/** "45 s", "4 min", "3 h", "2 d" (floored), or "—" for an implausible timestamp. */
export function formatAge(updatedAtUtc: string, nowMs: number): string {
  if (!isPlausibleTimestamp(updatedAtUtc, nowMs)) return "—";
  const s = Math.max(0, Math.floor((nowMs - Date.parse(updatedAtUtc)) / 1000));
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min`;
  const hr = Math.floor(m / 60);
  if (hr < 48) return `${hr} h`;
  return `${Math.floor(hr / 24)} d`;
}

const isPending = (f: FreshnessMeta): boolean => f.sourceProvider === "pending" && f.updatedAtUtc === EPOCH_UTC;

function downloadResult(r: ExportResult): void {
  const blob = typeof r.data === "string" ? new Blob([r.data], { type: r.mime }) : r.data;
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = r.filename;
  a.hidden = true;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 0);
}

function btn(className: string, label: string): HTMLButtonElement {
  const b = document.createElement("button");
  b.type = "button";
  b.className = className;
  b.setAttribute("aria-label", label);
  return b;
}

export class PanelView {
  readonly element: HTMLElement;
  readonly isSystem: boolean;
  private readonly header: HTMLElement;
  private readonly chip: HTMLElement;
  /** v2: country and asset-class tags after the security selector (`NVDA | US | EQ`). */
  private readonly tagsEl: HTMLElement;
  private tagsKey = "";
  private readonly titleText: HTMLElement;
  private readonly suffixEl: HTMLElement;
  private readonly clockEl: HTMLElement;
  private readonly selector: SecuritySelector | undefined;
  private readonly linkBtn: HTMLButtonElement;
  private readonly badge: HTMLButtonElement;
  private readonly optBtn: HTMLButtonElement;
  private readonly maxBtn: HTMLButtonElement;
  private readonly closeBtn: HTMLButtonElement;
  private readonly busyEl: HTMLElement;
  private readonly ftabs: HTMLElement;
  readonly body: HTMLElement;
  private mounted: Mounted | undefined;
  private ws: { el: HTMLElement; refresh(): void; destroy(): void } | undefined;
  private mountedCode = "";
  private mountKey = "";
  private rectKey = "";
  private headerKey = "";
  private focused: boolean | undefined;
  private lastFreshness = "";
  /** The mounted widget has no data feed (`WidgetRegistration.dataFeed === false`): no badge. */
  private feedless = false;
  /** The mounted widget is end-of-day / filings (`freshnessMode === "eod"`): no pending badge. */
  private eod = false;
  private lastGroup: TickerGroup | undefined;
  private lastZ = -1;
  private lastLocked: boolean | undefined;
  private visible = true;
  private maximized = false;
  /** Bumped before every unmount; older mounts' callbacks and hosts are ignored. */
  private generation = 0;
  private freshnessTimer: ReturnType<typeof setTimeout> | undefined;
  private eitherScope = false;
  private unregisterHost: (() => void) | undefined;
  private exportHandler: ((format: ExportFormat) => Promise<ExportResult>) | undefined;
  private exportFormats: readonly ExportFormat[] = [];
  private settingsRenderer: ((container: HTMLElement) => () => void) | undefined;
  private refreshHandler: (() => Promise<void>) | undefined;
  private helpInfo: PanelHelp | undefined;
  private suffix: string | undefined;
  private busy = false;
  private demoBadge: { el: HTMLElement; destroy(): void } | undefined;
  private freshPop: PopoverHandle | undefined;
  /** Demo-only header action (§4.14): button, its tooltip and its "not available yet" popover. */
  private actionBtn: HTMLButtonElement | undefined;
  private actionKey = "";
  private actionTip: (() => void) | undefined;
  private actionPop: PopoverHandle | undefined;
  private freshBody: HTMLElement | undefined;
  private parts: { destroy(): void }[] = [];

  constructor(
    private readonly panelId: string,
    private readonly env: PanelEnv,
  ) {
    const state = env.layout.getPanel(panelId);
    this.isSystem = state?.commandCode === WS_CODE;
    const el = document.createElement("section");
    el.className = `panel${this.isSystem ? " panel--system" : ""}${env.detached === true ? " panel--detached" : ""}`;
    el.dataset["panelId"] = panelId;
    el.setAttribute("role", "group");

    const header = document.createElement("header");
    header.className = "panel__header";
    const drag = document.createElement("span");
    drag.className = "panel__drag";
    drag.append(icon("drag", 12));
    this.chip = document.createElement("span");
    this.chip.className = "panel__chip ui-tag ui-tag--f";
    this.tagsEl = document.createElement("span");
    this.tagsEl.className = "panel__tags ui-tags";
    this.tagsEl.hidden = true;
    const title = document.createElement("span");
    title.className = "panel__title";
    this.clockEl = document.createElement("span");
    this.clockEl.className = "panel__clock";
    this.titleText = document.createElement("span");
    this.titleText.className = "panel__title-text";
    this.suffixEl = document.createElement("span");
    this.suffixEl.className = "panel__suffix";
    title.append(this.clockEl, this.titleText, this.suffixEl);
    const sp = document.createElement("span");
    sp.className = "panel__sp";
    const gap = document.createElement("span");
    gap.className = "panel__gap";

    const cmd = state === undefined ? undefined : resolveCommand(state.commandCode);
    const hasSelector = !this.isSystem && cmd !== undefined && cmd.scope !== "global";
    this.eitherScope = cmd?.scope === "either";
    this.selector = hasSelector
      ? new SecuritySelector({
          commit: (text) => this.retarget(text),
        })
      : undefined;

    this.linkBtn = btn("panel__group panel__link", "Link group");
    this.linkBtn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      const cur = env.layout.getPanel(panelId);
      if (cur !== undefined) openLinkGroupMenu(this.linkBtn, cur.group, (g) => env.layout.setGroup(panelId, g));
    });

    this.badge = createFreshnessBadge(pendingFreshness());
    this.badge.addEventListener("click", (ev) => {
      ev.stopPropagation();
      this.toggleFreshnessPopover();
    });

    this.optBtn = btn("panel__opt", "Options");
    this.optBtn.append(icon("menu", 12), document.createTextNode("Options"));
    this.optBtn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      this.openOptions();
    });
    this.maxBtn = btn("panel__btn panel__max", "Maximize");
    this.maxBtn.append(icon("maximize", 10));
    this.maxBtn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      env.layout.toggleMaximize(panelId);
    });
    this.closeBtn = btn("panel__btn panel__close", "Close panel");
    this.closeBtn.append(icon("close", 10));
    this.closeBtn.addEventListener("click", (ev) => {
      ev.stopPropagation();
      env.layout.closePanel(panelId);
    });

    if (this.isSystem) {
      header.append(drag, title, sp, gap, this.optBtn, this.maxBtn, this.closeBtn);
    } else {
      header.append(drag, this.chip, title, sp);
      if (this.selector !== undefined) header.append(this.selector.el, this.tagsEl);
      header.append(this.linkBtn, gap, this.badge, this.optBtn, this.maxBtn, this.closeBtn);
    }
    header.addEventListener("mousedown", (ev) => {
      if (ev.button !== 0 || (ev.target as HTMLElement).closest("button, input") !== null) return;
      env.beginGesture(panelId, "move", ev);
    });
    header.addEventListener("dblclick", (ev) => {
      if ((ev.target as HTMLElement).closest("button, input") !== null) return;
      env.layout.toggleMaximize(panelId);
    });

    this.busyEl = document.createElement("div");
    this.busyEl.className = "panel__busy";
    this.busyEl.hidden = true;
    this.ftabs = document.createElement("div");
    this.ftabs.className = "panel__ftabs";
    this.ftabs.setAttribute("role", "tablist");
    this.ftabs.hidden = true;
    this.body = document.createElement("div");
    this.body.className = "panel__body";
    if (env.detached === true) {
      drag.hidden = true;
      this.maxBtn.hidden = true;
      this.closeBtn.hidden = true;
    }
    el.append(header, this.busyEl, this.ftabs, this.body);
    if (env.detached !== true) {
      for (const hdl of RESIZE_HANDLES) {
        const rz = document.createElement("div");
        rz.className = `panel__rz panel__rz--${hdl}`;
        rz.dataset["handle"] = hdl;
        rz.addEventListener("mousedown", (ev) => {
          if (ev.button !== 0) return;
          ev.stopPropagation();
          env.layout.focus(panelId);
          env.beginGesture(panelId, hdl, ev);
        });
        el.append(rz);
      }
    }
    el.addEventListener("mousedown", () => env.layout.focus(panelId));
    this.header = header;
    this.element = el;
  }

  get id(): string {
    return this.panelId;
  }

  get help(): PanelHelp | undefined {
    return this.helpInfo;
  }

  get canExportCsv(): boolean {
    return this.exportHandler !== undefined && this.exportFormats.includes("csv");
  }

  // --- reconcile ----------------------------------------------------------
  update(state: PanelState): void {
    const layout = this.env.layout;
    const isFocused = layout.focusedPanelId === state.id;
    if (isFocused !== this.focused) {
      this.focused = isFocused;
      this.element.classList.toggle("panel--focused", isFocused);
      if (isFocused) this.element.setAttribute("aria-current", "true");
      else this.element.removeAttribute("aria-current");
    }
    const { x, y, w, h } = state.rect;
    const rectKey = `${x},${y},${w},${h}`;
    if (rectKey !== this.rectKey && !this.maximized) {
      this.rectKey = rectKey;
      const s = this.element.style;
      s.setProperty("left", `${x}px`);
      s.setProperty("top", `${y}px`);
      s.setProperty("width", `${w}px`);
      s.setProperty("height", `${this.isSystem ? Math.min(h, WS_PANEL_HEIGHT_PX) : h}px`);
    }
    if (state.z !== this.lastZ) {
      this.lastZ = state.z;
      this.element.style.setProperty("z-index", String(state.z));
    }
    if (layout.locked !== this.lastLocked) {
      this.lastLocked = layout.locked;
      this.closeBtn.hidden = layout.locked;
      this.element.classList.toggle("panel--locked", layout.locked);
    }
    this.renderHeader(state);
    if (!this.isSystem) {
      if (state.group !== this.lastGroup) {
        this.lastGroup = state.group;
        this.linkBtn.dataset["group"] = state.group;
        this.linkBtn.className = `panel__group panel__link is-${state.group.toLowerCase()}`;
        this.linkBtn.setAttribute("aria-label", `Link group ${state.group}`);
      }
      // A widget without a data feed keeps its badge hidden and never arms the STALE timer.
      if (!this.feedless) this.renderFreshness(state.freshness);
    }
    const key = `${state.commandCode}|${state.invokedCode}|${state.figi ?? ""}|${state.symbol ?? ""}|${state.modifier ?? ""}|${state.group}|${state.identityStatus ?? ""}`;
    if (key !== this.mountKey) {
      this.mountKey = key;
      this.remount(state);
    }
  }

  private renderHeader(state: PanelState): void {
    const o = state.displayOverride;
    const tabTitle = this.env.tabTitle();
    // `Launchpad: <tab title>`, without doubling the prefix when the tab is already a launchpad.
    const wsTitle = tabTitle.startsWith("Launchpad: ") ? tabTitle : `Launchpad: ${tabTitle}`;
    // An `either` command opened without a security shows no empty selector (prototype 01/02).
    const selectorHidden = this.eitherScope && (state.symbol === undefined || state.symbol === "") && o?.sec === undefined;
    // With a visible selector the symbol is already shown there: the title is the function's
    // (registration, else catalog) title, not the dispatcher's `<SYMBOL> <CODE>` (prototype 04).
    const fnTitle = this.selector !== undefined && !selectorHidden;
    const baseTitle = fnTitle ? this.functionTitle(state) : state.title;
    const titleText = this.isSystem ? wsTitle : (o?.title ?? baseTitle);
    const suffix = o?.suffix ?? this.suffix ?? "";
    const chip = o?.chip ?? state.invokedCode;
    // The accessible name keeps the security the visible title no longer carries, so two DES
    // panels on different symbols stay distinguishable (`DES AAPL Security description`).
    const sec = fnTitle && o?.title === undefined ? (o?.sec?.text ?? state.symbol ?? "") : "";
    const label = this.isSystem ? titleText : [chip, sec, titleText].filter((s) => s !== "").join(" ");
    const key = `${titleText}|${suffix}|${chip}|${label}`;
    if (key !== this.headerKey) {
      this.headerKey = key;
      this.chip.textContent = chip;
      this.titleText.textContent = titleText;
      this.suffixEl.textContent = suffix === "" ? "" : ` ${suffix}`;
      this.suffixEl.hidden = suffix === "";
      this.element.setAttribute("aria-label", label);
    }
    if (this.isSystem) {
      this.clockEl.textContent = `${this.env.clockText()} `;
    } else {
      this.clockEl.hidden = true;
      this.syncHeaderAction(o?.action);
    }
    if (this.selector !== undefined) {
      this.selector.el.hidden = selectorHidden;
      this.selector.update({
        symbol: state.symbol,
        assetClass: state.assetClass,
        override: o?.sec,
        phaseLabel: MARKET_PHASE_LABEL[this.phase(state)],
      });
      const hasSec = !selectorHidden && ((state.symbol ?? "") !== "" || o?.sec !== undefined);
      const country = hasSec && o?.sec === undefined ? (state.exchange ?? "") : "";
      const cls = hasSec ? (o?.sec?.cls ?? state.assetClass ?? "") : "";
      const tagsKey = `${country}|${cls}`;
      if (tagsKey !== this.tagsKey) {
        this.tagsKey = tagsKey;
        renderTags(this.tagsEl, [
          { text: country, kind: "country" },
          { text: cls, kind: "asset" },
        ]);
      }
    }
  }

  /** The function's own title: the widget registration's, else the catalog's, else the panel's. */
  private functionTitle(state: PanelState): string {
    const reg = this.env.registry.findWidget(state.invokedCode, state.commandCode)?.title;
    if (reg !== undefined && reg !== "") return reg;
    return resolveCommand(state.commandCode)?.title ?? state.title;
  }

  /** Places, replaces or removes the demo header action between the freshness badge and Options. */
  private syncHeaderAction(a: DemoHeaderAction | undefined): void {
    const key = a === undefined ? "" : `${a.icon}|${a.code}|${a.label}|${a.title}`;
    if (key === this.actionKey) return;
    this.actionKey = key;
    this.actionPop?.close();
    this.actionTip?.();
    this.actionTip = undefined;
    this.actionBtn?.remove();
    this.actionBtn = undefined;
    if (a === undefined) return;
    const b = btn("panel__btn panel__action", a.label);
    b.append(icon(a.icon, 10));
    b.setAttribute("aria-haspopup", "dialog");
    b.setAttribute("aria-expanded", "false");
    b.addEventListener("click", (ev) => {
      ev.stopPropagation();
      if (this.actionPop !== undefined) this.actionPop.close();
      else this.openHeaderAction();
    });
    this.header.insertBefore(b, this.optBtn);
    this.actionTip = attachTooltip(b, a.label);
    this.actionBtn = b;
  }

  /** Opens the demo header action's popover; false when the panel has no header action. */
  openHeaderAction(): boolean {
    const b = this.actionBtn;
    const a = this.env.layout.getPanel(this.panelId)?.displayOverride?.action;
    if (b === undefined || a === undefined) return false;
    if (this.actionPop !== undefined) return true;
    const box = document.createElement("div");
    box.className = "action-pop";
    box.setAttribute("role", "dialog");
    box.setAttribute("aria-label", a.title);
    const head = document.createElement("div");
    head.className = "action-pop__head";
    const chip = document.createElement("span");
    chip.className = "panel__chip";
    chip.textContent = a.code;
    const title = document.createElement("span");
    title.className = "action-pop__title";
    title.textContent = a.title;
    head.append(chip, title);
    const body = document.createElement("div");
    body.className = "action-pop__body";
    const note = Statement({ lead: `${a.code} is not available yet.`, rest: "This function arrives with a later Spec.", size: "sm" });
    body.append(note.el);
    const foot = document.createElement("div");
    foot.className = "action-pop__foot";
    const close = Button({ label: "Close", variant: "ghost", size: "sm", onClick: () => this.actionPop?.close() });
    foot.append(close.el);
    box.append(head, body, foot);
    b.classList.add("is-open");
    b.setAttribute("aria-expanded", "true");
    this.actionPop = openPopover(b, box, {
      width: 316,
      align: "end",
      autoFocus: false,
      className: "action-pop-frame",
      onClose: () => {
        this.actionPop = undefined;
        note.destroy();
        close.destroy();
        b.classList.remove("is-open");
        b.setAttribute("aria-expanded", "false");
      },
    });
    // Below the header, never over its bottom hairline (prototype 02: header bottom + 1px).
    const headerBottom = this.header.getBoundingClientRect().bottom;
    const frame = this.actionPop.el;
    if (frame.getBoundingClientRect().top < headerBottom + 1) frame.style.setProperty("top", `${Math.round(headerBottom + 1)}px`);
    return true;
  }

  private phase(state: PanelState): ReturnType<typeof marketPhase> {
    // A bad persisted or resolved field never breaks the reconcile: the phase degrades to "unknown".
    let hours: ReturnType<typeof sessionStateAt>;
    try {
      hours = state.exchange === undefined ? undefined : sessionStateAt(state.exchange, this.env.wallClock());
    } catch {
      log.warn("market phase failed", { code: state.commandCode });
      return "unknown";
    }
    return marketPhase(
      {
        ...(state.symbol !== undefined ? { symbol: state.symbol } : {}),
        ...(state.assetClass !== undefined ? { assetClass: state.assetClass } : {}),
        ...(state.exchange !== undefined ? { exchange: state.exchange } : {}),
      },
      hours,
    );
  }

  /** A maximized panel fills the canvas host; restoring rewrites its px rect on the next update. */
  setMaximized(on: boolean): void {
    if (on === this.maximized) return;
    this.maximized = on;
    this.element.classList.toggle("panel--maximized", on);
    this.maxBtn.replaceChildren(icon(on ? "restore" : "maximize", 10));
    this.maxBtn.setAttribute("aria-label", on ? "Restore" : "Maximize");
    this.rectKey = "";
    if (on) {
      const s = this.element.style;
      s.setProperty("left", "0px");
      s.setProperty("top", "0px");
      s.setProperty("width", "100%");
      s.setProperty("height", "100%");
    }
  }

  /** One-second tick: market phase, WS clock and an open freshness popover. */
  tick(): void {
    const state = this.env.layout.getPanel(this.panelId);
    if (state === undefined) return;
    this.renderHeader(state);
    this.ws?.refresh();
    this.refreshFreshnessPopover();
  }

  // --- security selector ----------------------------------------------------
  private retarget(text: string): string | undefined {
    const state = this.env.layout.getPanel(this.panelId);
    if (state === undefined) return "Panel closed";
    const mock = this.env.registry.usingMockDataHub;
    const plan = planCommand(`${text} ${state.invokedCode}`, mock ? mockIdentityResolver : unresolvedIdentity);
    if (!plan.ok) return plan.error;
    if (plan.parsed.kind !== "security" || plan.spec.symbol === undefined) return "Type a security";
    const sp = plan.spec;
    const symbol = sp.symbol as string;
    const applied = this.env.layout.retargetSecurity(this.panelId, {
      symbol,
      ...(sp.figi !== undefined ? { figi: sp.figi, figiOrigin: "mock" as const } : {}),
      ...(sp.exchange !== undefined ? { exchange: sp.exchange } : {}),
      ...(sp.assetClass !== undefined ? { assetClass: sp.assetClass } : {}),
    });
    if (!applied) return "Page is locked";
    if (!mock) {
      const parsed = plan.parsed;
      this.env.resolveIdentity(this.panelId, symbol, {
        symbol: parsed.symbol,
        ...(parsed.exchange !== undefined ? { exchange: parsed.exchange } : {}),
        ...(parsed.assetClass !== undefined ? { assetClass: parsed.assetClass } : {}),
      });
    }
    return undefined;
  }

  // --- options ------------------------------------------------------------
  openOptions(focusId?: string): { close(): void; readonly el: HTMLElement } {
    this.optBtn.classList.add("is-open");
    const state = this.env.layout.getPanel(this.panelId);
    const detachFn = this.env.detachPanel;
    const handle = openPanelOptionsMenu(this.header, {
      exportFormats: this.exportHandler === undefined ? [] : this.exportFormats,
      hasSettings: this.settingsRenderer !== undefined,
      group: state?.group ?? "None",
      linkable: !this.isSystem,
      ...(this.env.detached === true ? { detached: true } : {}),
      ...(this.env.detached !== true && detachFn !== undefined && !this.env.layout.locked
        ? { onDetach: () => detachFn(this.panelId) }
        : {}),
      ...(this.env.redockPanel !== undefined ? { onRedock: () => this.env.redockPanel?.() } : {}),
      ...(this.env.showMainWindow !== undefined ? { onShowMain: () => this.env.showMainWindow?.() } : {}),
      ...(this.env.quitApp !== undefined ? { onQuit: () => this.env.quitApp?.() } : {}),
      onExport: (f) => this.runExport(f),
      onSettings: () => this.openSettings(),
      onLinkGroup: () => {
        const cur = this.env.layout.getPanel(this.panelId);
        if (cur !== undefined) openLinkGroupMenu(this.linkBtn, cur.group, (g) => this.env.layout.setGroup(this.panelId, g));
      },
      onHelp: () => this.env.openHelp(this.panelId),
      ...(focusId !== undefined ? { focusId } : {}),
    });
    const frame = handle.el;
    const obs = new MutationObserver(() => {
      if (!frame.isConnected) {
        this.optBtn.classList.remove("is-open");
        obs.disconnect();
      }
    });
    if (frame.parentElement !== null) obs.observe(frame.parentElement, { childList: true });
    return handle;
  }

  /** Ctrl+E and the Options menu. */
  runExport(format: ExportFormat): boolean {
    const handler = this.exportHandler;
    if (handler === undefined || !this.exportFormats.includes(format)) return false;
    const code = this.mountedCode;
    let p: Promise<ExportResult>;
    try {
      p = Promise.resolve(handler(format));
    } catch (e) {
      p = Promise.reject(e);
    }
    p.then(downloadResult).catch(() => log.warn("panel export failed", { code }));
    return true;
  }

  private openSettings(): void {
    const render = this.settingsRenderer;
    if (render === undefined) return;
    const box = document.createElement("div");
    box.className = "panel__settings";
    let dispose: (() => void) | undefined;
    try {
      dispose = render(box);
    } catch {
      log.error("panel settings threw", { code: this.mountedCode });
      return;
    }
    openPopover(this.optBtn, box, { width: 280, align: "end", onClose: () => dispose?.() });
  }

  // --- freshness popover (A1, P-27) ------------------------------------------
  private toggleFreshnessPopover(): void {
    if (this.freshPop !== undefined) {
      this.freshPop.close();
      return;
    }
    this.freshBody = document.createElement("div");
    this.freshBody.className = "fresh-pop";
    this.freshBody.setAttribute("role", "dialog");
    this.freshBody.setAttribute("aria-label", "Data freshness");
    this.fillFreshness();
    this.badge.setAttribute("aria-expanded", "true");
    this.freshPop = openPopover(this.badge, this.freshBody, {
      width: 240,
      autoFocus: false,
      onClose: () => {
        this.freshPop = undefined;
        this.freshBody = undefined;
        this.badge.setAttribute("aria-expanded", "false");
        if (this.badge.isConnected) this.badge.focus();
      },
    });
  }

  private refreshFreshnessPopover(): void {
    if (this.freshPop !== undefined) this.fillFreshness();
  }

  private fillFreshness(): void {
    const box = this.freshBody;
    const state = this.env.layout.getPanel(this.panelId);
    if (box === undefined || state === undefined) return;
    for (const p of this.parts) p.destroy();
    this.parts = [];
    const f = state.freshness;
    const now = this.env.wallClock();
    const head = document.createElement("div");
    head.className = "fresh-pop__head";
    const dot = document.createElement("span");
    dot.className = "freshness-badge__dot";
    dot.dataset["code"] = f.code;
    head.dataset["code"] = f.code;
    head.append(dot, document.createTextNode(isPending(f) ? "Waiting for data" : FRESHNESS_DESCRIPTION[f.code]));
    const dash = "—";
    const rows: KeyValueRow[] = [
      { key: "Source", value: f.sourceProvider === "pending" ? dash : f.sourceProvider },
      { key: "Updated", value: isPlausibleTimestamp(f.updatedAtUtc, now) ? fmtDate(f.updatedAtUtc, "datetime") : dash },
      { key: "Age", value: formatAge(f.updatedAtUtc, now) },
    ];
    if (state.symbol !== undefined) {
      const ph = this.phase(state);
      const hours = state.exchange === undefined ? undefined : sessionStateAt(state.exchange, now);
      const note = hours?.basis === "schedule" && ph !== "live" && ph !== "unknown" ? " · regular hours, holidays not checked" : "";
      rows.push({ key: "Market", value: `${MARKET_PHASE_LABEL[ph]}${note}` });
    }
    if (f.entitlementNote !== undefined) rows.push({ key: "Entitlement", value: f.entitlementNote });
    if (this.env.demo || this.demoBadge !== undefined) rows.push({ key: "Data", value: "Demo data" });
    const kv = KeyValue({ groups: [{ rows }], dense: true });
    this.parts.push(kv);
    box.replaceChildren(head, kv.el);
    if (this.refreshHandler !== undefined) {
      const foot = document.createElement("div");
      foot.className = "fresh-pop__foot";
      const b = Button({ label: "Refresh now", variant: "primary", size: "sm", disabled: this.busy, onClick: () => this.refreshNow() });
      this.parts.push(b);
      foot.append(b.el);
      box.append(foot);
    }
  }

  private refreshNow(): void {
    const handler = this.refreshHandler;
    if (handler === undefined || this.busy) return;
    this.freshPop?.close();
    const gen = this.generation;
    const code = this.mountedCode;
    this.setBusy(true);
    let p: Promise<void>;
    try {
      p = Promise.resolve(handler());
    } catch (e) {
      p = Promise.reject(e);
    }
    p.then(
      () => undefined,
      () => log.warn("panel refresh failed", { code }),
    ).finally(() => {
      if (gen === this.generation) this.setBusy(false);
    });
  }

  private setBusy(busy: boolean): void {
    this.busy = busy;
    this.busyEl.hidden = !busy;
    if (busy) this.body.dataset["busy"] = "true";
    else delete this.body.dataset["busy"];
  }

  // --- freshness timer (D5) ------------------------------------------------
  private armFreshnessTimer(): void {
    this.clearFreshnessTimer();
    const meta = this.env.layout.getPanel(this.panelId)?.freshness;
    const delay = meta === undefined ? undefined : msUntilNextThreshold(meta);
    if (delay === undefined) return;
    this.freshnessTimer = setTimeout(
      () => {
        this.freshnessTimer = undefined;
        const cur = this.env.layout.getPanel(this.panelId);
        if (cur !== undefined) this.env.layout.setFreshness(this.panelId, cur.freshness);
      },
      Math.min(delay, 2_000_000_000),
    );
  }

  private clearFreshnessTimer(): void {
    if (this.freshnessTimer !== undefined) {
      clearTimeout(this.freshnessTimer);
      this.freshnessTimer = undefined;
    }
  }

  // --- function tabs -------------------------------------------------------
  private renderFunctionTabs(tabs: readonly FunctionTab[], activeId: string, onSelect: (id: string) => void): void {
    this.ftabs.hidden = false;
    this.ftabs.replaceChildren(
      ...tabs.map((t) => {
        const b = document.createElement("button");
        b.type = "button";
        b.className = `panel__ftab${t.id === activeId ? " is-active" : ""}`;
        b.dataset["id"] = t.id;
        b.textContent = t.label;
        b.setAttribute("role", "tab");
        b.setAttribute("aria-selected", String(t.id === activeId));
        b.disabled = t.disabled === true;
        b.addEventListener("click", (ev) => {
          ev.stopPropagation();
          this.activateFunctionTab(t.id);
          onSelect(t.id);
        });
        return b;
      }),
    );
  }

  private activateFunctionTab(id: string): void {
    for (const b of this.ftabs.querySelectorAll<HTMLElement>(".panel__ftab")) {
      const on = b.dataset["id"] === id;
      b.classList.toggle("is-active", on);
      b.setAttribute("aria-selected", String(on));
    }
    this.env.layout.setFunctionTab(this.panelId, id);
  }

  // --- mount lifecycle ------------------------------------------------------
  private resetHostState(): void {
    this.unregisterHost?.();
    this.unregisterHost = undefined;
    this.exportHandler = undefined;
    this.exportFormats = [];
    setPanelCsvExporter(this.panelId, undefined);
    this.settingsRenderer = undefined;
    this.refreshHandler = undefined;
    this.helpInfo = undefined;
    this.suffix = undefined;
    this.headerKey = "";
    this.ftabs.hidden = true;
    this.ftabs.replaceChildren();
    this.demoBadge?.destroy();
    this.demoBadge = undefined;
    this.setBusy(false);
  }

  /**
   * D5 provenance: invalidates the outgoing mount BEFORE its `unmount()` runs, so a callback fired
   * from inside `unmount()` (or later) can never stamp the old identity onto the new mount.
   */
  private unmountCurrent(): void {
    this.generation += 1;
    this.resetHostState();
    this.ws?.destroy();
    this.ws = undefined;
    const old = this.mounted;
    this.mounted = undefined;
    if (old === undefined) return;
    try {
      old.unmount();
    } catch {
      // A faulty widget must not abort the remount; the error text is never logged (S5).
      log.error("widget unmount threw", { panel: this.panelId, code: this.mountedCode });
    }
  }

  private makeHost(state: PanelState, live: () => boolean): PanelHost {
    return {
      panelId: state.id,
      initialFunctionTab: state.functionTab,
      setFunctionTabs: (tabs, activeId, onSelect) => {
        if (live()) this.renderFunctionTabs(tabs, activeId, onSelect);
      },
      setActiveFunctionTab: (id) => {
        if (live()) this.activateFunctionTab(id);
      },
      clearFunctionTabs: () => {
        if (!live()) return;
        this.ftabs.hidden = true;
        this.ftabs.replaceChildren();
      },
      setExportHandler: (handler, formats) => {
        if (!live()) return;
        this.exportHandler = handler;
        this.exportFormats = handler === undefined ? [] : [...(formats ?? ["csv"])];
        setPanelCsvExporter(this.panelId, handler !== undefined && this.exportFormats.includes("csv") ? () => handler("csv") : undefined);
      },
      setSettingsRenderer: (render) => {
        if (live()) this.settingsRenderer = render;
      },
      setHelp: (help) => {
        if (live()) this.helpInfo = help;
      },
      setTitleSuffix: (text) => {
        if (!live()) return;
        this.suffix = text;
        this.headerKey = "";
        const cur = this.env.layout.getPanel(this.panelId);
        if (cur !== undefined) this.renderHeader(cur);
      },
      setDemoData: (on) => {
        if (!live()) return;
        if (on && this.demoBadge === undefined) {
          this.demoBadge = DemoBadge();
          this.body.append(this.demoBadge.el);
        } else if (!on) {
          this.demoBadge?.destroy();
          this.demoBadge = undefined;
        }
      },
      setBusy: (b) => {
        if (live()) this.setBusy(b);
      },
      setRefreshHandler: (handler) => {
        if (!live()) return;
        this.refreshHandler = handler;
        this.refreshFreshnessPopover();
      },
    };
  }

  private remount(state: PanelState): void {
    this.unmountCurrent();
    this.body.replaceChildren();
    this.generation += 1; // the new mount's own generation
    const gen = this.generation;
    const live = (): boolean => gen === this.generation;
    this.mountedCode = state.commandCode;
    if (this.isSystem) {
      this.ws = this.env.buildWsBody();
      this.body.append(this.ws.el);
      return;
    }
    this.unregisterHost = registerPanelHost(this.body, this.makeHost(state, live));
    const ctx: WidgetMountContext = {
      panelId: state.id,
      commandCode: state.commandCode,
      invokedCode: state.invokedCode,
      tickerGroup: state.group,
      dataHub: this.env.registry.dataHub,
      onFreshnessChange: (meta: FreshnessMeta) => {
        if (live()) this.env.layout.setFreshness(state.id, meta);
      },
      onNavigateSymbol: (figi, symbolDisplay) => {
        // S4/D2: a FIGI from a mock-path widget is stamped "mock" so a live restore drops it.
        if (live()) this.env.layout.setSymbol(state.id, figi, symbolDisplay, this.env.registry.usingMockDataHub ? "mock" : undefined);
      },
    };
    const execute = this.env.execute;
    if (execute !== undefined) {
      ctx.openFunction = (code, target) => {
        if (live()) execute(openFunctionLine(code, target));
      };
    }
    if (state.figi !== undefined) ctx.canonicalFigi = state.figi;
    if (state.symbol !== undefined) ctx.symbolDisplay = state.symbol;
    if (state.symbol !== undefined && state.figi === undefined) {
      // A typed symbol without a FIGI: still resolving on a live host, or not found (no listing).
      ctx.identityStatus = state.identityStatus ?? (this.env.registry.resolveIdentity !== undefined && !this.env.registry.usingMockDataHub ? "resolving" : "unresolved");
    }
    if (state.modifier !== undefined) ctx.modifier = state.modifier;
    // C5: the live identity resolver (set only on a real DataHub), so a widget can resolve what the
    // user types into it (QM's add field). Read-only: it never changes the layout.
    const resolver = this.env.registry.resolveIdentity;
    if (resolver !== undefined && !this.env.registry.usingMockDataHub) ctx.resolveIdentity = resolver;
    // C4 (batch I): the host-owned user state on a live host (never in demo or on the mock path).
    const userState = this.env.demo || this.env.registry.usingMockDataHub ? undefined : getHostServices()?.userState?.();
    if (userState !== undefined) ctx.userState = userState;
    const widget = this.env.registry.findWidget(state.invokedCode, state.commandCode);
    const eod = widget?.freshnessMode === "eod";
    if (eod !== this.eod) {
      this.eod = eod;
      this.lastFreshness = "";
      const cur = this.env.layout.getPanel(this.panelId);
      if (cur !== undefined && !this.feedless) this.renderFreshness(cur.freshness);
    }
    this.setFeedless(widget?.dataFeed === false);
    if (widget === undefined) {
      this.mounted = this.env.demo
        ? mountDemoPlaceholder(this.body, state, ctx, this.makeHost(state, live))
        : mountPlaceholder(this.body, state, ctx, this.env.registry.usingMockDataHub);
      return;
    }
    try {
      this.mounted = widget.mount(this.body, ctx);
    } catch {
      log.error("widget mount threw", { panel: this.panelId, code: state.commandCode });
      this.showMountFailure(state);
    }
  }

  /** Hides the freshness badge (and stops its timer) for a widget without a data feed. */
  private setFeedless(feedless: boolean): void {
    if (feedless === this.feedless) return;
    this.feedless = feedless;
    this.badge.hidden = feedless;
    this.lastFreshness = "";
    if (feedless) {
      this.freshPop?.close();
      this.clearFreshnessTimer();
    } else {
      const cur = this.env.layout.getPanel(this.panelId);
      if (cur !== undefined) this.renderFreshness(cur.freshness);
    }
  }

  private renderFreshness(f: FreshnessMeta): void {
    const fKey = `${f.code}|${f.sourceProvider}|${f.updatedAtUtc}|${f.entitlementNote ?? ""}`;
    if (fKey !== this.lastFreshness) {
      this.lastFreshness = fKey;
      updateFreshnessBadge(this.badge, f);
      // D5: an end-of-day / filings panel never shows the pending STALE placeholder; its
      // badge appears once the widget reports one (`*`).
      this.badge.hidden = this.eod && f.sourceProvider === PENDING_SOURCE;
      this.armFreshnessTimer();
      this.refreshFreshnessPopover();
    } else if (this.freshnessTimer === undefined) {
      this.armFreshnessTimer();
    }
  }

  private showMountFailure(state: PanelState): void {
    this.env.layout.setFreshness(this.panelId, pendingFreshness());
    const empty = EmptyState({
      lead: MOUNT_FAILED_LEAD,
      rest: "Close the panel or try again.",
      actions: [
        {
          label: "Retry",
          onClick: () => {
            this.mountKey = "";
            const cur = this.env.layout.getPanel(this.panelId);
            if (cur !== undefined) this.update(cur);
          },
        },
      ],
    });
    empty.el.classList.add("panel__failed");
    this.body.replaceChildren(empty.el);
    void state;
  }

  setVisible(visible: boolean): void {
    if (visible === this.visible) return;
    this.visible = visible;
    this.element.hidden = !visible;
    if (!visible) this.freshPop?.close();
    try {
      this.mounted?.setVisible(visible);
    } catch {
      log.error("widget setVisible threw", { panel: this.panelId, code: this.mountedCode });
    }
  }

  dispose(): void {
    this.clearFreshnessTimer();
    this.freshPop?.close();
    this.actionPop?.close();
    this.actionTip?.();
    for (const p of this.parts) p.destroy();
    this.selector?.destroy();
    this.unmountCurrent(); // callbacks during or after unmount() become no-ops
    this.element.remove();
  }
}

function placeholderRows(state: PanelState): KeyValueRow[] {
  const rows: [string, string][] = [
    ["Command", state.commandCode],
    ["Invoked", state.invokedCode],
    ["Symbol", state.symbol ?? "-"],
    // A symbol without a FIGI awaits verified identity resolution (never a synthetic FIGI live).
    ["FIGI", state.figi ?? (state.symbol !== undefined ? "unresolved" : "n/a")],
    ["Exchange", state.exchange ?? "-"],
    ["Asset class", state.assetClass ?? "-"],
    ["Modifier", state.modifier ?? "-"],
    ["Group", state.group],
  ];
  return rows.map(([key, value]) => ({ key, value }));
}

/** Subscribes the placeholder's freshness topic (S4/D2: a live DataHub only for a resolved FIGI). */
function subscribePlaceholder(state: PanelState, ctx: WidgetMountContext, simulate: boolean): () => void {
  let unsub: (() => Promise<void>) | undefined;
  let disposed = false;
  const topic =
    state.figi !== undefined ? `market:quote:${state.figi}` : simulate ? `macro:pit:${state.commandCode.replace(/[^A-Za-z0-9_]/g, "_")}` : undefined;
  if (topic !== undefined) {
    void ctx.dataHub
      .subscribeTopic(topic, (_buf, meta) => ctx.onFreshnessChange(meta))
      .then((u) => {
        if (disposed) void u();
        else unsub = u;
      })
      .catch(() => undefined);
  }
  return () => {
    disposed = true;
    if (unsub !== undefined) void unsub();
  };
}

function mountPlaceholder(container: HTMLElement, state: PanelState, ctx: WidgetMountContext, simulate: boolean): Mounted {
  const wrap = document.createElement("div");
  wrap.className = "panel__placeholder";
  const kv = KeyValue({ groups: [{ rows: placeholderRows(state) }], dense: true, className: "placeholder" });
  const st = Statement({ lead: `${state.invokedCode} is not available yet.`, rest: "Its widget arrives with a later Spec.", size: "sm" });
  st.el.classList.add("placeholder__note");
  wrap.append(st.el, kv.el);
  container.append(wrap);
  const stop = subscribePlaceholder(state, ctx, simulate);
  return {
    unmount() {
      stop();
      kv.destroy();
      st.destroy();
    },
    setVisible(visible) {
      container.hidden = !visible;
    },
  };
}

/** Demo-only body for unregistered functions (§4.14): code chip, title, Demo data. */
function mountDemoPlaceholder(container: HTMLElement, state: PanelState, ctx: WidgetMountContext, host: PanelHost): Mounted {
  const wrap = document.createElement("div");
  wrap.className = "panel__placeholder panel__placeholder--demo";
  const chip = document.createElement("span");
  chip.className = "ui-chip ui-chip--code";
  chip.textContent = state.displayOverride?.chip ?? state.invokedCode;
  const title = document.createElement("span");
  title.className = "panel__placeholder-title";
  title.textContent = state.displayOverride?.title ?? state.title;
  const row = document.createElement("div");
  row.className = "panel__placeholder-head";
  row.append(chip, title);
  wrap.append(row);
  container.append(wrap);
  host.setDemoData(true);
  host.setExportHandler(
    (format) =>
      Promise.resolve({
        filename: `${state.invokedCode.toLowerCase()}-demo.${format}`,
        mime: format === "csv" ? "text/csv" : "image/png",
        data: format === "csv" ? "field,value\ncode," + state.invokedCode + "\n" : new Blob([], { type: "image/png" }),
      }),
    ["csv", "png"],
  );
  host.setSettingsRenderer((box) => {
    const st = Statement({ lead: "Demo settings.", rest: "Functions register their own settings.", size: "sm" });
    box.append(st.el);
    return () => st.destroy();
  });
  // Demo freshness is set by the demo workspace (layout.setFreshness); nothing subscribes here.
  void ctx;
  return {
    unmount() {
      /* nothing to release */
    },
    setVisible(visible) {
      container.hidden = !visible;
    },
  };
}
