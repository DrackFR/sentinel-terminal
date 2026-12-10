// Company pack (batch M): one generic panel for FDMT, COMP, SEGM, OWNN, MGMT, INS, FHLD, RELS, IDS, CNPJ and the
// CVM section of HDS. The panel asks `company.data` for its kind, symbols and options, then draws the host's
// facts, notes and tables (column formats come from the host); OWNN adds a layered graph of the network.
// While the host is still fetching it asks again shortly; afterwards every ten minutes.
import { DataTable, KeyValue, Segmented, type Column } from "../../ui";
import { DASH, fmtCompact, fmtNumber, fmtPct, toneOf } from "../../ui/format";
import type { WidgetMountContext } from "../../registry/contracts";
import { getLogger } from "../../telemetry/logger";
import { createMonitorFrame, reasonText } from "../monitors/shared/panel";
import { errorCode, errorText } from "../nav/api";
import { companyChart } from "./charts";
import { rowObjects, type CompanyAnswer, type CompanyApi, type CompanyCell, type CompanyColumn, type CompanyKind, type CompanyTable } from "./api";

const log = getLogger("widgets.company");

export const POLL_MS = 600_000;
export const REFRESH_POLL_MS = 2_000;

export interface Choice {
  readonly param: string;
  readonly label: string;
  readonly options: readonly { value: string; label: string }[];
  readonly initial: string;
}

export interface Field {
  readonly param: string;
  readonly label: string;
  readonly placeholder: string;
}

/** Extra controls above the view (EST's entry form); `select` gets the row the user picks in a table. */
export interface PanelAddon {
  readonly el: HTMLElement;
  select?(table: string, row: Record<string, CompanyCell>): void;
  destroy(): void;
}

export interface PanelHooks {
  /** The symbol in the box (upper case), or "". */
  ticker(): string;
  reload(): void;
}

export interface CompanySpec {
  readonly kind: CompanyKind;
  readonly noun: string;
  /** What the symbol box takes: one B3 ticker, several tickers, a ticker or CNPJ. */
  readonly input: "one" | "many" | "id";
  /** Modes (`params.mode`); a mode listed in `noSymbol` needs no symbol. */
  readonly modes?: readonly { id: string; label: string }[];
  readonly noSymbol?: readonly string[];
  /** A free-text parameter shown in a given mode (SEGM `activity`). */
  readonly textParam?: { readonly param: string; readonly label: string; readonly mode: string; readonly placeholder: string };
  readonly choices?: readonly Choice[];
  /** Free-text overrides always shown (batch O: `wacc`, `g`, growth paths…); empty boxes are not sent. */
  readonly fields?: readonly Field[];
  /** Uses the brapi key (statements point to Settings → Keys). */
  readonly brapi?: boolean;
  readonly placeholder: string;
}

export interface CompanyPanel {
  unmount(): void;
  setVisible(visible: boolean): void;
}

function h<K extends keyof HTMLElementTagNameMap>(tag: K, className = "", ...children: (string | Node)[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  if (className !== "") el.className = className;
  if (children.length > 0) el.append(...children);
  return el;
}

/** The ticker of a panel's linked security (`PETR4 B3` → `PETR4`). */
export function tickerOf(symbolDisplay: string | undefined): string {
  return (symbolDisplay ?? "").trim().split(/\s+/)[0]?.toUpperCase() ?? "";
}

/** Splits the symbol box into upper-case symbols (spaces or commas). */
export function symbolsOf(text: string): string[] {
  return text
    .split(/[\s,;]+/)
    .map((s) => s.trim().toUpperCase().replace(/[^A-Z0-9.-]/g, ""))
    .filter((s) => s !== "")
    .slice(0, 20);
}

/** A cell as text in its column's format (`—` when empty). */
export function formatCell(v: CompanyCell, format: CompanyColumn["format"]): string {
  if (v === null || v === undefined) return DASH;
  if (typeof v === "boolean") return v ? "Yes" : "No";
  if (typeof v === "string") return v;
  switch (format) {
    case "money":
      return fmtCompact(v);
    case "pct":
      return fmtPct(v * 100, 2);
    case "mult":
      return `${fmtNumber(v, { dp: 2 })}x`;
    case "int":
      return fmtNumber(v, { dp: 0 });
    case "num":
      return Math.abs(v) >= 1e6 ? fmtCompact(v) : fmtNumber(v, { dp: 2 });
    default:
      return String(v);
  }
}

/** Signed columns (growth, change, net, premium) get a tone. */
function signed(key: string): boolean {
  return /growth|change|net|premium|vs_on/.test(key);
}

/** The panel's statement for an answer with nothing to show, or null while the host fetches. */
export function statementOf(spec: Pick<CompanySpec, "noun" | "brapi">, a: CompanyAnswer): { lead: string; rest: string } | null {
  const reason = a.source.reason;
  if (a.tables.length > 0 || a.facts.length > 0) return null;
  if (a.refreshing || a.source.state === "pending" || reason === "NOT_KNOWN_AS_OF") return null;
  switch (reason) {
    case "MISSING_CREDENTIAL":
      return spec.brapi === true
        ? { lead: `${spec.noun} needs a brapi key.`, rest: "Add your brapi key in Settings → Keys (brapi Pro covers insiders and revenue sources)." }
        : { lead: `${spec.noun} needs a key.`, rest: "Add the source's key in Settings → Keys." };
    case "VAULT_LOCKED":
      return { lead: `${spec.noun}: the vault is locked.`, rest: "Unlock the vault to use your keys." };
    case "INVALID_CREDENTIAL":
      return { lead: `${spec.noun}: the key was refused.`, rest: "Check the brapi key in Settings → Keys." };
    case "PROVIDER_PLAN_UNSUPPORTED":
      return { lead: `${spec.noun} is not in your plan.`, rest: "brapi serves this view on its paid plans only." };
    case "IDENTITY_MISMATCH":
      return { lead: `${spec.noun}: no single issuer.`, rest: "CVM's register lists no single company with this ticker on B3." };
    default:
      return { lead: `${spec.noun} is unavailable.`, rest: `The source answered: ${reasonText(reason)}. The panel asks again on its own.` };
  }
}

type Row = Record<string, CompanyCell> & { readonly __k: string };

/** A host table drawn as a sortable data table (shared with the portfolio pack). */
export function tableOf(t: CompanyTable, onPick?: (row: Record<string, CompanyCell>) => void): { el: HTMLElement; destroy(): void } {
  const rows: Row[] = rowObjects(t).map((r, i) => ({ ...r, __k: String(i) }));
  const columns: Column<Row>[] = t.columns.map((c) => {
    const right = c.format !== "text" && c.format !== "date";
    const col: Column<Row> = {
      id: c.key,
      header: c.label,
      align: right ? "right" : "left",
      value: (r) => {
        const v = r[c.key] ?? null;
        if (typeof v === "boolean") return v ? 1 : 0;
        if (typeof v === "number") return v;
        return v === null ? null : formatCell(v, c.format);
      },
      render: (r) => h("span", "", formatCell(r[c.key] ?? null, c.format)),
    };
    if (c.format !== "text" && signed(c.key)) {
      col.tone = (r) => {
        const v = r[c.key];
        return toneOf(typeof v === "number" ? v : null);
      };
    }
    return col;
  });
  let sort: { columnId: string; dir: "asc" | "desc" } | undefined;
  const sorted = (): Row[] => {
    if (sort === undefined) return rows;
    const col = columns.find((c) => c.id === sort?.columnId);
    if (col === undefined) return rows;
    const s = sort;
    return [...rows].sort((a, b) => {
      const x = col.value(a);
      const y = col.value(b);
      if (x === null) return 1;
      if (y === null) return -1;
      const c = typeof x === "number" && typeof y === "number" ? x - y : String(x).localeCompare(String(y));
      return s.dir === "asc" ? c : -c;
    });
  };
  const table = DataTable<Row>({
    columns,
    rows,
    rowKey: (r) => r.__k,
    size: "xs",
    ...(onPick === undefined
      ? {}
      : {
          onSelect: (key: string) => {
            const r = rows.find((x) => x.__k === key);
            if (r !== undefined) onPick(r);
          },
        }),
    onSort: (s) => {
      sort = s;
      table.update({ rows: sorted(), sort: s });
    },
  });
  const wrap = h("section", "co-block");
  wrap.append(h("div", "co-block__title", `${t.title} (${t.rows.length})`), table.el);
  return { el: wrap, destroy: () => table.destroy() };
}

const SVG = "http://www.w3.org/2000/svg";

/** OWNN: participants in columns by level (holders left, holdings right), links as lines. */
export function ownershipGraph(nodes: CompanyTable, edges: CompanyTable): SVGSVGElement | null {
  const ns = rowObjects(nodes).filter((n) => typeof n["level"] === "number");
  if (ns.length === 0 || ns.length > 120) return null;
  const levels = [...new Set(ns.map((n) => n["level"] as number))].sort((a, b) => a - b);
  const colW = 190;
  const rowH = 26;
  const byLevel = new Map<number, Record<string, CompanyCell>[]>();
  for (const n of ns) {
    const l = n["level"] as number;
    byLevel.set(l, [...(byLevel.get(l) ?? []), n]);
  }
  const tallest = Math.max(...[...byLevel.values()].map((v) => v.length));
  const width = levels.length * colW;
  const height = tallest * rowH + 10;
  const pos = new Map<string, { x: number; y: number }>();
  levels.forEach((l, i) => {
    const col = byLevel.get(l) ?? [];
    const top = (height - col.length * rowH) / 2;
    col.forEach((n, j) => pos.set(String(n["id"]), { x: i * colW + 8, y: top + j * rowH + rowH / 2 }));
  });
  const svg = document.createElementNS(SVG, "svg");
  svg.setAttribute("class", "co-graph");
  svg.setAttribute("viewBox", `0 0 ${width} ${height}`);
  svg.setAttribute("width", String(width));
  svg.setAttribute("height", String(height));
  for (const e of rowObjects(edges)) {
    const a = pos.get(String(e["from"]));
    const b = pos.get(String(e["to"]));
    if (a === undefined || b === undefined) continue;
    const line = document.createElementNS(SVG, "line");
    line.setAttribute("x1", String(a.x + colW - 30));
    line.setAttribute("y1", String(a.y));
    line.setAttribute("x2", String(b.x));
    line.setAttribute("y2", String(b.y));
    line.setAttribute("class", e["controller"] === true ? "co-graph__edge co-graph__edge--ctl" : "co-graph__edge");
    const title = document.createElementNS(SVG, "title");
    const pct = typeof e["total_pct"] === "number" ? fmtPct((e["total_pct"] as number) * 100, 1) : DASH;
    title.textContent = `${String(e["from_name"] ?? e["from"])} → ${String(e["to_name"] ?? e["to"])}: ${pct}`;
    line.append(title);
    svg.append(line);
  }
  for (const n of ns) {
    const p = pos.get(String(n["id"]));
    if (p === undefined) continue;
    const text = document.createElementNS(SVG, "text");
    text.setAttribute("x", String(p.x));
    text.setAttribute("y", String(p.y + 4));
    text.setAttribute("class", n["root"] === true ? "co-graph__node co-graph__node--root" : "co-graph__node");
    const name = String(n["symbol"] ?? n["name"] ?? n["id"]);
    text.textContent = name.length > 24 ? `${name.slice(0, 23)}…` : name;
    const title = document.createElementNS(SVG, "title");
    title.textContent = `${String(n["name"] ?? "")} · ${String(n["kind"] ?? "")}`;
    text.append(title);
    svg.append(text);
  }
  return svg;
}

/** Mounts a company panel of `spec`. `opts.symbol` overrides the linked security (the HDS section). */
export function mountCompanyWith(
  container: HTMLElement,
  ctx: WidgetMountContext,
  api: CompanyApi,
  spec: CompanySpec,
  opts: { now?: () => number; symbol?: string; embedded?: boolean; addon?: (hooks: PanelHooks) => PanelAddon } = {},
): CompanyPanel {
  const now = opts.now ?? Date.now;
  const frame = createMonitorFrame(container, ctx, { className: `co co-${spec.kind}${opts.embedded === true ? " co--embedded" : ""}`, label: spec.noun });
  const view = h("div", "co-view");
  frame.content.append(view);
  let alive = true;
  let visible = true;
  let seq = 0;
  let timer: number | undefined;
  let teardown: (() => void)[] = [];
  let mode = spec.modes?.[0]?.id ?? "";
  const params: Record<string, string> = {};
  for (const c of spec.choices ?? []) params[c.param] = c.initial;

  const box = h("input", "co-input");
  box.value = opts.symbol ?? tickerOf(ctx.symbolDisplay);
  box.placeholder = spec.placeholder;
  box.spellcheck = false;
  box.addEventListener("keydown", (ev) => {
    ev.stopPropagation();
    if (ev.key === "Enter") void load();
  });
  const text = spec.textParam === undefined ? null : h("input", "co-input");
  if (text !== null && spec.textParam !== undefined) {
    text.placeholder = spec.textParam.placeholder;
    text.addEventListener("keydown", (ev) => {
      ev.stopPropagation();
      if (ev.key === "Enter") void load();
    });
  }
  const left: HTMLElement[] = [];
  if (opts.embedded !== true) left.push(box);
  let seg: ReturnType<typeof Segmented> | undefined;
  const syncInputs = (): void => {
    box.hidden = opts.embedded === true || (spec.noSymbol ?? []).includes(mode);
    if (text !== null) text.hidden = spec.textParam?.mode !== mode;
  };
  if (spec.modes !== undefined && spec.modes.length > 1) {
    seg = Segmented({
      items: [...spec.modes],
      activeId: mode,
      size: "sm",
      onSelect: (id) => {
        mode = id;
        syncInputs();
        void load();
      },
    });
    left.push(seg.el);
  }
  if (text !== null) left.push(text);
  const fields = (spec.fields ?? []).map((f) => {
    const el = h("input", "co-input co-input--field");
    el.placeholder = f.placeholder;
    el.title = f.label;
    el.setAttribute("aria-label", f.label);
    el.dataset["param"] = f.param;
    el.spellcheck = false;
    el.addEventListener("keydown", (ev) => {
      ev.stopPropagation();
      if (ev.key === "Enter") void load();
    });
    left.push(el);
    return { f, el };
  });
  for (const c of spec.choices ?? []) {
    const s = h("select", "co-select");
    s.title = c.label;
    for (const o of c.options) {
      const opt = h("option", "", o.label);
      opt.value = o.value;
      s.append(opt);
    }
    s.value = c.initial;
    s.addEventListener("change", () => {
      params[c.param] = s.value;
      void load();
    });
    left.push(s);
  }
  syncInputs();
  frame.setToolbar(left);

  const addon = opts.addon?.({ ticker: () => symbolsOf(box.value)[0] ?? "", reload: () => void load() });
  if (addon !== undefined) frame.content.insertBefore(addon.el, view);

  const clear = (): void => {
    for (const f of teardown.splice(0)) f();
    view.replaceChildren();
  };

  const draw = (a: CompanyAnswer): void => {
    clear();
    if (a.title !== null && a.title !== "") view.append(h("div", "co-title", a.title));
    if (a.facts.length > 0) {
      const kv = KeyValue({ dense: true, groups: [{ rows: a.facts.map((f) => ({ key: f.label, value: f.value })) }] });
      teardown.push(() => kv.destroy());
      view.append(kv.el);
    }
    if (a.kind === "ownn") {
      const nodes = a.tables.find((t) => t.name === "nodes");
      const edges = a.tables.find((t) => t.name === "edges");
      const g = nodes !== undefined && edges !== undefined ? ownershipGraph(nodes, edges) : null;
      if (g !== null) {
        const wrap = h("div", "co-graph-wrap");
        wrap.append(g);
        view.append(wrap);
      }
    }
    const chart = companyChart(a);
    if (chart !== null) view.append(chart);
    for (const t of a.tables) {
      const pick = addon?.select;
      const tb = tableOf(t, pick === undefined ? undefined : (row) => pick(t.name, row));
      teardown.push(tb.destroy);
      view.append(tb.el);
    }
    for (const n of a.notes) view.append(h("p", "co-note", n));
  };

  const schedule = (ms: number): void => {
    if (timer !== undefined) window.clearTimeout(timer);
    timer = window.setTimeout(() => {
      if (visible) void load();
      else schedule(ms);
    }, ms);
  };

  const request = (): { symbols: string[]; params: Record<string, string> } | null => {
    const p: Record<string, string> = { ...params };
    if (mode !== "") p["mode"] = mode;
    for (const { f, el } of fields) {
      const v = el.value.trim();
      if (v !== "") p[f.param] = v;
    }
    if (text !== null && spec.textParam !== undefined && mode === spec.textParam.mode) {
      const v = text.value.trim().toLowerCase();
      if (v === "") return null;
      p[spec.textParam.param] = v;
    }
    if ((spec.noSymbol ?? []).includes(mode)) return { symbols: [], params: p };
    const syms = symbolsOf(box.value);
    if (syms.length === 0) return null;
    return { symbols: spec.input === "many" ? syms : syms.slice(0, 1), params: p };
  };

  const load = async (): Promise<void> => {
    if (!alive) return;
    const mine = ++seq;
    const r = request();
    if (r === null) {
      clear();
      frame.showEmpty({ lead: `${spec.noun} needs a ${spec.input === "id" ? "ticker or CNPJ" : "ticker"}.`, rest: `Type it in the box, e.g. ${spec.placeholder}.` });
      return;
    }
    try {
      const a = await api.data({ kind: spec.kind, symbols: r.symbols, params: r.params, as_of: new Date(now()).toISOString() });
      if (!alive || mine !== seq) return;
      const knownAtMs = a.source.known_at === null ? null : Date.parse(a.source.known_at);
      frame.setProvenance({ demo: false, personalUse: a.source.personal_use, knownAtMs, refreshing: a.refreshing, ...(a.source.source === null ? {} : { provider: a.source.source }) });
      frame.setDetail(a.source.source ?? "");
      const st = statementOf(spec, a);
      if (st !== null) {
        clear();
        frame.showEmpty(st);
      } else if (a.tables.length > 0 || a.facts.length > 0) {
        frame.showEmpty(null);
        draw(a);
      } else {
        frame.showEmpty({ lead: `${spec.noun}: loading…`, rest: "The data host is fetching this view." });
      }
      schedule(a.refreshing || a.source.state === "pending" ? REFRESH_POLL_MS : POLL_MS);
    } catch (e) {
      if (!alive || mine !== seq) return;
      const code = errorCode(e);
      log.warn("company.data failed", { code, kind: spec.kind });
      clear();
      frame.showEmpty({ lead: `${spec.noun} is unavailable.`, rest: code === "INVALID_ARGUMENT" ? "The data host refused the symbol: check the ticker." : errorText(code) });
      schedule(POLL_MS);
    }
  };

  void load();
  return {
    unmount: () => {
      alive = false;
      if (timer !== undefined) window.clearTimeout(timer);
      clear();
      seg?.destroy();
      addon?.destroy();
      frame.destroy();
    },
    setVisible: (v) => {
      visible = v;
    },
  };
}
