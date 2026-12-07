// Application shell: top bar (pinned pills, presets), tiling workspace,
// Universal Command Bar overlay, HELP modal and the global keyboard map
// (apps/desktop/AGENTS.md section 5).
import { CommandBar } from "../command-bar/CommandBar";
import { mockIdentityResolver, planCommand, unresolvedIdentity } from "../command-bar/dispatcher";
import { resolveCommand } from "../command-bar/catalog";
import type { ParsedCommand } from "../command-bar/parser";
import type { Registry } from "../registry/bootstrap";
import type { CanonicalIdentity, IdentityQuery } from "../registry/contracts";
import { getLogger } from "../telemetry/logger";
import { type Direction, LayoutManager, PRESETS, type PanelState, type PresetId } from "./layout";
import { PanelView } from "./PanelView";

const log = getLogger("shell");

export const DOUBLE_ESC_MS = 350;
export const PAGE_FULL_MESSAGE = "Page full (12 panels). Add a page or close a panel.";
export const TOPBAR_SCALE_STEPS: readonly number[] = [0.85, 1, 1.15, 1.3, 1.5];

export interface PinnedPill {
  label: string;
  line: string;
}

export const DEFAULT_PILLS: readonly PinnedPill[] = [
  { label: "QM", line: "QM" },
  { label: "MOST", line: "MOST" },
  { label: "WEI", line: "WEI" },
  { label: "N", line: "N" },
  { label: "ECAL", line: "ECAL" },
  { label: "NASK", line: "NASK" },
];

export interface ShellOptions {
  registry: Registry;
  preset?: PresetId;
  /** Monotonic clock in ms; injectable for deterministic double-Esc tests. */
  now?: () => number;
  /** Event target receiving global shortcuts. Defaults to `document`. */
  keyTarget?: Document | HTMLElement;
}

function isEditable(t: EventTarget | null): boolean {
  if (!(t instanceof HTMLElement)) {
    return false;
  }
  return t.tagName === "INPUT" || t.tagName === "TEXTAREA" || t.tagName === "SELECT" || t.isContentEditable;
}

/** Runtime shape check of an identity returned across the ipc boundary. */
function isCanonicalIdentity(v: unknown): v is CanonicalIdentity {
  if (typeof v !== "object" || v === null) {
    return false;
  }
  const o = v as Record<string, unknown>;
  const optionalString = (x: unknown): boolean => x === undefined || typeof x === "string";
  return (
    typeof o["figi"] === "string" &&
    typeof o["symbolDisplay"] === "string" &&
    optionalString(o["exchange"]) &&
    optionalString(o["assetClass"])
  );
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

export class Shell {
  readonly layout: LayoutManager;
  readonly commandBar: CommandBar;
  readonly workspace: HTMLElement;
  readonly topbar: HTMLElement;
  private readonly registry: Registry;
  private readonly now: () => number;
  private readonly keyTarget: Document | HTMLElement;
  private readonly views = new Map<string, PanelView>();
  private readonly presetButtons = new Map<PresetId, HTMLButtonElement>();
  private readonly helpEl: HTMLElement;
  private readonly status: HTMLElement;
  private lastEscAt = Number.NEGATIVE_INFINITY;
  private scaleIndex = 1;
  private unsubscribe: (() => void) | undefined;
  /** In-flight live identity resolutions (each removes itself once settled). */
  private readonly pendingResolutions = new Set<Promise<void>>();
  private readonly keyListener = (ev: Event): void => this.onKeyDown(ev as KeyboardEvent);

  constructor(root: HTMLElement, opts: ShellOptions) {
    this.registry = opts.registry;
    this.now = opts.now ?? (() => performance.now());
    this.keyTarget = opts.keyTarget ?? document;
    this.layout = new LayoutManager({ preset: opts.preset ?? "32:9" });

    root.classList.add("shell");
    this.topbar = this.buildTopbar();
    this.workspace = document.createElement("main");
    this.workspace.className = "workspace";
    this.status = document.createElement("div");
    this.status.className = "statusbar mono";
    this.status.setAttribute("role", "status");
    this.helpEl = document.createElement("div");
    this.helpEl.className = "help-modal";
    this.helpEl.hidden = true;
    this.helpEl.setAttribute("role", "dialog");
    this.helpEl.setAttribute("aria-label", "Help");
    root.append(this.topbar, this.workspace, this.status, this.helpEl);

    this.commandBar = new CommandBar(root, { execute: (line) => this.executeInput(line) });
    this.unsubscribe = this.layout.subscribe(() => this.render());
    this.keyTarget.addEventListener("keydown", this.keyListener);
    this.render();
  }

  destroy(): void {
    this.keyTarget.removeEventListener("keydown", this.keyListener);
    this.unsubscribe?.();
    this.unsubscribe = undefined;
    for (const v of this.views.values()) {
      v.dispose();
    }
    this.views.clear();
  }

  // --- commands -----------------------------------------------------------
  /** Parses and executes one command-bar line. Returns an error message on failure. */
  executeInput(line: string): string | undefined {
    // S4/D2: synthetic FIGIs exist only on the mock path; a live DataHub gets a FIGI only
    // from verified identity resolution (none is frozen in the A2 contracts yet).
    const plan = planCommand(line, this.registry.usingMockDataHub ? mockIdentityResolver : unresolvedIdentity);
    if (!plan.ok) {
      this.setStatus(plan.error);
      return plan.error;
    }
    const panel = this.layout.openPanel(plan.spec);
    if (panel === undefined) {
      const msg = PAGE_FULL_MESSAGE;
      this.setStatus(msg);
      return msg;
    }
    if (this.registry.usingMockDataHub && panel.figi !== undefined) {
      this.layout.markFigiOrigin(panel.id, "mock");
    }
    // Dot-command names are user text (S5): log the kind only.
    log.info("panel opened", { kind: plan.parsed.kind, panel: panel.id });
    if (!this.registry.usingMockDataHub && plan.parsed.kind === "security") {
      this.resolveIdentityDetached(panel, plan.parsed);
    }
    return undefined;
  }

  /**
   * Live path (D1): the panel opened unresolved (its only undo entry). A detached
   * resolution then applies the canonical identity without an undo entry. Rejections and
   * `undefined` results change nothing; the symbol and command text are never logged (S5).
   */
  private resolveIdentityDetached(panel: PanelState, parsed: Extract<ParsedCommand, { kind: "security" }>): void {
    const resolver = this.registry.resolveIdentity;
    const expectedSymbol = panel.symbol;
    if (resolver === undefined || expectedSymbol === undefined) {
      return;
    }
    const panelId = panel.id;
    const query: IdentityQuery = {
      symbol: parsed.symbol,
      ...(parsed.exchange !== undefined ? { exchange: parsed.exchange } : {}),
      ...(parsed.assetClass !== undefined ? { assetClass: parsed.assetClass } : {}),
    };
    const tracked: Promise<void> = new Promise<CanonicalIdentity | undefined>((resolve) => resolve(resolver(query)))
      .then(
        (identity) => {
          if (identity === undefined) {
            return;
          }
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

  /** Test seam: resolves once every in-flight identity resolution has settled. */
  async whenIdentityResolved(): Promise<void> {
    while (this.pendingResolutions.size > 0) {
      await Promise.allSettled([...this.pendingResolutions]);
    }
  }

  setPreset(id: PresetId): void {
    this.layout.setPreset(id);
  }

  private setStatus(text: string): void {
    this.status.textContent = text;
  }

  // --- top bar ------------------------------------------------------------
  private buildTopbar(): HTMLElement {
    const bar = document.createElement("header");
    bar.className = "topbar";
    bar.style.setProperty("--topbar-scale", String(TOPBAR_SCALE_STEPS[this.scaleIndex]));

    const brand = document.createElement("span");
    brand.className = "topbar__brand mono";
    brand.textContent = "SENTINEL";

    const open = document.createElement("button");
    open.type = "button";
    open.className = "topbar__open mono";
    open.textContent = "Ctrl+K";
    open.setAttribute("aria-label", "Open command bar");
    open.addEventListener("click", () => this.commandBar.open());

    const pills = document.createElement("div");
    pills.className = "pills";
    pills.setAttribute("aria-label", "Pinned commands");
    for (const pill of DEFAULT_PILLS) {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "pill mono";
      b.textContent = pill.label;
      b.dataset["line"] = pill.line;
      b.addEventListener("click", () => {
        this.executeInput(pill.line);
      });
      pills.append(b);
    }

    const presets = document.createElement("div");
    presets.className = "presets";
    for (const preset of Object.values(PRESETS)) {
      const b = document.createElement("button");
      b.type = "button";
      b.className = "preset mono";
      b.textContent = preset.id;
      b.dataset["preset"] = preset.id;
      b.addEventListener("click", () => this.setPreset(preset.id));
      this.presetButtons.set(preset.id, b);
      presets.append(b);
    }
    bar.append(brand, open, pills, presets);
    return bar;
  }

  /** Ctrl+Alt+Up/Down: top bar scale step. */
  stepTopbarScale(delta: 1 | -1): number {
    this.scaleIndex = Math.min(TOPBAR_SCALE_STEPS.length - 1, Math.max(0, this.scaleIndex + delta));
    const scale = TOPBAR_SCALE_STEPS[this.scaleIndex] as number;
    this.topbar.style.setProperty("--topbar-scale", String(scale));
    return scale;
  }

  get topbarScale(): number {
    return TOPBAR_SCALE_STEPS[this.scaleIndex] as number;
  }

  // --- help ---------------------------------------------------------------
  get isHelpOpen(): boolean {
    return !this.helpEl.hidden;
  }

  openHelp(): void {
    const panel = this.layout.focusedPanel;
    const cmd = panel === undefined ? undefined : resolveCommand(panel.commandCode);
    const frag = document.createDocumentFragment();
    const h = document.createElement("h2");
    h.className = "help-modal__title mono";
    h.textContent = cmd === undefined ? "HELP" : `HELP ${cmd.code}`;
    const p = document.createElement("p");
    p.textContent =
      cmd === undefined
        ? "Open the command bar with Ctrl+K, ` or the section sign key."
        : `${cmd.title} (${cmd.domain}). Asset classes: ${cmd.assetClasses.length > 0 ? cmd.assetClasses.join(", ") : "n/a"}.`;
    const ul = document.createElement("ul");
    ul.className = "mono";
    for (const line of [
      "Ctrl+K / ` / section sign: command bar",
      "Tab, Shift+Tab: complete / cycle panel focus",
      "Esc twice (350 ms): close panel",
      "Shift+Arrows: move, Ctrl+Shift+Arrows: snap",
      "Alt+Arrows: resize, Alt+Shift+Arrows: expand",
      "Ctrl+Z: undo layout change, Ctrl+Shift+Z: redo",
      "Ctrl+Alt+Up/Down: top bar scale",
    ]) {
      const li = document.createElement("li");
      li.textContent = line;
      ul.append(li);
    }
    frag.append(h, p, ul);
    this.helpEl.replaceChildren(frag);
    this.helpEl.hidden = false;
  }

  closeHelp(): void {
    this.helpEl.hidden = true;
  }

  // --- keyboard -----------------------------------------------------------
  private onKeyDown(ev: KeyboardEvent): void {
    const mod = ev.ctrlKey || ev.metaKey;
    const key = ev.key;

    // Auto-repeat keydowns must never count as a second tap (double-Esc).
    if (key === "Escape" && ev.repeat) {
      return;
    }

    if (this.isHelpOpen) {
      if (key === "Escape" || key === "F1") {
        ev.preventDefault();
        this.closeHelp();
      }
      return;
    }

    if (this.commandBar.isOpen) {
      if (mod && !ev.altKey && key.toLowerCase() === "k") {
        ev.preventDefault();
        this.commandBar.close();
        return;
      }
      if (!mod && !ev.altKey && this.commandBar.handleKey(ev)) {
        ev.preventDefault();
        this.lastEscAt = Number.NEGATIVE_INFINITY;
      }
      return;
    }

    const editable = isEditable(ev.target);

    if (mod && !ev.altKey && key.toLowerCase() === "k") {
      ev.preventDefault();
      this.commandBar.open();
      return;
    }
    if (!mod && !ev.altKey && !editable && (key === "`" || key === "§" || ev.code === "Backquote")) {
      ev.preventDefault();
      this.commandBar.open();
      return;
    }
    if (key === "F1") {
      ev.preventDefault();
      this.openHelp();
      return;
    }
    if (editable) {
      return;
    }

    if (key === "Escape") {
      const t = this.now();
      if (t - this.lastEscAt <= DOUBLE_ESC_MS) {
        this.lastEscAt = Number.NEGATIVE_INFINITY;
        this.layout.closeFocused();
      } else {
        this.lastEscAt = t;
      }
      return;
    }
    if (key === "Tab") {
      ev.preventDefault();
      this.layout.cycleFocus(ev.shiftKey ? -1 : 1);
      return;
    }
    if (mod && !ev.altKey && !ev.shiftKey && key.toLowerCase() === "z") {
      ev.preventDefault();
      this.layout.undo();
      return;
    }
    if (mod && !ev.altKey && ev.shiftKey && key.toLowerCase() === "z") {
      ev.preventDefault();
      this.layout.redo();
      return;
    }
    const dir = arrowDirection(key);
    if (dir === undefined) {
      return;
    }
    if (mod && ev.altKey) {
      if (dir === "up" || dir === "down") {
        ev.preventDefault();
        this.stepTopbarScale(dir === "up" ? 1 : -1);
      }
      return;
    }
    const id = this.layout.focusedPanelId;
    if (id === undefined) {
      return;
    }
    if (ev.altKey && !mod) {
      ev.preventDefault();
      this.layout.resizePanel(id, dir, ev.shiftKey);
    } else if (ev.shiftKey && !ev.altKey) {
      ev.preventDefault();
      this.layout.movePanel(id, dir, mod);
    }
  }

  // --- rendering ----------------------------------------------------------
  /** Reconciles the DOM with layout state (keyed; only changed fields are written). */
  render(): void {
    const { cols, rows } = this.layout.preset;
    this.workspace.style.gridTemplateColumns = `repeat(${cols}, minmax(0, 1fr))`;
    this.workspace.style.gridTemplateRows = `repeat(${rows}, minmax(0, 1fr))`;
    this.workspace.dataset["preset"] = this.layout.preset.id;
    for (const [id, b] of this.presetButtons) {
      b.setAttribute("aria-pressed", id === this.layout.preset.id ? "true" : "false");
    }
    const live = new Set<string>();
    for (const state of this.layout.panels) {
      live.add(state.id);
      let view = this.views.get(state.id);
      if (view === undefined) {
        view = new PanelView(state.id, this.layout, this.registry);
        this.views.set(state.id, view);
        this.workspace.append(view.element);
      }
      view.update(state);
    }
    for (const [id, view] of this.views) {
      if (!live.has(id)) {
        view.dispose();
        this.views.delete(id);
      }
    }
    const n = this.layout.panels.length;
    this.setStatus(`${n}/${this.layout.preset.maxPanels} panels | ${this.layout.preset.label}`);
  }

  get panelElements(): readonly HTMLElement[] {
    return [...this.views.values()].map((v) => v.element);
  }
}
