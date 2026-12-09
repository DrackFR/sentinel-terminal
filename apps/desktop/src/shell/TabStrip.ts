// Workspace tab strip (SPEC-0020 §4.8): chip + title per tab, live dot, close ×, "+" new tab,
// inline rename (double-click / F2), pointer-drag reorder (4px threshold, 1px accent marker) and
// hairline scroll chevrons once tabs reach their 96px minimum.
import { icon } from "../ui/icons";
import { attachTooltip } from "../ui/Tooltip";
import type { TabModel, WorkspaceModel } from "./workspace";

export const TAB_DRAG_THRESHOLD_PX = 4;

export interface TabStripOptions {
  onNewTab(): void;
  /** Whether a tab is live (any panel on its active page is A). */
  isLive(tab: TabModel): boolean;
}

export class TabStrip {
  readonly el: HTMLElement;
  private readonly list: HTMLElement;
  private readonly left: HTMLButtonElement;
  private readonly right: HTMLButtonElement;
  private readonly marker: HTMLElement;
  private readonly items = new Map<string, { el: HTMLElement; key: string }>();
  private renaming: string | undefined;
  /** Tab last scrolled into view (render() scrolls only when the active tab changes). */
  private scrolledTo: string | undefined;
  private drag: { id: string; x0: number; active: boolean; index: number } | undefined;
  private readonly detach: (() => void)[] = [];
  private readonly onMove = (ev: MouseEvent): void => this.dragMove(ev);
  private readonly onUp = (): void => this.dragEnd();

  constructor(
    private readonly ws: WorkspaceModel,
    private readonly opts: TabStripOptions,
  ) {
    const el = document.createElement("nav");
    el.className = "tabs";
    el.setAttribute("aria-label", "Workspace tabs");
    this.list = document.createElement("div");
    this.list.className = "tabs__list";
    this.list.setAttribute("role", "tablist");
    this.marker = document.createElement("span");
    this.marker.className = "tabs__marker";
    this.marker.hidden = true;
    this.left = this.chevron("left");
    this.right = this.chevron("right");
    const add = document.createElement("button");
    add.type = "button";
    add.className = "tab-add";
    add.setAttribute("aria-label", "New tab");
    add.append(icon("plus", 12));
    add.addEventListener("click", () => opts.onNewTab());
    this.detach.push(attachTooltip(add, "New tab (Ctrl+T)"));
    el.append(this.left, this.list, this.right, add, this.marker);
    this.list.addEventListener("scroll", () => this.updateChevrons());
    this.el = el;
    this.render();
  }

  private chevron(side: "left" | "right"): HTMLButtonElement {
    const b = document.createElement("button");
    b.type = "button";
    b.className = `tabs__chev tabs__chev--${side}`;
    b.setAttribute("aria-label", side === "left" ? "Scroll tabs left" : "Scroll tabs right");
    b.append(icon(side === "left" ? "chevron-left" : "chevron-right", 10));
    b.hidden = true;
    b.addEventListener("click", () => {
      const dx = side === "left" ? -160 : 160;
      this.list.scrollLeft += dx;
      this.updateChevrons();
    });
    return b;
  }

  get tabElements(): readonly HTMLElement[] {
    return [...this.list.querySelectorAll<HTMLElement>(".tab")];
  }

  render(): void {
    const tabs = this.ws.tabs;
    const activeId = this.ws.activeTab.id;
    const live = new Set<string>();
    tabs.forEach((tab, i) => {
      live.add(tab.id);
      const isLive = this.opts.isLive(tab);
      const key = `${tab.title}|${tab.chip ?? ""}|${tab.id === activeId}|${isLive}|${this.renaming === tab.id}`;
      let item = this.items.get(tab.id);
      if (item === undefined) {
        item = { el: this.buildTab(tab.id), key: "" };
        this.items.set(tab.id, item);
      }
      if (item.key !== key && this.renaming !== tab.id) {
        item.key = key;
        this.fill(item.el, tab, tab.id === activeId, isLive);
      }
      if (this.list.children[i] !== item.el) this.list.insertBefore(item.el, this.list.children[i] ?? null);
    });
    for (const [id, item] of this.items) {
      if (!live.has(id)) {
        item.el.remove();
        this.items.delete(id);
      }
    }
    this.updateChevrons();
    // Scroll only when the active tab changes, so the 1 s tick never undoes a manual
    // scroll. A detached strip (constructor render) does not count as scrolled.
    const active = this.items.get(activeId);
    if (active !== undefined && active.el.isConnected && activeId !== this.scrolledTo) {
      this.scrolledTo = activeId;
      active.el.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    }
  }

  private buildTab(id: string): HTMLElement {
    const el = document.createElement("div");
    el.className = "tab";
    el.dataset["tabId"] = id;
    el.setAttribute("role", "tab");
    el.tabIndex = -1;
    el.addEventListener("mousedown", (ev) => {
      if (ev.button !== 0 || (ev.target as HTMLElement).closest(".tab-x, input") !== null) return;
      this.ws.activateTab(id);
      this.drag = { id, x0: ev.clientX, active: false, index: -1 };
      document.addEventListener("mousemove", this.onMove);
      document.addEventListener("mouseup", this.onUp);
    });
    el.addEventListener("dblclick", (ev) => {
      if ((ev.target as HTMLElement).closest(".tab-x") === null) this.startRename(id);
    });
    el.addEventListener("auxclick", (ev) => {
      if (ev.button === 1) this.ws.closeTab(id);
    });
    return el;
  }

  private fill(el: HTMLElement, tab: TabModel, active: boolean, live: boolean): void {
    el.classList.toggle("active", active);
    el.setAttribute("aria-selected", String(active));
    const kids: Node[] = [];
    if (live) {
      const dot = document.createElement("span");
      dot.className = "dot live";
      kids.push(dot);
    }
    if (tab.chip !== undefined) {
      const chip = document.createElement("span");
      chip.className = "ui-chip ui-chip--code tab-chip";
      chip.textContent = tab.chip;
      kids.push(chip);
    }
    const title = document.createElement("span");
    title.className = "tab-title";
    title.textContent = tab.title;
    const x = document.createElement("button");
    x.type = "button";
    x.className = "tab-x";
    x.setAttribute("aria-label", `Close ${tab.title}`);
    x.append(icon("close", 10));
    x.addEventListener("click", (ev) => {
      ev.stopPropagation();
      this.ws.closeTab(tab.id);
    });
    kids.push(title, x);
    el.replaceChildren(...kids);
  }

  /** F2 / double-click: inline rename; Enter commits, Esc cancels, an empty title reverts to auto. */
  startRename(id: string): void {
    const item = this.items.get(id);
    const tab = this.ws.tabs.find((t) => t.id === id);
    if (item === undefined || tab === undefined) return;
    this.renaming = id;
    const title = item.el.querySelector(".tab-title");
    const input = document.createElement("input");
    input.className = "tab-rename";
    input.value = tab.title;
    input.maxLength = 48;
    input.setAttribute("aria-label", "Tab name");
    let done = false;
    const finish = (commit: boolean): void => {
      if (done) return;
      done = true;
      this.renaming = undefined;
      item.key = "";
      if (commit) this.ws.renameTab(id, input.value);
      this.render();
    };
    input.addEventListener("keydown", (ev) => {
      ev.stopPropagation();
      if (ev.key === "Enter") {
        ev.preventDefault();
        finish(true);
      } else if (ev.key === "Escape") {
        ev.preventDefault();
        finish(false);
      }
    });
    input.addEventListener("blur", () => finish(true));
    input.addEventListener("mousedown", (ev) => ev.stopPropagation());
    title?.replaceWith(input);
    input.focus();
    input.select();
  }

  get isRenaming(): boolean {
    return this.renaming !== undefined;
  }

  private insertionIndex(clientX: number): number {
    const els = this.tabElements;
    for (let i = 0; i < els.length; i += 1) {
      const r = (els[i] as HTMLElement).getBoundingClientRect();
      if (clientX < r.left + r.width / 2) return i;
    }
    return els.length;
  }

  private dragMove(ev: MouseEvent): void {
    const d = this.drag;
    if (d === undefined) return;
    if (!d.active && Math.abs(ev.clientX - d.x0) < TAB_DRAG_THRESHOLD_PX) return;
    d.active = true;
    this.el.classList.add("is-dragging");
    d.index = this.insertionIndex(ev.clientX);
    const els = this.tabElements;
    const navLeft = this.el.getBoundingClientRect().left;
    const ref = els[d.index] ?? els[els.length - 1];
    if (ref !== undefined) {
      const r = ref.getBoundingClientRect();
      const x = d.index < els.length ? r.left : r.right;
      this.marker.style.setProperty("left", `${Math.round(x - navLeft)}px`);
      this.marker.hidden = false;
    }
  }

  private dragEnd(): void {
    document.removeEventListener("mousemove", this.onMove);
    document.removeEventListener("mouseup", this.onUp);
    const d = this.drag;
    this.drag = undefined;
    this.marker.hidden = true;
    this.el.classList.remove("is-dragging");
    if (d === undefined || !d.active) return;
    const from = this.ws.tabs.findIndex((t) => t.id === d.id);
    const to = d.index > from ? d.index - 1 : d.index;
    this.ws.moveTab(d.id, to);
  }

  private updateChevrons(): void {
    const overflow = this.list.scrollWidth > this.list.clientWidth + 1;
    this.left.hidden = !overflow || this.list.scrollLeft <= 0;
    this.right.hidden = !overflow || this.list.scrollLeft + this.list.clientWidth >= this.list.scrollWidth - 1;
  }

  destroy(): void {
    this.dragEnd();
    for (const d of this.detach) d();
    this.el.remove();
  }
}
