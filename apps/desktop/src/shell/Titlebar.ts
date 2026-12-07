// Custom 32px titlebar (SPEC-0020 §4.2, §4.8): app mark, workspace tabs, drag region, centered
// command line, status cluster (market clock, connection, notifications) and window controls.
// The drag region is explicit (no data-tauri-drag-region): every titlebar pixel that is not a
// tab, a button or the command line starts a window drag; a double click toggles maximize.
import { icon } from "../ui/icons";
import type { WindowController } from "./window-controller";

export type ConnectionLabel = "Live" | "Mock" | "Demo";

export interface ClockZone {
  readonly id: string;
  readonly label: string;
  /** IANA zone; undefined = the local zone. */
  readonly timeZone: string | undefined;
}

export const CLOCK_ZONES: readonly ClockZone[] = [
  { id: "NY", label: "NY", timeZone: "America/New_York" },
  { id: "LDN", label: "LDN", timeZone: "Europe/London" },
  { id: "SAO", label: "SAO", timeZone: "America/Sao_Paulo" },
  { id: "TYO", label: "TYO", timeZone: "Asia/Tokyo" },
  { id: "LOCAL", label: "LOC", timeZone: undefined },
];

const formatters = new Map<string, Intl.DateTimeFormat>();

/** HH:MM:SS of `epochMs` in `timeZone` (local zone when undefined). */
export function clockTime(epochMs: number, timeZone: string | undefined): string {
  const key = timeZone ?? "";
  let f = formatters.get(key);
  if (f === undefined) {
    f = new Intl.DateTimeFormat("en-GB", {
      hour: "2-digit",
      minute: "2-digit",
      second: "2-digit",
      hourCycle: "h23",
      ...(timeZone !== undefined ? { timeZone } : {}),
    });
    formatters.set(key, f);
  }
  return f.format(new Date(epochMs));
}

export function zoneById(id: string | undefined): ClockZone {
  return CLOCK_ZONES.find((z) => z.id === id) ?? (CLOCK_ZONES[0] as ClockZone);
}

export interface TitlebarOptions {
  controller: WindowController;
  tabStrip: HTMLElement;
  connection: ConnectionLabel;
  onCommandLine(anchor: HTMLElement): void;
  onNotifications(anchor: HTMLElement): void;
  onClockClick(): void;
}

/** Elements that are never part of the drag region. */
const NO_DRAG = ".tab, button, input, .cmdline, [data-no-drag]";

export class Titlebar {
  readonly el: HTMLElement;
  readonly cmdline: HTMLButtonElement;
  readonly maximizeButton: HTMLButtonElement;
  private readonly zoneEl: HTMLElement;
  private readonly utcEl: HTMLElement;
  private readonly connDot: HTMLElement;
  private readonly connLabel: HTMLElement;
  private readonly notifCount: HTMLElement;
  private readonly notifButton: HTMLButtonElement;
  private maximized = false;
  private readonly onResize = (): void => {
    void this.refreshMaximized();
  };

  constructor(private readonly opts: TitlebarOptions) {
    const el = document.createElement("header");
    el.className = "titlebar";

    const mark = document.createElement("div");
    mark.className = "tb-mark";
    const markText = document.createElement("span");
    markText.textContent = "SENTINEL";
    mark.append(markText);

    const drag = document.createElement("div");
    drag.className = "tb-drag";

    this.cmdline = document.createElement("button");
    this.cmdline.type = "button";
    this.cmdline.className = "cmdline";
    this.cmdline.setAttribute("aria-label", "Open command palette");
    const ph = document.createElement("span");
    ph.className = "cmdline__ph";
    ph.textContent = "Search functions, securities, commands";
    const kbd = document.createElement("span");
    kbd.className = "kbd";
    kbd.textContent = "Ctrl K";
    this.cmdline.append(icon("search", 12), ph, kbd);
    this.cmdline.addEventListener("click", () => opts.onCommandLine(this.cmdline));

    const status = document.createElement("div");
    status.className = "tb-status";
    const clock = document.createElement("button");
    clock.type = "button";
    clock.className = "tb-clock";
    clock.setAttribute("aria-label", "Market clock (click to change zone)");
    this.zoneEl = document.createElement("b");
    this.utcEl = document.createElement("span");
    clock.append(this.zoneEl, this.utcEl);
    clock.addEventListener("click", () => opts.onClockClick());
    const conn = document.createElement("span");
    conn.className = "tb-conn";
    this.connDot = document.createElement("span");
    this.connDot.className = "dot";
    this.connLabel = document.createElement("b");
    this.connLabel.className = "tb-conn__label";
    conn.append(this.connDot, this.connLabel);
    this.notifButton = document.createElement("button");
    this.notifButton.type = "button";
    this.notifButton.className = "notif";
    this.notifButton.setAttribute("aria-label", "Notifications");
    this.notifCount = document.createElement("em");
    this.notifButton.append(icon("bell", 12), this.notifCount);
    this.notifButton.addEventListener("click", () => opts.onNotifications(this.notifButton));
    status.append(clock, conn, this.notifButton);

    const winctl = document.createElement("div");
    winctl.className = "winctl";
    const minimize = this.control("minimize", "Minimize", () => void opts.controller.minimize());
    this.maximizeButton = this.control("maximize", "Maximize", () => {
      void opts.controller.toggleMaximize().then(() => this.refreshMaximized());
    });
    const close = this.control("close", "Close", () => void opts.controller.close());
    close.classList.add("close");
    winctl.append(minimize, this.maximizeButton, close);

    el.append(mark, opts.tabStrip, drag, this.cmdline, status, winctl);
    el.addEventListener("mousedown", (ev) => this.onMouseDown(ev));
    window.addEventListener("resize", this.onResize);
    this.el = el;
    this.setConnection(opts.connection);
    this.setNotifications(0);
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

  private onMouseDown(ev: MouseEvent): void {
    if (ev.buttons !== 1) {
      return;
    }
    const target = ev.target instanceof Element ? ev.target : null;
    if (target !== null && target.closest(NO_DRAG) !== null) {
      return;
    }
    if (ev.detail === 2) {
      void this.opts.controller.toggleMaximize().then(() => this.refreshMaximized());
    } else {
      void this.opts.controller.startDragging();
    }
  }

  /** Re-reads the window state and flips the maximize / restore glyph. */
  async refreshMaximized(): Promise<boolean> {
    const max = await this.opts.controller.isMaximized();
    if (max !== this.maximized) {
      this.maximized = max;
      this.maximizeButton.replaceChildren(icon(max ? "restore" : "maximize", 10));
      this.maximizeButton.setAttribute("aria-label", max ? "Restore" : "Maximize");
      this.maximizeButton.dataset["state"] = max ? "maximized" : "normal";
    }
    return max;
  }

  setClock(zoneLabel: string, zoneTime: string, utcTime: string): void {
    const z = `${zoneLabel} ${zoneTime}`;
    if (this.zoneEl.textContent !== z) this.zoneEl.textContent = z;
    const u = `UTC ${utcTime}`;
    if (this.utcEl.textContent !== u) this.utcEl.textContent = u;
  }

  setConnection(label: ConnectionLabel): void {
    this.connLabel.textContent = label;
    this.connDot.classList.toggle("live", label === "Live" || label === "Demo");
    this.connDot.classList.toggle("faint", label === "Mock");
  }

  setNotifications(count: number): void {
    this.notifCount.textContent = String(count);
    this.notifCount.hidden = count === 0;
  }

  destroy(): void {
    window.removeEventListener("resize", this.onResize);
    this.el.remove();
  }
}
