// UI-kit gallery (SPEC-0020 §4.12, §4.14): the demo-only page behind `?demo=1&screen=00`, laid out
// as `docs/design/ui-2.0/screens/00-components.html` (app row, then a four-column kitchen of static
// cards). Built from the kit components themselves; never imported by widgets. Data is synthetic.
import { Button } from "./Button";
import { Checkbox } from "./Checkbox";
import { Chip } from "./Chip";
import { DataTable } from "./DataTable";
import { DemoBadge } from "./DemoBadge";
import { HeatCell } from "./HeatCell";
import { InlineBar } from "./InlineBar";
import { KeyValue } from "./KeyValue";
import { PanelToolbar } from "./PanelToolbar";
import { Radio } from "./Radio";
import { Segmented } from "./Segmented";
import { Select } from "./Select";
import { Slider } from "./Slider";
import { Sparkline } from "./Sparkline";
import { StatFigure } from "./StatFigure";
import { Statement } from "./Statement";
import { Switch } from "./Switch";
import { Tabs } from "./Tabs";
import { TextInput } from "./TextInput";
import { attachTooltip } from "./Tooltip";
import { TreeNav } from "./TreeNav";
import { fmtSigned } from "./format";
import { ICON_NAMES, type IconName, icon } from "./icons";
import { type Tone, h } from "./types";

/** Deterministic random walk (synthetic sparkline data). */
function walk(seed: number, n: number, drift: number): number[] {
  let s = seed;
  let v = 100;
  const out: number[] = [];
  for (let i = 0; i < n; i += 1) {
    s = (s * 16807) % 2147483647;
    v += ((s / 2147483647) - 0.5 + drift) * 2;
    out.push(v);
  }
  return out;
}

const noop = (): void => undefined;

export function renderKitGallery(root: HTMLElement): () => void {
  const parts: { destroy(): void }[] = [];
  const keep = <T extends { destroy(): void }>(c: T): T => {
    parts.push(c);
    return c;
  };

  const page = h("div", "gallery");
  page.dataset["screen"] = "00";

  // --- app row ------------------------------------------------------------
  const row = h("nav", "gallery__row");
  ["All primitives", "Chrome", "Panels", "Tables", "Controls", "Data marks"].forEach((label, i) => {
    row.append(h("span", `gallery__tab${i === 0 ? " is-active" : ""}`, label));
  });
  row.append(h("span", "gallery__meta", "base.css · tokens.css · Inter, Inter Tight, Unbounded (OFL)"));

  const grid = h("div", "gallery__grid");
  page.append(row, grid);

  const col = (): HTMLElement => {
    const c = h("div", "gallery__col");
    grid.append(c);
    return c;
  };
  const card = (parent: HTMLElement, title: string, suffix: string, fill: boolean): HTMLElement => {
    const sec = h("section", `gallery__card${fill ? " gallery__card--fill" : ""}`);
    const head = h("div", "panel__header");
    const drag = h("span", "panel__drag");
    drag.append(icon("drag", 12));
    const t = h("span", "panel__title", title);
    t.append(document.createTextNode(" "), h("span", "panel__suffix", suffix));
    head.append(drag, t, h("span", "panel__sp"));
    const body = h("div", "gallery__body");
    sec.append(head, body);
    parent.append(sec);
    return body;
  };
  const label = (parent: HTMLElement, text: string): void => {
    parent.append(h("div", "eyebrow gallery__label", text));
  };
  const items = (parent: HTMLElement, ...els: HTMLElement[]): HTMLElement => {
    const r = h("div", "gallery__items");
    r.append(...els);
    parent.append(r);
    return r;
  };
  const chip = (text: string, kind: "code" | "tag" | "status", tone?: Tone, active?: boolean): HTMLElement =>
    keep(
      Chip({
        text,
        kind,
        ...(tone !== undefined ? { tone } : {}),
        ...(active !== undefined ? { active } : {}),
      }),
    ).el;
  const kbd = (text: string): HTMLElement => h("span", "kbd", text);
  /** Numbered anatomy marker (prototype .callout); `inline` sits in the row without a stem. */
  const callout = (n: number, inline = false): HTMLElement => h("span", `gallery__callout${inline ? " gallery__callout--inl" : ""}`, String(n));
  /** Wraps a header part with its numbered callout above it (prototype .cw). */
  const cw = (part: HTMLElement, n: number): HTMLElement => {
    const w = h("span", "gallery__cw");
    w.append(part, callout(n));
    return w;
  };
  const smSelect = (value: string, text: string, mod: "sm" | "bare" = "sm"): HTMLElement => {
    const s = keep(Select({ options: [{ value, label: text }], value, onChange: noop })).el;
    s.classList.add(`ui-select--${mod}`);
    return s;
  };
  const btnIcon = (name: IconName, cls: string): HTMLElement => {
    const b = h("button", cls);
    b.type = "button";
    b.append(icon(name, 12));
    return b;
  };
  const tbtn = (text: string, ic?: IconName, extra = ""): HTMLElement => {
    const b = h("button", `tbtn${extra}`);
    b.type = "button";
    if (ic !== undefined) b.append(icon(ic, 12));
    if (text !== "") b.append(document.createTextNode(text));
    return b;
  };
  const staticMenu = (width: number, entries: ({ label: string; icon?: IconName; key?: string; cls?: string } | "sep" | { section: string })[]): HTMLElement => {
    const frame = h("div", "ui-popover ui-popover--menu gallery__menu");
    frame.style.setProperty("width", `${width}px`);
    const menu = h("div", "ui-menu");
    for (const e of entries) {
      if (e === "sep") {
        menu.append(h("div", "ui-menu__sep"));
        continue;
      }
      if ("section" in e) {
        menu.append(h("div", "ui-menu__label", e.section));
        continue;
      }
      const mi = h("div", `ui-menu__item${e.cls !== undefined ? ` ${e.cls}` : ""}`);
      const slot = h("span", "ui-menu__icon");
      if (e.icon !== undefined) slot.append(icon(e.icon, 12));
      mi.append(slot, h("span", "ui-menu__text", e.label));
      if (e.key !== undefined) mi.append(h("span", "ui-menu__key", e.key));
      menu.append(mi);
    }
    frame.append(menu);
    return frame;
  };

  // --- column 1: panel anatomy + chrome ----------------------------------------
  const c1 = col();
  const anatomy = card(c1, "Panel anatomy", "header 26px, DESIGN §2.4", false);
  anatomy.parentElement?.classList.add("gallery__card--anatomy");
  const anat = h("div", "gallery__block gallery__anatomy");
  const sample = h("section", "panel panel--focused gallery__panel");
  const sh = h("div", "panel__header");
  const sd = h("span", "panel__drag");
  sd.append(icon("drag", 12));
  const sc = h("span", "panel__chip", "BAS");
  const st = h("span", "panel__title gallery__cw", "Broker activity");
  st.append(callout(3));
  const sec = h("span", "panel__sec");
  const secBtn = h("span", "panel__sec-btn");
  secBtn.append(document.createTextNode("WDOZ6 "), h("em", "", "FUT"), icon("chevron-down", 10));
  sec.append(secBtn);
  const link = h("span", "panel__link is-a");
  const fresh = h("span", "freshness-badge");
  fresh.dataset["code"] = "A";
  fresh.style.setProperty("color", "var(--accent)");
  fresh.append(h("span", "freshness-badge__dot"), document.createTextNode("A"));
  const opt = h("span", "panel__opt");
  opt.append(icon("menu", 12), document.createTextNode("Options"));
  sh.append(
    cw(sd, 1),
    cw(sc, 2),
    st,
    h("span", "panel__sp"),
    cw(sec, 4),
    cw(link, 5),
    h("span", "panel__gap"),
    cw(fresh, 6),
    cw(opt, 7),
    cw(btnIcon("maximize", "panel__btn"), 8),
    cw(btnIcon("close", "panel__btn panel__close"), 9),
  );
  const ftabRow = h("div", "panel__ftabs");
  ["Security view", "Market view", "Broker view"].forEach((t, i) => ftabRow.append(h("span", `panel__ftab${i === 0 ? " is-active" : ""}`, t)));
  ftabRow.append(callout(10, true), h("span", "faint gallery__callnote", "function tabs"));
  const toolRow = keep(
    PanelToolbar({
      left: [h("span", "faint", "Exchange"), smSelect("b3", "Brazil (B3)"), h("span", "faint", "Filter"), smSelect("all", "All")],
      right: [callout(11, true), h("span", "faint", "tool row")],
    }),
  ).el;
  toolRow.classList.add("gallery__toolrow");
  sample.append(sh, ftabRow, toolRow);
  anat.append(sample);
  anatomy.append(anat);
  const legend = h("div", "gallery__legend");
  [
    "Drag handle",
    "Code chip",
    "Function title",
    "Security selector",
    "Link group",
    "Freshness",
    "Options",
    "Maximize",
    "Close",
    "Function tabs 22px",
    "Tool row 24px",
  ].forEach((t, i) => {
    const li = h("span", "gallery__legend-item");
    li.append(h("b", "", String(i + 1)), document.createTextNode(t));
    legend.append(li);
  });
  anatomy.append(legend);
  label(anatomy, "Canvas · 8px snap · overlap · focus");
  const canvas = h("div", "gallery__canvas");
  const mini = (code: string, title: string, cls: string, link: string): HTMLElement => {
    const p = h("section", `panel ${cls}`);
    const hd = h("div", "panel__header");
    const dg = h("span", "panel__drag");
    dg.append(icon("drag", 12));
    hd.append(dg, h("span", "panel__chip", code), h("span", "panel__title", title), h("span", "panel__sp"), h("span", `panel__link is-${link}`), btnIcon("close", "panel__btn panel__close"));
    p.append(hd);
    return p;
  };
  const news = mini("N", "News", "gallery__mini gallery__mini--a", "b");
  news.append(keep(Statement({ lead: "Waiting for stories.", rest: "Headlines for the linked security appear here.", size: "sm" })).el);
  const graph = mini("G", "Graph", "panel--focused gallery__mini gallery__mini--b", "a");
  graph.append(keep(Sparkline({ values: walk(21, 60, 0.12), width: 196, height: 60, tone: "accent", area: true })).el);
  canvas.append(h("div", "gallery__ghost"), news, graph);
  anatomy.append(canvas);

  const chrome = card(c1, "Chrome", "titlebar, toolbar, status bar", true);
  label(chrome, "Launchpad toolbar 28px");
  const tb = h("div", "lp-toolbar gallery__frame");
  const undo = tbtn("", "undo", " icon");
  const redo = tbtn("", "redo", " icon disabled");
  const right = h("div", "tb-right");
  right.append(h("span", "count", "9 panels"));
  const screens = tbtn("Screens", "layout");
  screens.append(icon("chevron-down", 10));
  const pageBtn = tbtn("Page 1");
  pageBtn.append(icon("chevron-down", 10));
  tb.append(
    tbtn("Save screen", "save"),
    screens,
    h("span", "vsep"),
    tbtn("Add component", "plus", " add"),
    h("span", "vsep"),
    undo,
    redo,
    h("span", "vsep"),
    pageBtn,
    tbtn("", "lock", " icon"),
    tbtn("", "snap", " icon on"),
    right,
  );
  chrome.append(tb);

  label(chrome, "Workspace tabs · window controls");
  const tabsRow = h("div", "gallery__frame gallery__tabsrow");
  const tabs = h("div", "tabs");
  const mkTab = (title: string, active: boolean, lead?: HTMLElement): HTMLElement => {
    const t = h("div", `tab${active ? " active" : ""}`);
    if (lead !== undefined) t.append(lead);
    const x = h("span", "tab-x");
    x.append(icon("close", 10));
    t.append(h("span", "tab-title", title), x);
    return t;
  };
  tabs.append(
    mkTab("Launchpad: Credit PM", true, h("span", "dot live")),
    mkTab("Macro", false),
    mkTab("Brazil", false, h("span", "panel__chip", "BR")),
    btnIcon("plus", "tab-add"),
  );
  const winctl = h("div", "winctl");
  winctl.append(btnIcon("minimize", "winctl__btn"), btnIcon("restore", "winctl__btn"), btnIcon("close", "winctl__btn close is-hover"));
  tabsRow.append(tabs, h("span", "grow"), winctl);
  chrome.append(tabsRow);

  label(chrome, "Command line · focus");
  const cmdWrap = h("div", "gallery__block");
  const cmd = h("div", "cmdline gallery__cmdline is-focus");
  cmd.append(icon("search", 12), h("span", "strong", "PETR4 B3 EQ DES"), h("span", "cmdline__ph"), kbd("Enter"));
  cmdWrap.append(cmd);
  chrome.append(cmdWrap);

  label(chrome, "Status bar 20px");
  const sb = h("div", "statusbar gallery__frame");
  const seg = (...nodes: (Node | string)[]): HTMLElement => {
    const s = h("span", "seg-i");
    s.append(...nodes);
    return s;
  };
  sb.append(
    seg(h("b", "", "9"), " panels"),
    seg("Layout ", h("b", "", "16:9 notebook")),
    seg(h("span", "dot live"), "DataHub ", h("b", "", "1,284"), " upd/s"),
    seg("Mem ", h("b", "", "612 MB")),
    h("span", "sp"),
    h("span", "seg-i err", "10:41 B3 feed reconnected"),
  );
  chrome.append(sb);

  label(chrome, "Screens ▾ menu · page menu");
  const menus = h("div", "gallery__items gallery__items--top");
  menus.append(
    staticMenu(236, [
      { section: "Saved screens" },
      { label: "Launchpad: Credit PM", icon: "check", key: "9 panels", cls: "is-on" },
      { label: "Macro morning", icon: "layout", key: "7" },
      { label: "Brazil rates & FX", icon: "layout", key: "11", cls: "is-hover" },
      { label: "Crypto night desk", icon: "layout", key: "6" },
      "sep",
      { label: "Save as…", icon: "save", key: "Ctrl S" },
      { label: "Preset: 32:9 ultrawide", icon: "desktop" },
    ]),
    staticMenu(186, [
      { section: "Pages" },
      { label: "Page 1", key: "Ctrl 1", cls: "is-on" },
      { label: "Page 2", key: "Ctrl 2" },
      { label: "Page 3", key: "Ctrl 3" },
      "sep",
      { label: "New page", icon: "plus" },
    ]),
  );
  chrome.append(menus);

  // --- column 2: data ----------------------------------------------------------
  const c2 = col();
  const data = card(c2, "Data", "tables, lists, stats, statements", true);
  label(data, "Dense hairline table · group rows · selection · sticky header · inline ± bars");
  interface Cmdty {
    readonly group: string;
    readonly name: string;
    readonly price: number;
    readonly chg: number;
    readonly pct: number;
    readonly seed: number;
  }
  const rows: Cmdty[] = [
    { group: "Energy", name: "WTI crude", price: 63.41, chg: -0.58, pct: -0.91, seed: 11 },
    { group: "Energy", name: "Brent crude", price: 67.12, chg: -0.59, pct: -0.87, seed: 12 },
    { group: "Energy", name: "Natural gas HH", price: 4.124, chg: 0.061, pct: 1.5, seed: 13 },
    { group: "Metals", name: "Gold", price: 2391.4, chg: 12.8, pct: 0.54, seed: 14 },
    { group: "Metals", name: "Copper", price: 4.512, chg: -0.021, pct: -0.46, seed: 15 },
  ];
  const tone = (v: number): Tone => (v > 0 ? "up" : v < 0 ? "down" : "neutral");
  const table = keep(
    DataTable<Cmdty>({
      columns: [
        { id: "name", header: "Commodity", value: (r) => r.name },
        {
          id: "spark",
          header: "2D",
          width: "56px",
          value: () => null,
          render: (r) => keep(Sparkline({ values: walk(r.seed, 40, r.pct > 0 ? 0.08 : -0.08), width: 48, height: 14, tone: tone(r.pct) })).el,
        },
        { id: "price", header: "Price", align: "right", width: "77px", value: (r) => r.price },
        { id: "chg", header: "Net chg", align: "right", width: "74px", value: (r) => r.chg, tone: (r) => tone(r.chg) },
        { id: "pct", header: "%Chg", align: "right", width: "63px", value: (r) => `${r.pct > 0 ? "+" : ""}${r.pct.toFixed(2)}%`, tone: (r) => tone(r.pct) },
        {
          id: "move",
          header: "Move",
          width: "90px",
          value: () => null,
          render: (r) => keep(InlineBar({ value: r.pct, min: -2, max: 2, diverging: true, tone: tone(r.pct) })).el,
        },
      ],
      rows,
      rowKey: (r) => r.name,
      groupBy: (r) => r.group,
      sort: { columnId: "price", dir: "desc" },
      selectedKey: "Brent crude",
    }),
  );
  data.append(table.el);

  label(data, "Compact variant .xs (18px rows, 11px)");
  interface Flow {
    readonly ticker: string;
    readonly last: number;
    readonly pct: number;
    readonly vol: string;
    readonly flow: number;
  }
  const flows: Flow[] = [
    { ticker: "PETR4", last: 38.12, pct: 1.42, vol: "41.2M", flow: 72 },
    { ticker: "VALE3", last: 61.4, pct: -0.86, vol: "28.9M", flow: -44 },
    { ticker: "ITUB4", last: 39.85, pct: 0.21, vol: "22.4M", flow: 18 },
  ];
  const xs = keep(
    DataTable<Flow>({
      size: "xs",
      columns: [
        { id: "ticker", header: "Ticker", value: (r) => r.ticker },
        { id: "last", header: "Last", align: "right", width: "51px", value: (r) => r.last.toFixed(2) },
        { id: "pct", header: "%Chg", align: "right", width: "63px", value: (r) => `${fmtSigned(r.pct)}%`, tone: (r) => tone(r.pct) },
        { id: "vol", header: "Vol", align: "right", width: "54px", value: (r) => r.vol },
        {
          id: "flow",
          header: "Net flow",
          width: "110px",
          value: () => null,
          render: (r) => keep(InlineBar({ value: Math.abs(r.flow), min: 0, max: 100, tone: tone(r.flow) })).el,
        },
      ],
      rows: flows,
      rowKey: (r) => r.ticker,
    }),
  );
  data.append(xs.el);

  label(data, "Heat cells (7-step diverging ramp)");
  const heat = h("div", "gallery__heat");
  for (const v of [-3, -2, -1, 0, 1, 2, 3]) {
    heat.append(keep(HeatCell({ value: v, scale: 3, text: v === 0 ? "0" : `${v > 0 ? "+" : ""}${v}%` })).el);
  }
  data.append(heat);

  const pair = h("div", "gallery__pair");
  const kvCol = h("div", "grow");
  kvCol.append(h("div", "eyebrow gallery__label gallery__label--flat", "Key / value list"));
  kvCol.append(
    keep(
      KeyValue({
        groups: [
          {
            rows: [
              { key: "Market cap", value: "BRL 512.4B" },
              { key: "P/E (NTM)", value: "4.9x" },
              { key: "Dividend yield", value: "11.8%", tone: "up" },
              { key: "Beta (2Y vs IBOV)", value: "1.12" },
              { key: "52W range", value: "29.81 – 42.60" },
            ],
          },
        ],
      }),
    ).el,
  );
  const statCol = h("div", "grow");
  statCol.append(h("div", "eyebrow gallery__label gallery__label--flat", "Stat figures · Inter Tight 300"));
  statCol.append(keep(StatFigure({ label: "Total active risk", value: "3.42", unit: "%", delta: { value: "+0.18", tone: "down" }, size: "h2" })).el);
  const stats = h("div", "gallery__items gallery__items--flush");
  stats.append(
    keep(StatFigure({ label: "Return", value: "12.84", unit: "%", size: "h3" })).el,
    keep(StatFigure({ label: "Sharpe", value: "1.37", delta: { value: "+0.12", tone: "up" }, size: "h3" })).el,
  );
  statCol.append(stats);
  pair.append(kvCol, statCol);
  data.append(pair);

  label(data, "Statements");
  const statements = h("div", "gallery__block gallery__stack");
  statements.append(
    keep(Statement({ lead: "No positions yet.", rest: "Import a portfolio or add securities with the command line." })).el,
    keep(Statement({ lead: "Feed delayed.", rest: "B3 quotes are 15 minutes behind; live data resumes when the session reconnects.", size: "sm" })).el,
  );
  data.append(statements);

  label(data, "Empty panel");
  const empty = h("section", "panel gallery__empty");
  const eh = h("div", "panel__header");
  const ed = h("span", "panel__drag");
  ed.append(icon("drag", 12));
  const esec = h("span", "panel__sec is-empty");
  const esb = h("span", "panel__sec-btn", "Portfolio");
  esb.append(icon("chevron-down", 10));
  esec.append(esb);
  const eopt = h("span", "panel__opt");
  eopt.append(icon("menu", 12), document.createTextNode("Options"));
  eh.append(ed, h("span", "panel__chip", "PORT"), h("span", "panel__title", "Portfolio"), h("span", "panel__sp"), esec, h("span", "panel__link"), h("span", "panel__gap"), eopt, btnIcon("maximize", "panel__btn"), btnIcon("close", "panel__btn panel__close"));
  const eb = h("div", "gallery__empty-body");
  eb.append(
    keep(Statement({ lead: "No positions yet.", rest: "Import a portfolio or add securities with the command line." })).el,
  );
  const ebtns = h("div", "gallery__items gallery__items--flush");
  ebtns.append(
    keep(Button({ label: "Import CSV", variant: "primary", size: "sm", onClick: noop })).el,
    keep(Button({ label: "Add security", icon: "plus", variant: "glass", size: "sm", onClick: noop })).el,
    kbd("Ctrl K"),
  );
  eb.append(ebtns);
  empty.append(eh, eb);
  const emptyWrap = h("div", "gallery__block");
  emptyWrap.append(empty);
  data.append(emptyWrap);

  // --- column 3: controls ----------------------------------------------------
  const c3 = col();
  const ctl = card(c3, "Controls", "buttons, inputs, choices, chips", true);
  label(ctl, "Buttons · primary / glass / ghost / outline / disabled");
  items(
    ctl,
    keep(Button({ label: "Run backtest", variant: "primary", onClick: noop })).el,
    keep(Button({ label: "Save screen", variant: "glass", onClick: noop })).el,
    keep(Button({ label: "Cancel", variant: "ghost", onClick: noop })).el,
    keep(Button({ label: "Export", variant: "outline", onClick: noop })).el,
    keep(Button({ label: "Disabled", variant: "glass", disabled: true, onClick: noop })).el,
  );
  items(
    ctl,
    keep(Button({ label: "Add", icon: "plus", variant: "glass", size: "sm", onClick: noop })).el,
    keep(Button({ label: "Refresh", icon: "refresh", variant: "ghost", size: "sm", onClick: noop })).el,
    keep(Button({ icon: "gear", iconOnly: true, variant: "ghost", title: "Settings", onClick: noop })).el,
    keep(Button({ icon: "more", iconOnly: true, variant: "glass", title: "More", onClick: noop })).el,
    keep(Button({ label: "Ask Sentinel", icon: "ai", variant: "accent", size: "sm", onClick: noop })).el,
    keep(Button({ label: "Open function", variant: "primary", size: "lg", onClick: noop })).el,
  );
  label(ctl, "Inputs · default / focus / error · selects");
  const in1 = keep(TextInput({ value: "", placeholder: "Ticker or name" }));
  const in2 = keep(TextInput({ value: "NVDA US EQ" }));
  in2.el.classList.add("is-focus");
  const in3 = keep(TextInput({ value: "12/32/26", kind: "date", invalid: true }));
  in1.el.classList.add("gallery__w150");
  in2.el.classList.add("gallery__w150");
  in3.el.classList.add("gallery__w90");
  items(ctl, in1.el, in2.el, in3.el);
  const year = keep(Select({ options: [{ value: "1Y", label: "1 Year" }], value: "1Y", onChange: noop })).el;
  const reg = keep(Select({ options: [{ value: "reg", label: "Regression" }], value: "reg", onChange: noop })).el;
  year.classList.add("gallery__w120");
  reg.classList.add("gallery__w120");
  const windowField = h("span", "gallery__field");
  const windowInput = keep(TextInput({ value: "120", kind: "number", size: "sm", label: "Window" })).el;
  windowInput.classList.add("gallery__w46");
  windowField.append(h("span", "faint", "Window"), windowInput);
  items(ctl, year, reg, smSelect("10D", "10D"), windowField, smSelect("USD", "USD", "bare")).classList.add("gallery__inputs");
  label(ctl, "Segmented · checkbox · radio · switch");
  items(
    ctl,
    keep(
      Segmented({
        items: ["1D", "5D", "1M", "6M", "YTD", "1Y", "5Y"].map((x) => ({ id: x, label: x })),
        activeId: "5D",
        onSelect: noop,
      }),
    ).el,
    keep(Segmented({ items: [{ id: "c", label: "Chart" }, { id: "t", label: "Table" }], activeId: "c", size: "sm", onSelect: noop })).el,
  );
  items(
    ctl,
    keep(Checkbox({ checked: true, label: "Regression", onChange: noop })).el,
    keep(Checkbox({ checked: false, label: "Volatility", onChange: noop })).el,
    keep(Checkbox({ checked: false, indeterminate: true, label: "Sectors (7/11)", onChange: noop })).el,
    keep(Radio({ items: [{ value: "p", label: "Performance" }, { value: "a", label: "Average" }], value: "p", onChange: noop })).el,
    keep(Switch({ on: true, label: "Snap", onChange: noop })).el,
    keep(Switch({ on: false, label: "Lock", onChange: noop })).el,
  );
  label(ctl, "Code chips (Unbounded) · tags · keys");
  items(
    ctl,
    chip("EQ", "code"),
    chip("DES", "code"),
    chip("WEI", "code"),
    chip("AI", "code", "accent"),
    chip("BUY", "code", "up"),
    chip("SELL", "code", "down"),
    chip("CHECK", "code", "warn"),
    chip("PORT", "status"),
  );
  items(ctl, chip("Energy", "tag", undefined, true), chip("Owner: me", "tag"), chip("Tag: thesis", "tag"), kbd("Ctrl K"), kbd("F1"), kbd("Esc Esc"));
  label(ctl, "Freshness badges (D5) · demo tag");
  const badge = (code: string, token: string): HTMLElement => {
    const b = h("span", "freshness-badge");
    b.dataset["code"] = code;
    b.style.setProperty("color", `var(${token})`);
    b.append(h("span", "freshness-badge__dot"), document.createTextNode(code));
    return b;
  };
  const pairOf = (...nodes: (Node | string)[]): HTMLElement => {
    const s = h("span", "gallery__pairs");
    s.append(...nodes);
    return s;
  };
  items(
    ctl,
    pairOf(badge("A", "--accent"), h("span", "faint", "live <60s")),
    pairOf(badge("L", "--text-muted"), h("span", "faint", "delayed 1–20m")),
    pairOf(badge("S", "--warn"), badge("STALE", "--warn")),
    pairOf(badge("*", "--warn"), h("span", "faint", "end of day")),
    keep(DemoBadge()).el,
  );
  label(ctl, "Menu · tooltip");
  const mrow = h("div", "gallery__items gallery__items--top");
  mrow.append(
    staticMenu(220, [
      { section: "Export" },
      { label: "Export as CSV", icon: "export", key: "Ctrl E" },
      { label: "Export as PNG", icon: "export" },
      "sep",
      { label: "Show sparklines", icon: "check", cls: "is-on" },
      { label: "Settings…", icon: "gear", cls: "is-hover" },
      { label: "Detach to new window", icon: "detach" },
      { label: "Unlink group", icon: "link", cls: "is-disabled" },
      "sep",
      { label: "Help", icon: "doc", key: "F1" },
      { label: "Close panel", icon: "close", key: "Esc Esc", cls: "is-danger" },
    ]),
  );
  // Static samples of the kit tooltip (plain text, as attachTooltip renders it; the prototype's rich
  // cards are a recorded deviation).
  const tips = h("div", "gallery__tips");
  tips.append(
    h("div", "ui-tooltip is-static", "Ethereum Classic · ETC CRYPTO. Click to open all quotes (QM); drag to load the ticker into a panel."),
    h("div", "ui-tooltip is-static", "AI extracted: “Net revenue rose 14% year on year” · 10-Q p.12 · auto_extracted"),
  );
  mrow.append(tips);
  ctl.append(mrow);
  label(ctl, "Function tab row 22px · tool row 24px");
  const ftFrame = h("div", "gallery__frame gallery__ftframe");
  const ftRow = h("div", "gallery__ftrow");
  const ftExport = h("span", "ui-tabs__tab gallery__ftexport");
  ftExport.append(icon("export", 10));
  ftRow.append(
    keep(
      Tabs({
        items: ["Vol table", "3D surface", "Term", "Skew", "Dividends", "Prices"].map((x) => ({ id: x, label: x })),
        activeId: "3D surface",
        size: "function",
        onSelect: noop,
      }),
    ).el,
    ftExport,
  );
  const sized = (el: HTMLElement, cls: string): HTMLElement => {
    el.classList.add(cls);
    return el;
  };
  ftFrame.append(
    ftRow,
    keep(
      PanelToolbar({
        left: [
          h("span", "faint", "Period"),
          smSelect("1Y", "1 Year"),
          // The prototype's Regression checkbox is left out: the ISO dates are wider than the prototype's
          // MM/DD/YY, and the checkbox already appears in the choices row above.
          h("span", "faint", "Window"),
          sized(keep(TextInput({ value: "120", kind: "number", size: "sm", label: "Window" })).el, "gallery__w46"),
          sized(keep(TextInput({ value: "2026-12-01", kind: "date", size: "sm", label: "From" })).el, "gallery__wdate"),
          h("span", "faint", "–"),
          sized(keep(TextInput({ value: "2026-12-07", kind: "date", size: "sm", label: "To" })).el, "gallery__wdate"),
          keep(Button({ label: "Set", variant: "glass", size: "sm", onClick: noop })).el,
        ],
      }),
    ).el,
  );
  const ftWrap = h("div", "gallery__block");
  ftWrap.append(ftFrame);
  ctl.append(ftWrap);
  label(ctl, "Command palette (Ctrl K)");
  const pal = h("div", "command-bar gallery__palette");
  const ph = h("div", "command-bar__head");
  ph.append(icon("search", 12), h("span", "strong", "nvda g"), h("span", "grow"), h("span", "command-bar__count", "3 results"));
  const pl = h("ul", "command-bar__list");
  [
    ["G", "Graph", "NVDA US EQ · price chart with studies", true],
    ["GIP", "Intraday graph", "NVDA US EQ", false],
    ["GV", "Volume graph", "NVDA US EQ", false],
  ].forEach(([code, title, meta, sel]) => {
    const li = h("li", "command-bar__item");
    li.setAttribute("aria-selected", sel === true ? "true" : "false");
    li.append(h("span", "command-bar__code", String(code)), h("span", "command-bar__label", String(title)), h("span", "command-bar__meta", String(meta)));
    if (sel === true) li.append(h("span", "grow"), h("span", "faint", "Enter"));
    pl.append(li);
  });
  pal.append(ph, pl);
  const palWrap = h("div", "gallery__block");
  palWrap.append(pal);
  ctl.append(palWrap);

  // --- column 4: marks ---------------------------------------------------------
  const c4 = col();
  const marks = card(c4, "Marks", "charts, palette, icons, type", true);
  label(marks, "Up / down · sparklines · inline bars");
  items(
    marks,
    h("span", "up", "+1.42%"),
    h("span", "down", "−0.86%"),
    h("span", "flat", "0.00%"),
    keep(Sparkline({ values: walk(3, 60, 0.1), width: 70, height: 16, tone: "up", area: true })).el,
    keep(Sparkline({ values: walk(5, 60, -0.1), width: 70, height: 16, tone: "down", area: true })).el,
    keep(Sparkline({ values: walk(7, 60, 0.05), width: 70, height: 16, tone: "accent" })).el,
  );
  const bars = items(marks);
  for (const [v, t] of [
    [70, "up"],
    [-40, "down"],
    [55, "accent"],
  ] as const) {
    const w = h("span", "gallery__bar");
    w.append(keep(InlineBar({ value: v, min: -100, max: 100, tone: t })).el);
    bars.append(w);
  }
  label(marks, "Series palette · link groups");
  const series = items(marks);
  for (let i = 1; i <= 8; i += 1) {
    const sw = h("span", "gallery__swatch");
    sw.style.setProperty("background", `var(--series-${i})`);
    series.append(pairOf(sw, h("span", "faint", `s${i}`)));
  }
  const links = items(marks);
  for (const g of ["a", "b", "c", "d"]) {
    links.append(pairOf(h("span", `panel__link is-${g}`), h("span", "faint", `Group ${g.toUpperCase()}`)));
  }
  label(marks, "Icons 12px");
  const icons = h("div", "gallery__icons");
  for (const name of ICON_NAMES) {
    const cell = h("span", "gallery__icon");
    cell.dataset["icon"] = name;
    cell.append(icon(name, 12));
    keep({ destroy: attachTooltip(cell, name) });
    icons.append(cell);
  }
  marks.append(icons);
  label(marks, "Type scale");
  const type1 = h("div", "gallery__type");
  type1.append(h("span", "gallery__fig gallery__fig--h1", "158,412"), h("span", "gallery__fig gallery__fig--h2", "6,912.48"), h("span", "gallery__fig gallery__fig--h3", "+0.75%"));
  const type2 = h("div", "gallery__type");
  type2.append(
    h("span", "gallery__t-title", "Panel title 13"),
    h("span", "gallery__t-ui", "Input 12.5"),
    h("span", "", "Data 12"),
    h("span", "eyebrow", "Label 11"),
    h("span", "gallery__t-micro", "Micro 10"),
    chip("CHIP", "code"),
  );
  marks.append(type1, type2);
  // Kit components prototype 00 does not draw (owner decision 30.v8: Slider and TreeNav only).
  label(marks, "Slider · tree");
  const sliderTree = h("div", "gallery__items gallery__items--top");
  const slider = keep(Slider({ value: 60, min: 0, max: 100, step: 5, label: "Opacity", format: (v) => `${v}%`, onChange: noop })).el;
  slider.classList.add("gallery__slider");
  const tree = keep(
    TreeNav({
      sections: [
        { id: "eq", label: "Equities", items: [{ id: "br", label: "Brazil" }, { id: "us", label: "United States" }] },
        { id: "rates", label: "Rates", collapsed: true, items: [{ id: "di", label: "DI futures" }] },
      ],
      activeId: "br",
      onSelect: noop,
    }),
  ).el;
  tree.classList.add("gallery__tree");
  sliderTree.append(slider, tree);
  marks.append(sliderTree);

  root.append(page);

  return () => {
    for (const p of parts.splice(0)) p.destroy();
    page.remove();
  };
}
