// Crosshair legend (SPEC-0008 §4.4 "Crosshair legend"): top-left, 12 px tabular figures, the hovered
// bar's O H L C V and change, then one line per active indicator. Missing values show "—" (the pure
// formatting lives in core/legend.ts). DOM is built once and updated through textContent.
import type { Legend } from "./core/legend";
import { MISSING } from "./core/legend";

export interface LegendValue {
  readonly text: string;
  /** Token name of the value colour (e.g. "series-1"), applied as a CSS variable. */
  readonly token: string;
}

export interface LegendIndicatorLine {
  /** Stable key of the indicator instance. */
  readonly key: string;
  /** e.g. "SMA 20", "MACD 12 26 9". */
  readonly label: string;
  readonly values: readonly LegendValue[];
}

export interface LegendModel {
  readonly symbol: string;
  /** e.g. "1D", "1m". */
  readonly intervalLabel: string;
  readonly legend: Legend | null;
  readonly indicators: readonly LegendIndicatorLine[];
}

export interface LegendView {
  readonly el: HTMLElement;
  render(model: LegendModel): void;
  destroy(): void;
}

const TOKEN_RE = /^[a-z][a-z0-9-]*$/;

function span(cls: string, text = ""): HTMLSpanElement {
  const el = document.createElement("span");
  el.className = cls;
  el.textContent = text;
  return el;
}

function setTone(el: HTMLElement, role: Legend["role"] | null): void {
  el.classList.toggle("is-up", role === "up");
  el.classList.toggle("is-down", role === "down");
}

function setTokenColor(el: HTMLElement, token: string): void {
  if (TOKEN_RE.test(token)) el.style.setProperty("color", `var(--${token})`);
  else el.style.removeProperty("color");
}

export function createLegendView(): LegendView {
  const el = document.createElement("div");
  el.className = "chart-legend";
  el.setAttribute("aria-live", "off");

  const main = document.createElement("div");
  main.className = "chart-legend__main";
  const sym = span("chart-legend__sym");
  const meta = span("chart-legend__meta");
  main.append(sym, meta);

  const field = (label: string): HTMLSpanElement => {
    const wrap = span("chart-legend__field");
    wrap.append(span("chart-legend__k", label));
    const v = span("chart-legend__v", MISSING);
    wrap.append(v);
    main.append(wrap);
    return v;
  };
  const o = field("O");
  const h = field("H");
  const l = field("L");
  const c = field("C");
  const chg = span("chart-legend__chg", MISSING);
  main.append(chg);
  const v = field("V");
  el.append(main);

  const lines = document.createElement("div");
  lines.className = "chart-legend__lines";
  el.append(lines);
  let lineKey = "";
  let lineEls: { label: HTMLSpanElement; values: HTMLSpanElement[] }[] = [];

  const renderLines = (items: readonly LegendIndicatorLine[]): void => {
    const key = items.map((i) => `${i.key}:${i.label}:${i.values.length}`).join("|");
    if (key !== lineKey) {
      lineKey = key;
      lineEls = [];
      const kids: HTMLElement[] = [];
      for (const item of items) {
        const row = document.createElement("div");
        row.className = "chart-legend__line";
        const label = span("chart-legend__k", item.label);
        row.append(label);
        const values = item.values.map(() => {
          const s = span("chart-legend__v");
          row.append(s);
          return s;
        });
        lineEls.push({ label, values });
        kids.push(row);
      }
      lines.replaceChildren(...kids);
    }
    items.forEach((item, i) => {
      const row = lineEls[i];
      if (row === undefined) return;
      item.values.forEach((val, j) => {
        const s = row.values[j];
        if (s === undefined) return;
        if (s.textContent !== val.text) s.textContent = val.text;
        setTokenColor(s, val.token);
      });
    });
  };

  return {
    el,
    render(m) {
      sym.textContent = m.symbol;
      const lg = m.legend;
      const date = lg === null ? "" : lg.lastDate !== null ? `${lg.date} – ${lg.lastDate}` : lg.date;
      meta.textContent = date === "" ? m.intervalLabel : `${m.intervalLabel} · ${date}`;
      o.textContent = lg?.o ?? MISSING;
      h.textContent = lg?.h ?? MISSING;
      l.textContent = lg?.l ?? MISSING;
      c.textContent = lg?.c ?? MISSING;
      v.textContent = lg?.v ?? MISSING;
      chg.textContent = lg === null ? MISSING : lg.change === MISSING ? MISSING : `${lg.change} (${lg.changePct})`;
      const role = lg?.role ?? null;
      for (const x of [o, h, l, c, chg]) setTone(x, role);
      renderLines(m.indicators);
    },
    destroy() {
      el.remove();
    },
  };
}
