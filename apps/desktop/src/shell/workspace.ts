// Workspace model (SPEC-0020 §4.3): tabs, pages and saved screens over one LayoutManager per page.
// Tab and page operations are not layout-undo entries. Persistence is debounced (§4.9).
import { resolveCommand } from "../command-bar/catalog";
import { getLogger } from "../telemetry/logger";
import { type CanvasSize, DEFAULT_CANVAS } from "./geometry";
import { LayoutManager, MAX_ID_DIGITS, type PresetId } from "./layout";
import {
  CAPS,
  MAX_PINNED,
  MAX_RECENT_LINES,
  type PersistedPageV1,
  type PersistedTabV1,
  type PersistedWorkspaceV1,
  WORKSPACE_SCHEMA_VERSION,
  WORKSPACE_STORAGE_KEY,
  type WorkspacePersistence,
} from "./persistence";

const log = getLogger("workspace");

export const MAX_TABS = 16;
export const MAX_PAGES_PER_TAB = 8;
export const MAX_SCREENS = 64;
export const CLOSED_TAB_STACK = 10;
export const MAX_MOUNTED_PANELS = 36;
export const SAVE_DEBOUNCE_MS = 250;
export const NEW_TAB_TITLE = "New tab";
export const MAX_TAB_TITLE = 48;
export const DEFAULT_CLOCK_ZONE = "NY";

export interface PageModel {
  readonly id: string;
  name: string;
  readonly layout: LayoutManager;
}

export interface TabModel {
  readonly id: string;
  /** "New tab" until the first panel opens, then "<CODE> <catalog title>" unless renamed. */
  title: string;
  titleIsCustom: boolean;
  chip?: string;
  readonly pages: PageModel[];
  activePageIndex: number;
}

export interface ScreenSnapshot {
  readonly name: string;
  readonly savedAtUtc: string;
  readonly page: PersistedPageV1;
}

export interface WorkspaceOptions {
  persistence: WorkspacePersistence;
  /** Epoch ms (saved-at stamps). */
  now?: () => number;
  /** Live DataHub: mock FIGIs are dropped on restore (S4/D2). */
  live?: boolean;
  /** Last usable canvas size for placement and repair. */
  canvas?: () => CanvasSize;
  /** Default preset of new pages. */
  preset?: PresetId;
  /** Disables the debounced save (demo uses memory persistence anyway). */
  autosave?: boolean;
}

type Listener = () => void;
/** Pages rebuilt from a snapshot after construction (reopened tab, loaded screen). */
export type RestoredPagesListener = (pages: readonly PageModel[]) => void;

export class WorkspaceModel {
  private readonly persistence: WorkspacePersistence;
  private readonly now: () => number;
  private readonly live: boolean;
  private readonly canvas: () => CanvasSize;
  private readonly preset: PresetId;
  private readonly autosave: boolean;
  private tabList: TabModel[] = [];
  private activeId = "";
  private screenList: ScreenSnapshot[] = [];
  private recentLines: string[] = [];
  private pinnedList: string[] = [];
  private clockZone = DEFAULT_CLOCK_ZONE;
  private readonly closed: PersistedTabV1[] = [];
  private readonly listeners = new Set<Listener>();
  private readonly restoredListeners = new Set<RestoredPagesListener>();
  private readonly layoutSubs = new Map<string, () => void>();
  private seq = 0;
  /** Tabs being built by replaceAll (their ids count as used). */
  private pendingTabs: TabModel[] = [];
  private saveTimer: ReturnType<typeof setTimeout> | undefined;
  private destroyed = false;
  /** Rects repaired while loading (logged once). */
  readonly repairedOnLoad: number;

  constructor(opts: WorkspaceOptions) {
    this.persistence = opts.persistence;
    this.now = opts.now ?? (() => Date.now());
    this.live = opts.live ?? false;
    this.canvas = opts.canvas ?? (() => DEFAULT_CANVAS);
    this.preset = opts.preset ?? "32:9";
    this.autosave = opts.autosave ?? true;
    const ws = this.persistence.load();
    let repaired = 0;
    if (ws !== undefined) {
      for (const t of ws.tabs) {
        const tab = this.buildTab(t);
        repaired += tab.pages.reduce((n, p) => n + p.layout.repairedOnLoad, 0);
        this.tabList.push(tab);
      }
      this.activeId = this.tabList.some((t) => t.id === ws.activeTabId) ? ws.activeTabId : (this.tabList[0] as TabModel).id;
      this.screenList = ws.screens.map((s) => ({ name: s.name, savedAtUtc: s.savedAtUtc, page: s.page }));
      this.recentLines = [...ws.recent];
      this.pinnedList = [...ws.pinned];
      this.clockZone = ws.marketClockZone;
    }
    if (this.tabList.length === 0) {
      const tab = this.freshTab();
      this.tabList.push(tab);
      this.activeId = tab.id;
    }
    this.repairedOnLoad = repaired;
    if (repaired > 0) {
      log.warn("workspace rects repaired", { count: repaired });
      this.scheduleSave();
    }
  }

  // --- observation --------------------------------------------------------
  subscribe(listener: Listener): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  /**
   * Called after Ctrl+Shift+T and after a screen loads, with the rebuilt pages. On a live hub their
   * unverified FIGIs were dropped (S4/D2), so the shell re-resolves them (D1).
   */
  onPagesRestored(listener: RestoredPagesListener): () => void {
    this.restoredListeners.add(listener);
    return () => {
      this.restoredListeners.delete(listener);
    };
  }

  private restored(pages: readonly PageModel[]): void {
    for (const l of [...this.restoredListeners]) l(pages);
  }

  private changed(): void {
    this.scheduleSave();
    for (const l of [...this.listeners]) l();
  }

  get tabs(): readonly TabModel[] {
    return this.tabList;
  }

  get activeTab(): TabModel {
    return this.tabList.find((t) => t.id === this.activeId) ?? (this.tabList[0] as TabModel);
  }

  get activePage(): PageModel {
    const t = this.activeTab;
    return t.pages[t.activePageIndex] ?? (t.pages[0] as PageModel);
  }

  get screens(): readonly ScreenSnapshot[] {
    return this.screenList;
  }

  get recent(): readonly string[] {
    return this.recentLines;
  }

  get pinned(): readonly string[] {
    return this.pinnedList;
  }

  get marketClockZone(): string {
    return this.clockZone;
  }

  get closedCount(): number {
    return this.closed.length;
  }

  tabOf(page: PageModel): TabModel | undefined {
    return this.tabList.find((t) => t.pages.includes(page));
  }

  // --- construction -------------------------------------------------------
  private nextId(kind: "t" | "p"): string {
    this.seq += 1;
    return `${kind}${this.seq}`;
  }

  private usedIds(): Set<string> {
    const ids = new Set<string>();
    for (const t of [...this.tabList, ...this.pendingTabs]) {
      ids.add(t.id);
      for (const p of t.pages) ids.add(p.id);
    }
    return ids;
  }

  /**
   * A persisted id is kept only when it is `t<n>` / `p<n>` with n a small safe integer (at most
   * MAX_ID_DIGITS digits) and unused; anything else is re-keyed. The counter therefore stays far
   * below 2^53, so `nextId` always advances, and the collision loop is bounded by the used count.
   */
  private uniqueId(kind: "t" | "p", wanted: string | undefined): string {
    const used = this.usedIds();
    const m = wanted === undefined ? null : /^[tp](\d+)$/.exec(wanted);
    const digits = m?.[1];
    if (wanted !== undefined && digits !== undefined && digits.length <= MAX_ID_DIGITS && wanted.startsWith(kind) && !used.has(wanted)) {
      const n = Number(digits);
      if (Number.isSafeInteger(n)) {
        this.seq = Math.max(this.seq, n);
        return wanted;
      }
    }
    let id = this.nextId(kind);
    for (let i = 0; i <= used.size && used.has(id); i += 1) id = this.nextId(kind);
    return id;
  }

  private watch(page: PageModel): void {
    let rev = page.layout.revision;
    this.layoutSubs.set(
      page.id,
      page.layout.subscribe(() => {
        if (page.layout.revision !== rev) {
          rev = page.layout.revision;
          const tab = this.tabOf(page);
          if (tab !== undefined) this.autoTitle(tab);
          this.changed();
        }
      }),
    );
  }

  private unwatch(page: PageModel): void {
    this.layoutSubs.get(page.id)?.();
    this.layoutSubs.delete(page.id);
  }

  private makePage(name: string, layout?: LayoutManager, wantedId?: string): PageModel {
    const id = this.uniqueId("p", wantedId);
    const page: PageModel = {
      id,
      name,
      layout: layout ?? new LayoutManager({ preset: this.preset, canvas: this.canvas(), idPrefix: `${id}:` }),
    };
    this.watch(page);
    return page;
  }

  private pageFrom(p: PersistedPageV1, wantedId?: string): PageModel {
    const id = this.uniqueId("p", wantedId);
    const layout = LayoutManager.fromPersisted(p, { live: this.live, canvas: this.canvas(), idPrefix: `${id}:` });
    const page: PageModel = { id, name: p.name, layout };
    this.watch(page);
    return page;
  }

  private freshTab(): TabModel {
    return { id: this.uniqueId("t", undefined), title: NEW_TAB_TITLE, titleIsCustom: false, pages: [this.makePage("Page 1")], activePageIndex: 0 };
  }

  private buildTab(t: PersistedTabV1): TabModel {
    const id = this.uniqueId("t", t.id);
    const pages = t.pages.slice(0, MAX_PAGES_PER_TAB).map((p) => this.pageFrom(p, p.id));
    const tab: TabModel = { id, title: t.title, titleIsCustom: t.titleIsCustom, pages, activePageIndex: Math.min(t.activePageIndex, pages.length - 1) };
    if (t.chip !== undefined) tab.chip = t.chip;
    return tab;
  }

  /** "<CODE> <catalog title>" of the tab's first panel, re-derived on every layout change until the
   *  user renames the tab (a replaced panel renames the tab); "New tab" when no panel is left. */
  private autoTitle(tab: TabModel): void {
    if (tab.titleIsCustom) return;
    for (const p of tab.pages) {
      const first = p.layout.panels[0];
      if (first !== undefined) {
        const cmd = resolveCommand(first.commandCode);
        tab.title = cmd === undefined ? first.invokedCode : `${first.invokedCode} ${cmd.title}`;
        return;
      }
    }
    tab.title = NEW_TAB_TITLE;
  }

  // --- tabs ---------------------------------------------------------------
  newTab(opts: { title?: string } = {}): TabModel | undefined {
    if (this.tabList.length >= MAX_TABS) return undefined;
    const tab = this.freshTab();
    if (opts.title !== undefined && opts.title.trim() !== "") {
      tab.title = opts.title.trim().slice(0, MAX_TAB_TITLE);
      tab.titleIsCustom = true;
    }
    const idx = this.tabList.findIndex((t) => t.id === this.activeId);
    this.tabList.splice(idx + 1, 0, tab);
    this.activeId = tab.id;
    this.changed();
    return tab;
  }

  private serializeTab(tab: TabModel): PersistedTabV1 {
    const out: PersistedTabV1 = {
      id: tab.id,
      title: tab.title,
      titleIsCustom: tab.titleIsCustom,
      activePageIndex: tab.activePageIndex,
      pages: tab.pages.map((p) => this.serializePage(p)),
    };
    if (tab.chip !== undefined) out.chip = tab.chip;
    return out;
  }

  private serializePage(p: PageModel): PersistedPageV1 {
    return { ...p.layout.toPersisted(), id: p.id, name: p.name };
  }

  /** Pushes a serialized snapshot on the closed stack; closing the last tab leaves one fresh tab. */
  closeTab(id: string): boolean {
    const idx = this.tabList.findIndex((t) => t.id === id);
    if (idx < 0) return false;
    const tab = this.tabList[idx] as TabModel;
    this.closed.push(this.serializeTab(tab));
    if (this.closed.length > CLOSED_TAB_STACK) this.closed.shift();
    for (const p of tab.pages) this.unwatch(p);
    this.tabList.splice(idx, 1);
    if (this.tabList.length === 0) this.tabList.push(this.freshTab());
    if (this.activeId === id) this.activeId = (this.tabList[Math.min(idx, this.tabList.length - 1)] as TabModel).id;
    this.changed();
    return true;
  }

  /** Ctrl+Shift+T: panels come back pending/STALE (D5). */
  reopenClosedTab(): TabModel | undefined {
    if (this.tabList.length >= MAX_TABS) return undefined;
    const snap = this.closed.pop();
    if (snap === undefined) return undefined;
    const tab = this.buildTab(snap);
    const idx = this.tabList.findIndex((t) => t.id === this.activeId);
    this.tabList.splice(idx + 1, 0, tab);
    this.activeId = tab.id;
    this.changed();
    this.restored(tab.pages);
    return tab;
  }

  activateTab(id: string): void {
    if (id !== this.activeId && this.tabList.some((t) => t.id === id)) {
      this.activeId = id;
      this.changed();
    }
  }

  cycleTab(delta: 1 | -1): void {
    const n = this.tabList.length;
    const idx = this.tabList.findIndex((t) => t.id === this.activeId);
    this.activateTab((this.tabList[(idx + delta + n) % n] as TabModel).id);
  }

  /** 0-based; a negative index counts from the end (Ctrl+9 = -1). */
  activateTabIndex(i: number): void {
    const t = this.tabList[i < 0 ? this.tabList.length + i : i];
    if (t !== undefined) this.activateTab(t.id);
  }

  /** Trimmed, 1..48 chars; empty reverts to the automatic title. */
  renameTab(id: string, title: string): boolean {
    const tab = this.tabList.find((t) => t.id === id);
    if (tab === undefined) return false;
    const next = title.trim().slice(0, MAX_TAB_TITLE);
    if (next === "") {
      tab.titleIsCustom = false;
      tab.title = NEW_TAB_TITLE;
      this.autoTitle(tab);
    } else {
      tab.title = next;
      tab.titleIsCustom = true;
    }
    this.changed();
    return true;
  }

  setTabChip(id: string, chip: string | undefined): void {
    const tab = this.tabList.find((t) => t.id === id);
    if (tab === undefined) return;
    if (chip === undefined || chip.trim() === "") delete tab.chip;
    else tab.chip = chip.trim().slice(0, 6).toUpperCase();
    this.changed();
  }

  moveTab(id: string, toIndex: number): boolean {
    const from = this.tabList.findIndex((t) => t.id === id);
    const to = Math.max(0, Math.min(this.tabList.length - 1, toIndex));
    if (from < 0 || from === to) return false;
    const [tab] = this.tabList.splice(from, 1);
    this.tabList.splice(to, 0, tab as TabModel);
    this.changed();
    return true;
  }

  // --- pages --------------------------------------------------------------
  addPage(): PageModel | undefined {
    const tab = this.activeTab;
    if (tab.pages.length >= MAX_PAGES_PER_TAB) return undefined;
    const page = this.makePage(`Page ${tab.pages.length + 1}`);
    tab.pages.push(page);
    tab.activePageIndex = tab.pages.length - 1;
    this.changed();
    return page;
  }

  removePage(index: number): boolean {
    const tab = this.activeTab;
    const page = tab.pages[index];
    if (page === undefined || tab.pages.length <= 1) return false;
    this.unwatch(page);
    tab.pages.splice(index, 1);
    tab.activePageIndex = Math.min(tab.activePageIndex, tab.pages.length - 1);
    this.changed();
    return true;
  }

  renamePage(index: number, name: string): boolean {
    const page = this.activeTab.pages[index];
    const next = name.trim().slice(0, MAX_TAB_TITLE);
    if (page === undefined || next === "") return false;
    page.name = next;
    this.changed();
    return true;
  }

  activatePage(index: number): void {
    const tab = this.activeTab;
    if (index !== tab.activePageIndex && index >= 0 && index < tab.pages.length) {
      tab.activePageIndex = index;
      this.changed();
    }
  }

  cyclePage(delta: 1 | -1): void {
    const tab = this.activeTab;
    const n = tab.pages.length;
    this.activatePage((tab.activePageIndex + delta + n) % n);
  }

  // --- screens ------------------------------------------------------------
  saveScreen(name: string): ScreenSnapshot {
    const snap: ScreenSnapshot = { name: name.trim().slice(0, MAX_TAB_TITLE) || "Screen", savedAtUtc: new Date(this.now()).toISOString(), page: this.serializePage(this.activePage) };
    this.screenList = [snap, ...this.screenList.filter((s) => s.name !== snap.name)].slice(0, MAX_SCREENS);
    this.changed();
    return snap;
  }

  deleteScreen(name: string): boolean {
    const n = this.screenList.length;
    this.screenList = this.screenList.filter((s) => s.name !== name);
    if (this.screenList.length === n) return false;
    this.changed();
    return true;
  }

  /** Current page: one undo entry on that page (refused while locked). New tab: a fresh tab. */
  loadScreen(name: string, target: "current-page" | "new-tab"): boolean {
    const snap = this.screenList.find((s) => s.name === name);
    if (snap === undefined) return false;
    const page = target === "current-page" ? this.activePage : this.newTab({ title: snap.name })?.pages[0];
    if (page === undefined || !page.layout.replaceWith(snap.page, { live: this.live })) return false;
    this.restored([page]);
    return true;
  }

  // --- recents, pins, clock --------------------------------------------------
  /** Keeps the last 8 executed lines (newest first). Never logged. */
  addRecent(line: string): void {
    const t = line.trim();
    if (t === "") return;
    this.recentLines = [t, ...this.recentLines.filter((l) => l !== t)].slice(0, MAX_RECENT_LINES);
    this.changed();
  }

  setPinned(list: readonly string[]): void {
    this.pinnedList = [...new Set(list.map((s) => s.trim()).filter((s) => s !== ""))].slice(0, MAX_PINNED);
    this.changed();
  }

  setMarketClockZone(zone: string): void {
    if (zone !== this.clockZone) {
      this.clockZone = zone;
      this.changed();
    }
  }

  /**
   * WS (batch F): replaces every tab with a saved workspace's tabs. The new tabs are built while
   * the old ones still hold their ids, so every page id is fresh and the shell drops the old views.
   * Screens, recents, pins and the clock zone stay. False when the saved workspace has no tab.
   */
  replaceAll(ws: PersistedWorkspaceV1): boolean {
    const wanted = ws.tabs.slice(0, MAX_TABS);
    if (wanted.length === 0) return false;
    const built: TabModel[] = [];
    try {
      for (const t of wanted) {
        const tab = this.buildTab(t);
        built.push(tab);
        this.pendingTabs.push(tab);
      }
    } finally {
      this.pendingTabs = [];
    }
    for (const t of this.tabList) for (const p of t.pages) this.unwatch(p);
    this.tabList = built;
    const idx = Math.max(0, wanted.findIndex((t) => t.id === ws.activeTabId));
    this.activeId = (built[idx] ?? (built[0] as TabModel)).id;
    this.changed();
    this.restored(built.flatMap((t) => t.pages));
    return true;
  }

  // --- persistence --------------------------------------------------------
  toPersisted(): PersistedWorkspaceV1 {
    return {
      schema: WORKSPACE_STORAGE_KEY,
      version: WORKSPACE_SCHEMA_VERSION,
      savedAtUtc: new Date(this.now()).toISOString(),
      activeTabId: this.activeId,
      tabs: this.tabList.slice(0, CAPS.tabs).map((t) => this.serializeTab(t)),
      screens: this.screenList.slice(0, CAPS.screens).map((s) => ({ name: s.name, savedAtUtc: s.savedAtUtc, page: s.page })),
      recent: [...this.recentLines],
      pinned: [...this.pinnedList],
      marketClockZone: this.clockZone,
    };
  }

  scheduleSave(): void {
    if (!this.autosave || this.destroyed) return;
    if (this.saveTimer !== undefined) clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(() => {
      this.saveTimer = undefined;
      this.persistence.save(this.toPersisted());
    }, SAVE_DEBOUNCE_MS);
  }

  get savePending(): boolean {
    return this.saveTimer !== undefined;
  }

  /** visibilitychange (hidden) / pagehide: writes immediately. */
  flush(): boolean {
    if (this.saveTimer !== undefined) {
      clearTimeout(this.saveTimer);
      this.saveTimer = undefined;
    }
    if (this.destroyed) return false;
    return this.persistence.save(this.toPersisted());
  }

  destroy(): void {
    if (this.saveTimer !== undefined) clearTimeout(this.saveTimer);
    this.saveTimer = undefined;
    this.destroyed = true;
    for (const off of this.layoutSubs.values()) off();
    this.layoutSubs.clear();
    this.listeners.clear();
  }
}
