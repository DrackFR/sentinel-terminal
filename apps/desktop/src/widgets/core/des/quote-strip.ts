// DES quote strip (SPEC-0008 §4.3): `<SYMBOL> <EXCH>` · glyph · last · net chg · % chg · Vol ·
// B bid × size / ask × size A · At HH:MM:SS (exchange time). Fixed DOM; `apply` only rewrites
// text nodes and toggles tone classes, once per rAF (the caller coalesces).
import { fmtCompact, fmtNumber, formatChange, priceDigits } from "../../../ui/format";
import { h } from "../../../ui/types";
import type { QuoteRow } from "../data/arrow";
import { MISSING } from "./derive";

export interface QuoteStrip {
  readonly el: HTMLElement;
  setIdentity(symbol: string, exchange: string | null): void;
  /** Exchange IANA time zone for the `At` field (UTC when unknown). */
  setTimeZone(tz: string): void;
  /** Previous session close for the net change (null = unknown). */
  setPrevClose(prev: number | null): void;
  apply(q: QuoteRow): void;
  /** Quote silence: values at --text-faint. */
  setSilent(silent: boolean): void;
  destroy(): void;
}

type Dir = "up" | "down" | "flat" | null;

const isNum = (v: number): boolean => Number.isFinite(v);

function text(parent: HTMLElement, cls?: string): Text {
  const node = document.createTextNode(MISSING);
  if (cls === undefined) parent.append(node);
  else {
    const span = h("span", cls);
    span.append(node);
    parent.append(span);
  }
  return node;
}

function label(parent: HTMLElement, s: string): void {
  parent.append(h("span", "des-strip__k", s));
}

export function createQuoteStrip(): QuoteStrip {
  const el = h("div", "des-strip");
  el.dataset["region"] = "strip";

  const id = h("span", "des-strip__id");
  const sym = h("b", "des-strip__sym", MISSING);
  const exch = h("span", "des-strip__exch", "");
  id.append(sym, " ", exch);

  const glyph = h("span", "des-strip__glyph");
  const glyphText = text(glyph);
  glyphText.data = "";
  const lastEl = h("span", "des-strip__last");
  const last = text(lastEl);
  const chgEl = h("span", "des-strip__chg");
  const chg = text(chgEl);
  const pctEl = h("span", "des-strip__pct");
  const pct = text(pctEl);

  const volEl = h("span", "des-strip__vol");
  label(volEl, "Vol");
  const vol = text(volEl, "des-strip__v");

  const baEl = h("span", "des-strip__ba");
  label(baEl, "B");
  const bid = text(baEl, "des-strip__v");
  baEl.append(h("span", "des-strip__x", " × "));
  const bidSize = text(baEl, "des-strip__sz");
  baEl.append(h("span", "des-strip__x", " / "));
  const ask = text(baEl, "des-strip__v");
  baEl.append(h("span", "des-strip__x", " × "));
  const askSize = text(baEl, "des-strip__sz");
  baEl.append(h("span", "des-strip__k des-strip__k--after", "A"));

  const atEl = h("span", "des-strip__at");
  label(atEl, "At");
  const at = text(atEl, "des-strip__v");

  el.append(id, glyph, lastEl, chgEl, pctEl, h("span", "des-strip__sep"), volEl, baEl, atEl);

  let prev: number | null = null;
  let dir: Dir = null;
  let tz = "UTC";
  let timeFmt = makeTimeFormat(tz);
  let lastQuote: QuoteRow | null = null;

  const setText = (node: Text, s: string): void => {
    if (node.data !== s) node.data = s;
  };
  const setDir = (next: Dir): void => {
    if (next === dir) return;
    dir = next;
    for (const e of [glyph, chgEl, pctEl]) {
      e.classList.toggle("ui-tone--up", next === "up");
      e.classList.toggle("ui-tone--down", next === "down");
    }
    setText(glyphText, next === "up" ? "▲" : next === "down" ? "▼" : "");
  };

  const apply = (q: QuoteRow): void => {
    lastQuote = q;
    const dp = priceDigits(isNum(q.last) ? q.last : null);
    setText(last, isNum(q.last) ? fmtNumber(q.last, { dp }) : MISSING);
    const c = prev !== null && isNum(q.last) ? q.last - prev : null;
    const p = c !== null && prev !== null && prev !== 0 ? (c / prev) * 100 : null;
    const ct = formatChange(c, p, { digits: dp });
    setText(chg, ct.abs);
    setText(pct, ct.pct);
    setDir(ct.dir);
    setText(vol, isNum(q.volume) ? fmtCompact(q.volume) : MISSING);
    setText(bid, isNum(q.bid) ? fmtNumber(q.bid, { dp }) : MISSING);
    setText(bidSize, isNum(q.bidSize) ? fmtNumber(q.bidSize, { dp: 0 }) : MISSING);
    setText(ask, isNum(q.ask) ? fmtNumber(q.ask, { dp }) : MISSING);
    setText(askSize, isNum(q.askSize) ? fmtNumber(q.askSize, { dp: 0 }) : MISSING);
    setText(at, isNum(q.tsNs) ? timeFmt.format(q.tsNs / 1e6) : MISSING);
  };

  return {
    el,
    setIdentity(symbol, exchange) {
      sym.textContent = symbol;
      exch.textContent = exchange ?? "";
    },
    setTimeZone(next) {
      if (next === tz) return;
      tz = next;
      timeFmt = makeTimeFormat(tz);
      if (lastQuote !== null) apply(lastQuote);
    },
    setPrevClose(p) {
      prev = p !== null && Number.isFinite(p) ? p : null;
      if (lastQuote !== null) apply(lastQuote);
    },
    apply,
    setSilent(silent) {
      el.classList.toggle("is-silent", silent);
    },
    destroy() {
      el.remove();
    },
  };
}

function makeTimeFormat(tz: string): Intl.DateTimeFormat {
  try {
    return new Intl.DateTimeFormat("en-GB", { timeZone: tz, hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23" });
  } catch {
    return new Intl.DateTimeFormat("en-GB", { timeZone: "UTC", hour: "2-digit", minute: "2-digit", second: "2-digit", hourCycle: "h23" });
  }
}
