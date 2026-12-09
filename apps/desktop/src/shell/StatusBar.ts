// Status bar (20px, SPEC-0020 §4.13), in the order of screens/01-launchpad.html:
//   <n> panels · Layout <preset> · ● DataHub <n> upd/s · Mem <n> MB ··· chart credit · last warn/error | No errors · [96px slot]
import { fmtNumber } from "../ui/format";

export interface StatusBarState {
  panels: number;
  layoutLabel: string;
  live: boolean;
  /** Batches per second (undefined → "—"). */
  rate: number | undefined;
  /** JS heap in MB (undefined → "—"). */
  memMb: number | undefined;
  /** Last warn/error telemetry message, if any. */
  lastIssue: string | undefined;
}

/**
 * Third-party chart attribution (owner decision 2026-12-09, SPEC-0020 A7): the price charts use
 * TradingView Lightweight Charts (Apache-2.0). Its README asks for the NOTICE text and a link to
 * tradingview.com where users can see them; the on-chart logo stays off (`attributionLogo: false`),
 * so this small, permanent status-bar credit carries both: the short visible credit, and the full
 * NOTICE text (v5.3.0) as its tooltip. Written without a URL scheme: production sources carry no
 * http(s) URL (SPEC-0020 §4.1 static rule 8).
 */
export const CHART_CREDIT_TEXT = "Charts by TradingView Lightweight Charts™ · © 2025 TradingView, Inc. · tradingview.com";
export const CHART_CREDIT_NOTICE =
  "TradingView Lightweight Charts™ · Copyright (c) 2025 TradingView, Inc. · www.tradingview.com";

interface PerformanceWithMemory {
  memory?: { usedJSHeapSize?: unknown };
}

/** `performance.memory.usedJSHeapSize` in MB when the engine exposes it (Chromium/Edge), else undefined. */
export function readHeapMb(perf: unknown = globalThis.performance): number | undefined {
  if (typeof perf !== "object" || perf === null) return undefined;
  const mem = (perf as PerformanceWithMemory).memory;
  const used = mem?.usedJSHeapSize;
  return typeof used === "number" && Number.isFinite(used) && used > 0 ? Math.round(used / 1048576) : undefined;
}

function seg(): HTMLElement {
  const s = document.createElement("span");
  s.className = "seg-i";
  return s;
}

export class StatusBar {
  readonly el: HTMLElement;
  private readonly panelsB: HTMLElement;
  private readonly layoutB: HTMLElement;
  private readonly dot: HTMLElement;
  private readonly rateB: HTMLElement;
  private readonly memB: HTMLElement;
  readonly issue: HTMLButtonElement;
  private key = "";

  constructor(opts: { onNotifications(anchor: HTMLElement): void }) {
    const el = document.createElement("footer");
    el.className = "statusbar";
    el.setAttribute("role", "status");
    const p = seg();
    this.panelsB = document.createElement("b");
    p.append(this.panelsB, document.createTextNode(" panels"));
    const l = seg();
    this.layoutB = document.createElement("b");
    l.append(document.createTextNode("Layout "), this.layoutB);
    const d = seg();
    this.dot = document.createElement("span");
    this.dot.className = "dot";
    this.rateB = document.createElement("b");
    d.append(this.dot, document.createTextNode("DataHub "), this.rateB, document.createTextNode(" upd/s"));
    const m = seg();
    this.memB = document.createElement("b");
    m.append(document.createTextNode("Mem "), this.memB);
    const sp = document.createElement("span");
    sp.className = "sp";
    const credit = document.createElement("span");
    credit.className = "statusbar__credit";
    credit.textContent = CHART_CREDIT_TEXT;
    credit.title = CHART_CREDIT_NOTICE;
    this.issue = document.createElement("button");
    this.issue.type = "button";
    this.issue.className = "seg-i err";
    this.issue.addEventListener("click", () => opts.onNotifications(this.issue));
    const slot = document.createElement("span");
    slot.className = "statusbar__slot";
    el.append(p, l, d, m, sp, credit, this.issue, slot);
    this.el = el;
  }

  update(s: StatusBarState): void {
    const key = JSON.stringify(s);
    if (key === this.key) return;
    this.key = key;
    this.panelsB.textContent = String(s.panels);
    this.layoutB.textContent = s.layoutLabel;
    this.dot.classList.toggle("live", s.live);
    this.rateB.textContent = s.rate === undefined ? "\u2014" : fmtNumber(s.rate, { dp: 0 });
    this.memB.textContent = s.memMb === undefined ? "\u2014" : `${fmtNumber(s.memMb, { dp: 0 })} MB`;
    this.issue.textContent = s.lastIssue ?? "No errors";
    this.issue.classList.toggle("has-issue", s.lastIssue !== undefined);
  }

  destroy(): void {
    this.el.remove();
  }
}
