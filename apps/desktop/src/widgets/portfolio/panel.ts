// Portfolio pack (batch R): one generic panel for PORT, ALOC, VTGT, PLAN, LOOK, RMSI, RMST, UDF and JRNL. The
// panel asks `portfolio.board` for its board, key and parameters and draws the host's facts, tables and notes
// (column formats come from the host); the edit forms send the user's ledger lines, CSV imports, reversals,
// custom fields, journal notes and sleeves through `portfolio.write`, then redraw. The forms only shape the
// request; the host validates every value and refuses what it cannot keep.
import { KeyValue, Segmented } from "../../ui";
import type { WidgetMountContext } from "../../registry/contracts";
import { getLogger } from "../../telemetry/logger";
import { createMonitorFrame, reasonText } from "../monitors/shared/panel";
import { errorCode, errorText } from "../nav/api";
import { tableOf } from "../company/panel";
import type { PortfolioAnswer, PortfolioApi, PortfolioBoard, PortfolioWriteReq } from "./api";

const log = getLogger("widgets.portfolio");

export const POLL_MS = 600_000;
export const REFRESH_POLL_MS = 2_000;

export interface Field {
  readonly param: string;
  readonly label: string;
  readonly placeholder?: string;
  readonly initial?: string;
  readonly options?: readonly { value: string; label: string }[];
  /** A multi-line box (CSV, note body). */
  readonly long?: boolean;
}

export interface FormSpec {
  readonly id: string;
  readonly label: string;
  readonly fields: readonly Field[];
  /** The write request of the typed values, or a message saying what is missing. */
  build(values: Record<string, string>, ctx: { key: string; today: string }): PortfolioWriteReq | string;
}

export interface PortfolioSpec {
  readonly board: PortfolioBoard;
  readonly noun: string;
  /** What the key box takes: nothing, one ticker, or a list (`PETR4:40 VALE3`, empty = the ledger). */
  readonly key: "none" | "ticker" | "list";
  readonly keyPlaceholder?: string;
  /** Other boards of the same panel (PORT ↔ LEDGER). */
  readonly modes?: readonly { id: PortfolioBoard; label: string }[];
  readonly params?: readonly Field[];
  readonly forms?: readonly FormSpec[];
}

export interface PortfolioPanel {
  unmount(): void;
  setVisible(visible: boolean): void;
}

function h<K extends keyof HTMLElementTagNameMap>(tag: K, className = "", ...children: (string | Node)[]): HTMLElementTagNameMap[K] {
  const el = document.createElement(tag);
  if (className !== "") el.className = className;
  if (children.length > 0) el.append(...children);
  return el;
}

/** A typed number in Brazilian or English notation (`1.234,5`, `1,234.5`, `30,50`), or undefined. */
export function parseNum(text: string | undefined): number | undefined {
  const t = (text ?? "").trim().replace(/\s/g, "");
  if (t === "") return undefined;
  let s = t;
  if (s.includes(",") && s.includes(".")) s = s.lastIndexOf(",") > s.lastIndexOf(".") ? s.replace(/\./g, "").replace(",", ".") : s.replace(/,/g, "");
  else if (s.includes(",")) s = s.replace(",", ".");
  const n = Number(s);
  return Number.isFinite(n) ? n : undefined;
}

/** A trimmed value, or undefined when empty. */
export function opt(text: string | undefined): string | undefined {
  const t = (text ?? "").trim();
  return t === "" ? undefined : t;
}

/** `PETR4:50 ITUB4` → sleeve members (weights in percent, optional). */
export function parseMembers(text: string): { ticker: string; weight_pct?: number }[] {
  return text
    .split(/[\s,;]+/)
    .filter((s) => s !== "")
    .map((s) => {
      const [t, w] = s.split(":");
      const ticker = (t ?? "").toUpperCase();
      const weight = parseNum(w);
      return weight === undefined ? { ticker } : { ticker, weight_pct: weight };
    })
    .filter((m) => m.ticker !== "");
}

/** The ticker of a panel's linked security (`PETR4 B3` → `PETR4`). */
export function tickerOf(symbolDisplay: string | undefined): string {
  return (symbolDisplay ?? "").trim().split(/\s+/)[0]?.toUpperCase() ?? "";
}

/** The panel's statement for an answer with nothing to show, or null when there is something to draw. */
export function statementOf(noun: string, a: PortfolioAnswer): { lead: string; rest: string } | null {
  if (a.tables.some((t) => t.rows.length > 0) || a.facts.length > 0) return null;
  const reason = a.source.reason;
  if (a.refreshing || a.source.state === "pending") return { lead: `${noun}: loading…`, rest: "The data host is fetching prices." };
  if (reason === null || reason === "") return { lead: `${noun}: nothing yet.`, rest: a.notes[0] ?? "Add entries with the forms below." };
  return { lead: `${noun} is unavailable.`, rest: `The source answered: ${reasonText(reason)}.` };
}

function inputOf(f: Field, onEnter: () => void): HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement {
  if (f.options !== undefined) {
    const s = h("select", "pf-select");
    s.title = f.label;
    for (const o of f.options) {
      const el = h("option", "", o.label);
      el.value = o.value;
      s.append(el);
    }
    s.value = f.initial ?? f.options[0]?.value ?? "";
    return s;
  }
  const el = f.long === true ? h("textarea", "pf-input pf-input--long") : h("input", "pf-input");
  el.placeholder = f.placeholder ?? f.label;
  el.title = f.label;
  el.value = f.initial ?? "";
  el.spellcheck = false;
  el.addEventListener("keydown", (ev) => {
    ev.stopPropagation();
    if (ev instanceof KeyboardEvent && ev.key === "Enter" && f.long !== true) onEnter();
  });
  return el;
}

/** Mounts a portfolio panel of `spec`. */
export function mountPortfolioWith(
  container: HTMLElement,
  ctx: WidgetMountContext,
  api: PortfolioApi,
  spec: PortfolioSpec,
  opts: { now?: () => number } = {},
): PortfolioPanel {
  const now = opts.now ?? Date.now;
  const frame = createMonitorFrame(container, ctx, { className: `pf pf-${spec.board}`, label: spec.noun });
  const view = h("div", "pf-view");
  const editor = h("div", "pf-editor");
  frame.content.append(view, editor);
  let alive = true;
  let visible = true;
  let seq = 0;
  let timer: number | undefined;
  let teardown: (() => void)[] = [];
  let board: PortfolioBoard = spec.modes?.[0]?.id ?? spec.board;

  const left: HTMLElement[] = [];
  const box = h("input", "pf-input pf-key");
  if (spec.key !== "none") {
    box.value = spec.key === "ticker" ? tickerOf(ctx.symbolDisplay) : "";
    box.placeholder = spec.keyPlaceholder ?? "";
    box.spellcheck = false;
    box.addEventListener("keydown", (ev) => {
      ev.stopPropagation();
      if (ev.key === "Enter") void load();
    });
    left.push(box);
  }
  let seg: ReturnType<typeof Segmented> | undefined;
  if (spec.modes !== undefined && spec.modes.length > 1) {
    seg = Segmented({
      items: spec.modes.map((m) => ({ id: m.id, label: m.label })),
      activeId: board,
      size: "sm",
      onSelect: (id) => {
        board = id as PortfolioBoard;
        void load();
      },
    });
    left.push(seg.el);
  }
  const paramEls = new Map<string, HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>();
  for (const f of spec.params ?? []) {
    const el = inputOf(f, () => void load());
    if (el instanceof HTMLSelectElement) el.addEventListener("change", () => void load());
    paramEls.set(f.param, el);
    left.push(el);
  }
  frame.setToolbar(left);

  const today = (): string => new Date(now()).toISOString().slice(0, 10);

  // ---- edit forms
  for (const form of spec.forms ?? []) {
    const wrap = h("details", "pf-form");
    wrap.dataset["form"] = form.id;
    const els = new Map<string, HTMLInputElement | HTMLSelectElement | HTMLTextAreaElement>();
    const status = h("span", "pf-status");
    const send = h("button", "pf-button", form.label);
    send.type = "button";
    const submit = async (): Promise<void> => {
      const values: Record<string, string> = {};
      for (const [k, el] of els) values[k] = el.value;
      const req = form.build(values, { key: box.value.trim().toUpperCase(), today: today() });
      if (typeof req === "string") {
        status.textContent = req;
        status.dataset["tone"] = "neg";
        return;
      }
      send.disabled = true;
      try {
        const r = await api.write(req);
        if (!alive) return;
        status.textContent = r.id !== null ? `Saved (${r.id}).` : `Saved (${r.count}).`;
        status.dataset["tone"] = "pos";
        for (const [k, el] of els) {
          const f = form.fields.find((x) => x.param === k);
          if (f?.options === undefined && f?.param !== "trade_date" && f?.param !== "date") el.value = f?.initial ?? "";
        }
        void load();
      } catch (e) {
        if (!alive) return;
        const code = errorCode(e);
        log.warn("portfolio.write refused", { code, action: req.action });
        status.textContent = code === "INVALID_ARGUMENT" ? `Refused: ${e instanceof Error ? e.message : "check the values"}` : errorText(code);
        status.dataset["tone"] = "neg";
      } finally {
        send.disabled = false;
      }
    };
    send.addEventListener("click", () => void submit());
    const row = h("div", "pf-form__row");
    for (const f of form.fields) {
      const el = inputOf(f, () => void submit());
      if ((f.param === "trade_date" || f.param === "date") && el.value === "") el.value = today();
      els.set(f.param, el);
      const label = h("label", "pf-field", h("span", "pf-field__label", f.label), el);
      row.append(label);
    }
    row.append(send, status);
    wrap.append(h("summary", "pf-form__title", form.label), row);
    editor.append(wrap);
  }

  const clear = (): void => {
    for (const f of teardown.splice(0)) f();
    view.replaceChildren();
  };

  const message = (s: { lead: string; rest: string }): void => {
    clear();
    view.append(h("div", "pf-msg", h("strong", "", s.lead), " ", s.rest));
  };

  const draw = (a: PortfolioAnswer): void => {
    clear();
    if (a.title !== null && a.title !== "") view.append(h("div", "pf-title", a.title));
    if (a.facts.length > 0) {
      const kv = KeyValue({ dense: true, groups: [{ rows: a.facts.map((f) => ({ key: f.label, value: f.value })) }] });
      teardown.push(() => kv.destroy());
      view.append(kv.el);
    }
    for (const t of a.tables) {
      if (t.rows.length === 0) continue;
      const tb = tableOf(t);
      teardown.push(tb.destroy);
      view.append(tb.el);
    }
    for (const n of a.notes) view.append(h("p", "pf-note", n));
  };

  const schedule = (ms: number): void => {
    if (timer !== undefined) window.clearTimeout(timer);
    timer = window.setTimeout(() => {
      if (visible) void load();
      else schedule(ms);
    }, ms);
  };

  const load = async (): Promise<void> => {
    if (!alive) return;
    const mine = ++seq;
    const key = spec.key === "none" ? "" : box.value.trim().toUpperCase();
    if (spec.key === "ticker" && key === "") {
      message({ lead: `${spec.noun} needs a ticker.`, rest: `Type it in the box, e.g. ${spec.keyPlaceholder ?? "PETR4"}.` });
      return;
    }
    const params: Record<string, string> = {};
    for (const [k, el] of paramEls) {
      const v = el.value.trim();
      if (v !== "") params[k] = v;
    }
    try {
      const a = await api.board({ board, key, params, as_of: new Date(now()).toISOString() });
      if (!alive || mine !== seq) return;
      const knownAtMs = a.source.known_at === null ? null : Date.parse(a.source.known_at);
      frame.setProvenance({ demo: false, personalUse: a.source.personal_use, knownAtMs, refreshing: a.refreshing, ...(a.source.source === null ? {} : { provider: a.source.source }) });
      frame.setDetail(a.source.source ?? "");
      const st = statementOf(spec.noun, a);
      if (st !== null) message(st);
      else draw(a);
      schedule(a.refreshing || a.source.state === "pending" ? REFRESH_POLL_MS : POLL_MS);
    } catch (e) {
      if (!alive || mine !== seq) return;
      const code = errorCode(e);
      log.warn("portfolio.board failed", { code, board });
      message({ lead: `${spec.noun} is unavailable.`, rest: code === "INVALID_ARGUMENT" ? "The data host refused the request: check the ticker and values." : errorText(code) });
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
      frame.destroy();
    },
    setVisible: (v) => {
      visible = v;
    },
  };
}
