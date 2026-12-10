// New-tab page (SPEC-0020 §4.11), region by region as screens/03-new-tab.html: app row, market-hours
// line, statement, launcher with inline completion and "Try" chips, suggested functions, recent
// screens, pinned securities, market snapshot and the "For you" footer.
import { COMMANDS, resolveCommand } from "../command-bar/catalog";
import { analyzeInput, suggest } from "../command-bar/search";
import { Chip } from "../ui/Chip";
import { DataTable } from "../ui/DataTable";
import { DemoBadge } from "../ui/DemoBadge";
import { type IconName, icon } from "../ui/icons";
import { MARKET_SESSIONS, formatMsToChange, sessionStateAt } from "../ui/market-phase";
import { Sparkline } from "../ui/Sparkline";
import { StatFigure } from "../ui/StatFigure";
import { Statement } from "../ui/Statement";
import { attachTooltip } from "../ui/Tooltip";
import type { Tone } from "../ui/types";
import { zoneById } from "./Titlebar";
import type { ScreenSnapshot, WorkspaceModel } from "./workspace";

export const LATER_SPEC = "Arrives with a later Spec";
/** Prototype order (§4.11). */
export const SUGGESTED_CODES: readonly string[] = ["WEI", "G", "N", "PORT", "ECO", "HMAP", "RRG", "CENB", "OVD", "SPLC", "RMS", "MOST"];
/** Codes added by the UI 2.0 catalog amendment ("New" tag). */
export const NEW_CODES: ReadonlySet<string> = new Set(["RRG", "CENB", "RMS"]);
const CARD_DESC: Readonly<Record<string, string>> = {
  WEI: "Regions, breadth and AVAT at a glance",
  G: "Price chart with studies and drawing tools",
  N: "Linked headlines, AI summaries and filings",
  PORT: "Risk, attribution, scenarios, optimizer",
  ECO: "Releases, surveys and surprises by region",
  HMAP: "Sector treemap sized by market cap",
  RRG: "Leading, weakening, lagging, improving",
  CENB: "Decisions, members, speeches, forecasts",
  OVD: "Moneyness by term, skew and term structure",
  SPLC: "Suppliers, customers and peers by exposure",
  RMS: "Ideas, notes, documents and tearsheets",
  MOST: "Volume, value, gainers and losers",
};
export const TRY_LINES: readonly (readonly [string, string])[] = [
  ["PETR4 B3 EQ", "DES"],
  ["NVDA", "G 5Y"],
  ["US10Y BND", "GC"],
  ["BTC PERP", "HYPE"],
  ["USDBRL FX", "FXG"],
];
export const FOR_YOU: readonly (readonly [string, string])[] = [
  ["HELP", "Every function, shortcut and grammar rule"],
  ["WS", "Launchpad controls, screens and pages"],
  ["KEYS", "Keys and entitlements for your data sources"],
];
const MARKET_LINE: readonly (readonly [string, string])[] = [
  ["US", "New York"],
  ["B3", "S\u00e3o Paulo"],
  ["LN", "London"],
  ["TY", "Tokyo"],
];

/** Prototype demo constants (data surfaces the shell does not own). */
const DEMO_PINS: readonly (readonly [string, string, string, Tone])[] = [
  ["PETR4", "B3", "+1.42%", "up"],
  ["VALE3", "B3", "\u22120.86%", "down"],
  ["NVDA", "US", "+2.14%", "up"],
  ["AAPL", "US", "+0.84%", "up"],
  ["US10Y", "BND", "+0.98%", "up"],
  ["USDBRL", "FX", "\u22120.47%", "down"],
  ["BTC", "CRYPTO", "\u22121.21%", "down"],
];
interface SnapRow {
  group: string;
  name: string;
  last: string;
  chg: string;
  tone: Tone;
  spark: readonly number[];
}
const wave = (seed: number, drift: number): number[] => Array.from({ length: 32 }, (_, i) => 50 + drift * i + 6 * Math.sin((i + seed) / 3) + 3 * Math.cos((i * seed) / 5));
const DEMO_SNAPSHOT: readonly SnapRow[] = [
  { group: "Equities", name: "S&P 500", last: "6,912.48", chg: "+0.11%", tone: "up", spark: wave(1, 0.3) },
  { group: "Equities", name: "Nasdaq 100", last: "25,610.77", chg: "\u22120.23%", tone: "down", spark: wave(2, -0.3) },
  { group: "Equities", name: "Euro Stoxx 50", last: "5,721.36", chg: "+0.48%", tone: "up", spark: wave(3, 0.4) },
  { group: "Equities", name: "Ibovespa", last: "158,412.50", chg: "+0.75%", tone: "up", spark: wave(4, 0.5) },
  { group: "Equities", name: "Nikkei 225", last: "50,318.44", chg: "+0.83%", tone: "up", spark: wave(5, 0.5) },
  { group: "Rates \u00b7 FX", name: "US 10Y", last: "4.182%", chg: "+4.1 bp", tone: "down", spark: wave(6, 0.2) },
  { group: "Rates \u00b7 FX", name: "BR DI Jan 27", last: "14.090%", chg: "\u22123.0 bp", tone: "up", spark: wave(7, -0.2) },
  { group: "Rates \u00b7 FX", name: "EURUSD", last: "1.1642", chg: "\u22120.21%", tone: "down", spark: wave(8, -0.3) },
  { group: "Rates \u00b7 FX", name: "USDBRL", last: "5.3164", chg: "\u22120.47%", tone: "down", spark: wave(9, -0.4) },
  { group: "Commodities \u00b7 crypto", name: "Brent crude", last: "67.12", chg: "\u22120.87%", tone: "down", spark: wave(10, -0.5) },
  { group: "Commodities \u00b7 crypto", name: "Gold spot", last: "4,210.35", chg: "\u22120.29%", tone: "down", spark: wave(11, -0.2) },
  { group: "Commodities \u00b7 crypto", name: "Bitcoin", last: "98,420.15", chg: "\u22121.21%", tone: "down", spark: wave(12, -0.6) },
];

export interface NewTabEnv {
  readonly ws: WorkspaceModel;
  readonly demo: boolean;
  wallClock(): number;
  /** Executes into this tab; returns an error text or undefined. */
  execute(line: string): string | undefined;
  openPalette(anchor: HTMLElement, initial: string): void;
  openHelp(): void;
  /** Demo only: initial launcher text (screens/03 shows "PETR4 B3 EQ"). */
  initialLauncher?: string;
  /** First-run setup card (live host only; absent in demo and on the mock path). */
  setup?: { readonly el: HTMLElement; refresh(): Promise<void>; destroy(): void };
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, cls: string, text?: string): HTMLElementTagNameMap[K] {
  const e = document.createElement(tag);
  e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

function tbtn(label: string | undefined, name: IconName | undefined, cls = ""): HTMLButtonElement {
  const b = el("button", `tbtn${cls === "" ? "" : ` ${cls}`}`);
  b.type = "button";
  if (name !== undefined) b.append(icon(name, 12));
  if (label !== undefined) b.append(document.createTextNode(label));
  return b;
}

const dateFmt = new Map<string, Intl.DateTimeFormat>();
function fmt(zone: string | undefined, o: Intl.DateTimeFormatOptions): Intl.DateTimeFormat {
  const key = `${zone ?? ""}|${JSON.stringify(o)}`;
  let f = dateFmt.get(key);
  if (f === undefined) {
    f = new Intl.DateTimeFormat("en-US", { ...o, ...(zone !== undefined ? { timeZone: zone } : {}) });
    dateFmt.set(key, f);
  }
  return f;
}

/** "Monday, December 7, 2026 · New York 10:45 · São Paulo 12:45 · London 15:45 · Tokyo 00:45". */
export function marketHoursLine(nowMs: number): string {
  const d = new Date(nowMs);
  const date = fmt("America/New_York", { weekday: "long", year: "numeric", month: "long", day: "numeric" }).format(d);
  const times = MARKET_LINE.map(([ex, label]) => {
    const zone = MARKET_SESSIONS[ex]?.zone;
    return `${label} ${fmt(zone, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).format(d)}`;
  });
  return [date, ...times].join(" \u00b7 ");
}

/** The three market words of the prototype: US equities (with "closes in"), B3, Tokyo. */
export function marketStatus(nowMs: number): { label: string; open: boolean; detail?: string }[] {
  const us = sessionStateAt("US", nowMs);
  const b3 = sessionStateAt("B3", nowMs);
  const ty = sessionStateAt("TY", nowMs);
  const usOut: { label: string; open: boolean; detail?: string } = { label: `US equities ${us?.open === true ? "open" : "closed"}`, open: us?.open === true };
  if (us?.open === true && us.msToChange !== undefined) usOut.detail = `\u00b7 closes in ${formatMsToChange(us.msToChange)}`;
  return [usOut, { label: `B3 ${b3?.open === true ? "open" : "closed"}`, open: b3?.open === true }, { label: `Tokyo ${ty?.open === true ? "open" : "closed"}`, open: ty?.open === true }];
}

/** "Today 10:41", "Fri 17:12" in the market clock zone. */
export function savedLabel(savedAtUtc: string, nowMs: number, zone: string | undefined): string {
  const t = Date.parse(savedAtUtc);
  if (!Number.isFinite(t)) return "\u2014";
  const day = fmt(zone, { year: "numeric", month: "2-digit", day: "2-digit" });
  const time = fmt(zone, { hour: "2-digit", minute: "2-digit", hourCycle: "h23" }).format(new Date(t));
  if (day.format(new Date(t)) === day.format(new Date(nowMs))) return `Today ${time}`;
  if (nowMs - t < 6 * 86_400_000 && t <= nowMs) return `${fmt(zone, { weekday: "short" }).format(new Date(t))} ${time}`;
  return `${fmt(zone, { month: "short", day: "numeric" }).format(new Date(t))} ${time}`;
}

const SVG_NS = ["http:", "", "www.w3.org", "2000", "svg"].join("/");

/** Miniature of a saved page; the accent cell is the panel that was focused when it was saved. */
function thumb(s: ScreenSnapshot): SVGElement {
  const svg = document.createElementNS(SVG_NS, "svg") as SVGElement;
  svg.setAttribute("width", "88");
  svg.setAttribute("height", "50");
  svg.setAttribute("viewBox", "0 0 88 50");
  svg.setAttribute("class", "thumb");
  const panels = s.page.panels;
  let W = 1;
  let H = 1;
  for (const p of panels) {
    W = Math.max(W, p.rect.x + p.rect.w);
    H = Math.max(H, p.rect.y + p.rect.h);
  }
  panels.forEach((p) => {
    const r = document.createElementNS(SVG_NS, "rect");
    const x = (p.rect.x / W) * 88;
    const y = (p.rect.y / H) * 50;
    r.setAttribute("x", (Math.round(x) + 0.5).toFixed(1));
    r.setAttribute("y", (Math.round(y) + 0.5).toFixed(1));
    r.setAttribute("width", String(Math.max(1, Math.round((p.rect.w / W) * 88) - 1)));
    r.setAttribute("height", String(Math.max(1, Math.round((p.rect.h / H) * 50) - 1)));
    r.setAttribute("rx", "1");
    r.setAttribute("class", p.id === s.page.focusedId ? "thumb__r is-on" : "thumb__r");
    svg.append(r);
  });
  return svg;
}

const CATALOG_ORDER = new Map(COMMANDS.map((c, i) => [c.code, i]));
function catalogIndex(s: ReturnType<typeof suggest>[number]): number {
  return s.kind === "command" ? (CATALOG_ORDER.get(s.command.code) ?? Number.MAX_SAFE_INTEGER) : Number.MAX_SAFE_INTEGER;
}

export class NewTabPage {
  readonly el: HTMLElement;
  readonly launcher: HTMLInputElement;
  private readonly launcherBox: HTMLElement;
  private readonly ghost: HTMLElement;
  private readonly eyebrow: HTMLElement;
  private readonly status: HTMLElement;
  private readonly recentBox: HTMLElement;
  private readonly pinsBox: HTMLElement;
  private parts: { destroy(): void }[] = [];
  private detach: (() => void)[] = [];
  private lastMinute = -1;
  private recentKey = "";

  constructor(private readonly env: NewTabEnv) {
    const root = el("div", "nt");
    // App row (left rail of §4.11, drawn as the prototype's 28px row).
    const row = el("nav", "nt-app ftabs app-row");
    row.setAttribute("aria-label", "Start");
    const back = tbtn(undefined, "back", "icon disabled");
    back.disabled = true;
    back.setAttribute("aria-label", "Back");
    const fwd = tbtn(undefined, "forward", "icon disabled");
    fwd.disabled = true;
    fwd.setAttribute("aria-label", "Forward");
    const sep = el("span", "vsep");
    row.append(back, fwd, sep);
    const rails: readonly (readonly [string, boolean, (() => void) | undefined])[] = [
      ["Start", true, undefined],
      ["Functions", true, () => env.openPalette(this.launcherBox, "")],
      ["Screens", true, () => this.recentBox.scrollIntoView?.({ block: "nearest" })],
      ["Securities", false, undefined],
      ["Research", false, undefined],
      ["Help", true, () => env.openHelp()],
    ];
    rails.forEach(([label, enabled, act], i) => {
      const t = el("button", `ftab${i === 0 ? " active" : ""}${enabled ? "" : " is-disabled"}`, label);
      t.type = "button";
      if (!enabled) {
        t.setAttribute("aria-disabled", "true");
        this.detach.push(attachTooltip(t, LATER_SPEC));
      } else if (act !== undefined) {
        t.addEventListener("click", act);
      }
      row.append(t);
    });
    const right = el("div", "right");
    const fav = tbtn("Favorites", "star", "is-disabled");
    fav.append(icon("chevron-down", 10));
    const msg = tbtn("Messages ", "bell", "is-disabled");
    const count = el("span", "ui-chip ui-chip--code ui-chip--accent", "3");
    msg.append(count);
    const settings = tbtn("Settings", "gear", "is-disabled");
    for (const b of [fav, msg, settings]) {
      b.setAttribute("aria-disabled", "true");
      this.detach.push(attachTooltip(b, LATER_SPEC));
    }
    right.append(fav, msg, settings);
    row.append(right);

    const wrap = el("div", "nt-wrap");
    const top = el("div", "nt-top");
    this.eyebrow = el("div", "eyebrow");
    this.status = el("div", "nt-status");
    top.append(this.eyebrow, this.status);
    const hero = Statement({ lead: "Every market, one quiet screen.", rest: "Type a function, a security or a question; Sentinel opens it in this tab.", size: "lg" });
    hero.el.classList.add("nt-hero");
    this.parts.push(hero);

    this.launcherBox = el("label", "nt-cmd");
    this.launcher = el("input", "nt-cmd__input");
    this.launcher.type = "text";
    this.launcher.spellcheck = false;
    this.launcher.autocomplete = "off";
    this.launcher.setAttribute("aria-label", "Type a function, a security or a question");
    this.launcher.placeholder = "Type a function, a security or a question";
    this.ghost = el("span", "nt-cmd__ghost");
    const typed = el("span", "nt-cmd__typed");
    typed.append(this.launcher, this.ghost);
    const hints = el("span", "nt-cmd__hints");
    hints.append(el("span", "kbd", "Tab"), el("span", "faint", "complete"), el("span", "kbd", "Enter"), el("span", "faint", "open"));
    this.launcherBox.append(icon("search", 14), typed, hints);
    this.launcher.addEventListener("input", () => this.refreshGhost());
    this.launcher.addEventListener("keydown", (ev) => this.onLauncherKey(ev));

    const tryRow = el("div", "nt-try");
    tryRow.append(el("span", "faint", "Try"));
    for (const [sec, fn] of TRY_LINES) {
      const b = el("button", "ex");
      b.type = "button";
      b.append(document.createTextNode(`${sec} `), el("b", "", fn));
      b.addEventListener("click", () => {
        this.launcher.value = `${sec} ${fn}`;
        this.refreshGhost();
        this.launcher.focus();
      });
      tryRow.append(b);
    }
    tryRow.append(el("span", "grow"));
    const ask = el("button", "nt-ask");
    ask.type = "button";
    ask.append(icon("ai", 10), document.createTextNode("Or ask in plain language: \u201cWhy did Brent fall this morning?\u201d"));
    ask.addEventListener("click", () => {
      this.launcher.value = "?Why did Brent fall this morning?";
      this.refreshGhost();
      this.launcher.focus();
    });
    tryRow.append(ask);

    const grid = el("div", "nt-grid");
    // Suggested functions.
    const sugg = el("section", "nt-sec nt-sec--wide");
    const sh = el("div", "nt-h");
    const browse = tbtn(`Browse all ${COMMANDS.length}`, undefined, "nt-browse");
    browse.append(icon("chevron-right", 10));
    browse.addEventListener("click", () => env.openPalette(this.launcherBox, ""));
    sh.append(el("span", "eyebrow m", "Suggested functions"), el("span", "faint", "Based on your screens and holdings"), el("span", "grow"), browse);
    const fgrid = el("div", "fgrid");
    SUGGESTED_CODES.forEach((code, i) => {
      const cmd = resolveCommand(code);
      const card = el("button", `fcard${i === 0 ? " hl" : ""}${cmd === undefined ? " is-disabled" : ""}`);
      card.type = "button";
      card.dataset["code"] = code;
      const head = el("div", "fcard__head");
      const chip = Chip({ text: code, kind: "code" });
      chip.el.classList.add("ui-chip--lg");
      this.parts.push(chip);
      head.append(chip.el, el("b", "", cmd?.title ?? code), el("span", "grow"));
      if (NEW_CODES.has(code)) head.append(el("span", "ui-chip ui-chip--tag ui-chip--accent", "New"));
      card.append(head, el("div", "fdesc", CARD_DESC[code] ?? ""));
      if (cmd === undefined) {
        card.setAttribute("aria-disabled", "true");
        this.detach.push(attachTooltip(card, LATER_SPEC));
      } else {
        card.addEventListener("click", () => {
          const line = cmd.scope === "security" ? `${env.ws.pinned[0] ?? "AAPL"} ${cmd.code}` : cmd.code;
          const err = env.execute(cmd.scope === "global" || cmd.scope === "either" ? cmd.code : line);
          if (err !== undefined) env.openPalette(this.launcherBox, `${cmd.code} `);
        });
      }
      fgrid.append(card);
    });
    sugg.append(sh, fgrid);

    // Recent screens + pinned securities.
    const left = el("section", "nt-sec");
    const rh = el("div", "nt-h");
    rh.append(el("span", "eyebrow m", "Recent screens"), el("span", "grow"));
    this.recentBox = el("div", "nt-recent");
    const ph = el("div", "nt-h nt-h--gap");
    ph.append(el("span", "eyebrow m", "Pinned securities"));
    this.pinsBox = el("div", "nt-pins");
    left.append(rh, this.recentBox, ph, this.pinsBox);

    // Market snapshot.
    const snap = el("section", "nt-sec");
    snap.append(this.buildSnapshot());
    grid.append(sugg, left, snap);
    wrap.append(top, hero.el, ...(env.setup !== undefined ? [env.setup.el] : []), this.launcherBox, tryRow, grid);
    if (env.setup !== undefined) this.parts.push(env.setup);

    const foot = el("div", "nt-foot");
    foot.append(el("span", "eyebrow", "For you"));
    for (const [code, text] of FOR_YOU) {
      const item = el("button", "nt-foot__item");
      item.type = "button";
      const chip = Chip({ text: code, kind: "code" });
      this.parts.push(chip);
      item.append(chip.el, document.createTextNode(text));
      item.addEventListener("click", () => {
        if (code === "HELP") env.openHelp();
        else env.execute(code);
      });
      foot.append(item);
    }
    foot.append(el("span", "grow"), el("span", "faint", "Ctrl T new tab \u00b7 Ctrl K command \u00b7 F1 help"));
    const page = el("div", "nt-page");
    page.append(wrap, foot);
    root.append(row, page);
    this.el = root;
    if (env.initialLauncher !== undefined) this.launcher.value = env.initialLauncher;
    this.render();
  }

  private buildSnapshot(): DocumentFragment {
    const frag = document.createDocumentFragment();
    const h = el("div", "nt-h");
    h.append(el("span", "eyebrow m", "Market snapshot"));
    if (!this.env.demo) {
      frag.append(h);
      const st = Statement({ lead: "Market snapshot.", rest: "Appears when the monitors pack is installed.", size: "sm" });
      this.parts.push(st);
      frag.append(st.el);
      return frag;
    }
    const badge = DemoBadge();
    this.parts.push(badge);
    h.append(el("span", "fresh-tag", "A"), el("span", "grow"), badge.el, el("span", "faint", "10:45:01"));
    frag.append(h);
    const stats = el("div", "nt-stats");
    for (const [label, value, unit, delta, tone] of [
      ["S&P 500", "6,912.48", undefined, "+7.42 \u00b7 +0.11%", "up"],
      ["Ibovespa", "158,412", undefined, "+1,177 \u00b7 +0.75%", "up"],
      ["US 10Y", "4.182", "%", "+4.1 bp", "down"],
    ] as const) {
      const s = StatFigure({ label, value, ...(unit !== undefined ? { unit } : {}), delta: { value: delta, tone }, size: "h2" });
      this.parts.push(s);
      stats.append(s.el);
    }
    frag.append(stats);
    const table = DataTable<SnapRow>({
      columns: [
        { id: "name", header: "Market", value: (r) => r.name },
        {
          id: "spark",
          header: "Today",
          width: "70px",
          value: () => null,
          render: (r) => {
            const sp = Sparkline({ values: r.spark, width: 60, height: 14, tone: r.tone, area: true });
            this.parts.push(sp);
            return sp.el;
          },
        },
        { id: "last", header: "Last", align: "right", width: "84px", value: (r) => r.last },
        { id: "chg", header: "Chg", align: "right", width: "65px", value: (r) => r.chg, tone: (r) => r.tone },
      ],
      rows: DEMO_SNAPSHOT,
      rowKey: (r) => r.name,
      groupBy: (r) => r.group,
    });
    this.parts.push(table);
    table.el.classList.add("nt-snap");
    frag.append(table.el);
    return frag;
  }

  /** Inline completion: the top command for the current command segment, shown as ghost text. */
  private completion(): { text: string; ghost: string } | undefined {
    const v = this.launcher.value;
    if (v.trim() === "" || /^[?/.]/.test(v.trim())) return undefined;
    const ctx = analyzeInput(v);
    if (ctx.segment !== "command") return undefined;
    const q0 = ctx.commandQuery;
    // A typed prefix takes the ranked top; after a bare security the catalog's first applicable
    // function (DES for an equity) is offered, as in the prototype.
    const ranked = suggest(v, q0 === "" ? COMMANDS.length : 1).filter((x) => x.kind === "command");
    const top = q0 === "" ? ranked.sort((a, b) => catalogIndex(a) - catalogIndex(b))[0] : ranked[0];
    if (top === undefined || top.kind !== "command") return undefined;
    const code = top.command.code;
    const q = ctx.commandQuery;
    if (q !== "" && !code.startsWith(q.toUpperCase())) {
      return { text: `${v.slice(0, v.length - q.length)}${code}`, ghost: ` \u2192 ${code} \u00b7 ${top.command.title.toLowerCase()}` };
    }
    const rest = q === "" ? `${/\s$/.test(v) ? "" : " "}${code}` : code.slice(q.length);
    return { text: q === "" ? `${v}${/\s$/.test(v) ? "" : " "}${code}` : `${v}${rest}`, ghost: `${rest} \u00b7 ${top.command.title.toLowerCase()}` };
  }

  private refreshGhost(): void {
    const c = this.completion();
    const g = c?.ghost ?? "";
    if (this.ghost.textContent !== g) this.ghost.textContent = g;
  }

  private onLauncherKey(ev: KeyboardEvent): void {
    if (ev.key === "Tab" && !ev.shiftKey) {
      const c = this.completion();
      ev.preventDefault();
      ev.stopPropagation();
      if (c !== undefined) {
        this.launcher.value = `${c.text} `;
        this.refreshGhost();
      }
    } else if (ev.key === "Enter") {
      ev.preventDefault();
      ev.stopPropagation();
      const line = this.launcher.value.trim();
      if (line === "") return;
      const err = this.env.execute(line);
      if (err !== undefined) this.env.openPalette(this.launcherBox, this.launcher.value);
    } else if (ev.key === "ArrowDown") {
      ev.preventDefault();
      ev.stopPropagation();
      this.env.openPalette(this.launcherBox, this.launcher.value);
    } else if (ev.key === "Escape" && this.launcher.value !== "") {
      ev.preventDefault();
      ev.stopPropagation();
      this.launcher.value = "";
      this.refreshGhost();
    } else if (ev.key !== "Escape" && !(ev.ctrlKey && ["k", "t", "w"].includes(ev.key.toLowerCase())) && ev.key !== "F1") {
      ev.stopPropagation();
    }
  }

  focusLauncher(): void {
    this.launcher.focus();
  }

  /** Market line (once a minute) and recent screens / pins (when they change). */
  render(): void {
    const now = this.env.wallClock();
    const minute = Math.floor(now / 60_000);
    if (minute !== this.lastMinute) {
      this.lastMinute = minute;
      this.eyebrow.textContent = marketHoursLine(now);
      this.status.replaceChildren(
        ...marketStatus(now).map((m) => {
          const s = el("span", "nt-status__item");
          s.append(el("span", `dot${m.open ? " live" : ""}`), document.createTextNode(m.label));
          if (m.detail !== undefined) s.append(el("span", "faint", ` ${m.detail}`));
          return s;
        }),
      );
    }
    const ws = this.env.ws;
    const key = `${ws.screens.map((s) => `${s.name}|${s.savedAtUtc}|${s.page.panels.length}`).join(";")}#${ws.pinned.join(",")}#${minute}`;
    if (key === this.recentKey) return;
    this.recentKey = key;
    const zone = zoneById(ws.marketClockZone).timeZone;
    const screens = [...ws.screens].sort((a, b) => Date.parse(b.savedAtUtc) - Date.parse(a.savedAtUtc)).slice(0, 5);
    this.recentBox.replaceChildren(
      ...(screens.length === 0
        ? [el("div", "nt-empty faint", "Saved screens appear here. Save one with Ctrl S.")]
        : screens.map((s, i) => {
            const r = el("button", `rec${i === 0 ? " hl" : ""}`);
            r.type = "button";
            r.dataset["screen"] = s.name;
            const col = el("div", "rec__text");
            const n = s.page.panels.length;
            col.append(el("b", "", s.name), el("span", "faint", `${n} ${n === 1 ? "panel" : "panels"} \u00b7 ${savedLabel(s.savedAtUtc, now, zone)}`));
            r.append(thumb(s), col);
            if (i === 0) r.append(el("span", "ui-chip ui-chip--tag ui-chip--accent", "Open in this tab"));
            r.addEventListener("click", () => {
              ws.loadScreen(s.name, "current-page");
            });
            return r;
          })),
    );
    if (this.env.demo) {
      this.pinsBox.replaceChildren(
        ...DEMO_PINS.map(([sym, ex, chg, tone]) => {
          const p = el("span", "pin");
          p.append(el("b", "", sym), el("span", "faint", ex), el("span", tone, chg));
          return p;
        }),
      );
    } else {
      this.pinsBox.replaceChildren(
        ...(ws.pinned.length === 0
          ? [el("div", "nt-empty faint", "Pin securities from a panel's security selector.")]
          : ws.pinned.map((sym) => {
              const p = el("button", "pin");
              p.type = "button";
              p.append(el("b", "", sym));
              p.addEventListener("click", () => {
                this.launcher.value = `${sym} `;
                this.refreshGhost();
                this.launcher.focus();
              });
              return p;
            })),
      );
    }
    this.refreshGhost();
  }

  destroy(): void {
    for (const p of this.parts) p.destroy();
    this.parts = [];
    for (const d of this.detach) d();
    this.detach = [];
    this.el.remove();
  }
}
