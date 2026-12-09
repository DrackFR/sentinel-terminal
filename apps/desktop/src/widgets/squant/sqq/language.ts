// SQQ syntax mode (SPEC-0015 §4.6.1 lexing rules): one pure scanner shared by the code-editor
// stream language and by `highlightSqq`, the DOM-free token splitter used for static previews
// (e.g. `%%sqq` notebook cells). Only grammar keywords are literal here; function and field names
// are recognised by shape (qualname, call position), never from a hard-coded list.
import { HighlightStyle, StreamLanguage, type StreamParser, syntaxHighlighting } from "@codemirror/language";
import { EditorState, type Extension } from "@codemirror/state";
import { EditorView } from "@codemirror/view";
import { type Tag, tags } from "@lezer/highlight";
import "./sqq.css";

export type SqqTokenType =
  | "stage"
  | "keyword"
  | "atom"
  | "function"
  | "field"
  | "meta"
  | "name"
  | "def"
  | "param"
  | "number"
  | "duration"
  | "fiscal"
  | "date"
  | "enum"
  | "string"
  | "operator"
  | "pipe"
  | "punct"
  | "invalid";

/** Stage keywords (a stage starts with one of these). */
export const SQQ_STAGES: readonly string[] = ["universe", "let", "where", "select", "group", "dates", "as_of", "order", "limit", "shape", "options"];
/** Grammar keywords that are not stage starters (SPEC-0015 §4.6.1, A1 complete list). */
const KEYWORDS = new Set([
  "by", "freq", "fill", "pit", "rolling", "fixed", "adjust", "currency", "asc", "desc", "long", "wide",
  "and", "or", "not", "in", "between", "none", "prev", "at", "scheme", "mic",
]);
const ATOMS = new Set(["true", "false", "null"]);
/** Reserved words that always fail (`today`/`now` E321, `nan` E122). */
const RESERVED = new Set(["today", "now", "nan"]);
/** Metadata accessor names (SPEC-0015 §4.6.5). */
export const SQQ_META: readonly string[] = ["date", "known_at", "period_end", "vintage_id", "currency"];
const META = new Set(SQQ_META);
const STAGE_SET = new Set(SQQ_STAGES);

/** Scanner state carried across lines (stream mode) or tokens (splitter). */
export interface SqqScanState {
  /** Parenthesis depth. */
  depth: number;
  /** Current stage keyword ("" before the first). */
  stage: string;
  /** True when the next word starts a stage (start of text or after `|`). */
  atStageStart: boolean;
  /** The last significant character emitted (for `.meta` after `)`). */
  prev: string;
}

export function initialSqqState(): SqqScanState {
  return { depth: 0, stage: "", atStageStart: true, prev: "" };
}

const RX = {
  ws: /^\s+/,
  timestamp: /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(?::\d{2}(?:\.\d+)?)?(?:Z|[+-]\d{2}:\d{2})/,
  date: /^\d{4}-\d{2}-\d{2}(?![\w])/,
  fiscal: /^(?:\d{4}Q[1-4]|FY\d{4})(?![\w])/,
  duration: /^\d+[BDWMQY](?![\w])/,
  number: /^\d+(?:\.\d+)?(?:[eE][+-]?\d+)?(?:k|m|bn|tn)?(?![\w])/,
  badNumber: /^\d[\w.]*/,
  enumWord: /^[A-Z][A-Z0-9_]*(?![\w])/,
  qualname: /^[a-z_][a-z0-9_]*(?:\.[a-z_][a-z0-9_]*)*/,
  metaAfter: /^\.(?:date|known_at|period_end|vintage_id|currency)(?![\w])/,
  op: /^(?:\.\.|==|!=|<=|>=|[<>+\-*/^=&])/,
};

/** Scans one token of `src` at `pos`; returns its end and type (null for whitespace). Mutates `st`. */
export function scanSqqToken(src: string, pos: number, st: SqqScanState): { end: number; type: SqqTokenType | null } {
  const rest = src.slice(pos);
  const ws = RX.ws.exec(rest);
  if (ws !== null) return { end: pos + ws[0].length, type: null };
  const ch = rest[0] ?? "";
  const done = (len: number, type: SqqTokenType): { end: number; type: SqqTokenType } => {
    st.prev = src[pos + len - 1] ?? "";
    if (type !== "stage") st.atStageStart = false;
    return { end: pos + len, type };
  };
  if (ch === '"') {
    let i = 1;
    while (i < rest.length && rest[i] !== '"') i += rest[i] === "\\" ? 2 : 1;
    return done(Math.min(rest.length, i + 1), "string");
  }
  if (ch === "|") {
    st.atStageStart = true;
    st.depth = 0;
    st.prev = "|";
    return { end: pos + 1, type: "pipe" };
  }
  if (ch === "(" || ch === ")" || ch === ",") {
    if (ch === "(") st.depth += 1;
    else if (ch === ")") st.depth = Math.max(0, st.depth - 1);
    return done(1, "punct");
  }
  if (ch === "." && st.prev === ")") {
    const m = RX.metaAfter.exec(rest);
    if (m !== null) return done(m[0].length, "meta");
  }
  if (/\d/.test(ch)) {
    for (const [rx, type] of [
      [RX.timestamp, "date"],
      [RX.date, "date"],
      [RX.fiscal, "fiscal"],
      [RX.duration, "duration"],
      [RX.number, "number"],
    ] as const) {
      const m = rx.exec(rest);
      if (m !== null) return done(m[0].length, type);
    }
    return done((RX.badNumber.exec(rest)?.[0] ?? ch).length, "invalid");
  }
  if (/[A-Z]/.test(ch)) {
    const f = RX.fiscal.exec(rest);
    if (f !== null) return done(f[0].length, "fiscal");
    const m = RX.enumWord.exec(rest);
    return done((m?.[0] ?? ch).length, "enum");
  }
  const q = RX.qualname.exec(rest);
  if (q !== null) return scanName(src, pos, q[0], st, done);
  const op = RX.op.exec(rest);
  if (op !== null) return done(op[0].length, "operator");
  return done(1, "invalid");
}

function scanName(
  src: string,
  pos: number,
  word: string,
  st: SqqScanState,
  done: (len: number, type: SqqTokenType) => { end: number; type: SqqTokenType },
): { end: number; type: SqqTokenType } {
  const after = src.slice(pos + word.length);
  const isCall = /^\s*\(/.test(after);
  const isAssign = /^\s*=(?!=)/.test(after);
  const segs = word.split(".");
  if (segs.length === 1) {
    if (st.atStageStart && STAGE_SET.has(word)) {
      st.stage = word;
      st.atStageStart = word === "group";
      return done(word.length, "stage");
    }
    if (st.stage === "group" && word === "by" && st.prev === "p") {
      st.atStageStart = false;
      return done(word.length, "stage");
    }
    if (RESERVED.has(word)) return done(word.length, "invalid");
    if (isAssign) return done(word.length, st.depth > 0 || st.stage === "options" || st.stage === "let" ? "param" : "def");
    if (ATOMS.has(word)) return done(word.length, "atom");
    if (isCall && !KEYWORDS.has(word)) return done(word.length, "function");
    if (KEYWORDS.has(word)) return done(word.length, "keyword");
    return done(word.length, "name");
  }
  // Dotted: a trailing META segment after ≥ 2 segments is an accessor (`px.close.known_at`).
  const last = segs[segs.length - 1] ?? "";
  if (segs.length >= 3 && META.has(last) && !isCall) {
    const base = word.length - last.length - 1;
    return done(base, "field");
  }
  if (isCall) {
    // A call on a dotted name is a function unless it is a field call; the scanner cannot tell
    // `fa.revenue(...)` from `ts.avg(...)` without the catalog, so `ts.`/`xs.` mark functions.
    return done(word.length, segs[0] === "ts" || segs[0] === "xs" ? "function" : "field");
  }
  return done(word.length, "field");
}

/** Leading `.meta` immediately after a field (second half of `px.close.known_at`). */
function scanMetaTail(src: string, pos: number, st: SqqScanState): { end: number; type: SqqTokenType } | undefined {
  if (src[pos] !== "." || !/[a-z0-9_]/.test(st.prev)) return undefined;
  const m = RX.metaAfter.exec(src.slice(pos));
  if (m === null) return undefined;
  st.prev = "_";
  return { end: pos + m[0].length, type: "meta" };
}

export interface SqqToken {
  readonly text: string;
  /** CSS class (`sqq-tok sqq-tok--<type>`), "" for whitespace. */
  readonly cls: string;
}

/** Pure, DOM-free token splitter: concatenating every `text` reproduces the input exactly. */
export function highlightSqq(text: string): SqqToken[] {
  const out: SqqToken[] = [];
  const st = initialSqqState();
  let pos = 0;
  while (pos < text.length) {
    const r = scanMetaTail(text, pos, st) ?? scanSqqToken(text, pos, st);
    const end = Math.max(pos + 1, r.end);
    out.push({ text: text.slice(pos, end), cls: r.type === null ? "" : `sqq-tok sqq-tok--${r.type}` });
    pos = end;
  }
  return out;
}

/** Token types with their text, for tests and consumers that need the type rather than a class. */
export function tokenizeSqq(text: string): { text: string; type: SqqTokenType; from: number }[] {
  const out: { text: string; type: SqqTokenType; from: number }[] = [];
  const st = initialSqqState();
  let pos = 0;
  while (pos < text.length) {
    const r = scanMetaTail(text, pos, st) ?? scanSqqToken(text, pos, st);
    const end = Math.max(pos + 1, r.end);
    if (r.type !== null) out.push({ text: text.slice(pos, end), type: r.type, from: pos });
    pos = end;
  }
  return out;
}

// ---- Code-editor integration ----

/** Token type → highlight tag. Colours live in one table (`SQQ_TOKEN_STYLE`). */
const TAGS: Record<SqqTokenType, Tag> = {
  stage: tags.controlKeyword,
  keyword: tags.keyword,
  atom: tags.atom,
  function: tags.function(tags.variableName),
  field: tags.propertyName,
  meta: tags.special(tags.propertyName),
  name: tags.variableName,
  def: tags.definition(tags.variableName),
  param: tags.attributeName,
  number: tags.number,
  duration: tags.unit,
  fiscal: tags.special(tags.number),
  date: tags.literal,
  enum: tags.constant(tags.name),
  string: tags.string,
  operator: tags.operator,
  pipe: tags.separator,
  punct: tags.punctuation,
  invalid: tags.invalid,
};

/** One colour table (CSS custom properties only) shared by the editor and `sqq.css` (parity-tested). */
export const SQQ_TOKEN_STYLE: Readonly<Record<SqqTokenType, { readonly color: string; readonly fontWeight?: string }>> = {
  stage: { color: "var(--accent)", fontWeight: "500" },
  keyword: { color: "var(--accent)" },
  atom: { color: "var(--series-6)" },
  function: { color: "var(--series-4)" },
  field: { color: "var(--text-strong)" },
  meta: { color: "var(--series-6)" },
  name: { color: "var(--text)" },
  def: { color: "var(--text-muted)" },
  param: { color: "var(--text-muted)" },
  number: { color: "var(--series-3)" },
  duration: { color: "var(--series-3)" },
  fiscal: { color: "var(--series-3)" },
  date: { color: "var(--series-3)" },
  enum: { color: "var(--series-3)" },
  string: { color: "var(--series-7)" },
  operator: { color: "var(--text-muted)" },
  pipe: { color: "var(--text-faint)" },
  punct: { color: "var(--text-faint)" },
  invalid: { color: "var(--warn)" },
};

const parser: StreamParser<SqqScanState> = {
  name: "sqq",
  startState: initialSqqState,
  copyState: (s) => ({ ...s }),
  token(stream, state) {
    const src = stream.string;
    const r = scanMetaTail(src, stream.pos, state) ?? scanSqqToken(src, stream.pos, state);
    stream.pos = Math.max(stream.pos + 1, r.end);
    return r.type;
  },
  tokenTable: TAGS,
};

export const sqqLanguage = StreamLanguage.define(parser);

export const sqqHighlightStyle = HighlightStyle.define(
  (Object.keys(SQQ_TOKEN_STYLE) as SqqTokenType[]).map((t) => ({ tag: TAGS[t], ...SQQ_TOKEN_STYLE[t] })),
);

/** Editor chrome in UI 2.0 tokens; text in the code font token. */
export const sqqEditorTheme = EditorView.theme(
  {
    "&": {
      color: "var(--text)",
      backgroundColor: "var(--surface)",
      fontSize: "var(--fs-data)",
    },
    "&.cm-focused": { outline: "1px solid var(--accent-line)" },
    ".cm-scroller": { fontFamily: "var(--font-code, var(--font-ui))", lineHeight: "1.55" },
    ".cm-content": { padding: "6px 0", caretColor: "var(--accent)" },
    ".cm-line": { padding: "0 8px" },
    ".cm-selectionBackground, &.cm-focused .cm-selectionBackground, ::selection": { backgroundColor: "var(--accent-dim)" },
    ".cm-cursor": { borderLeftColor: "var(--accent)" },
    ".cm-gutters": { backgroundColor: "var(--surface)", color: "var(--text-ghost)", border: "none" },
    ".sqq-err": { textDecoration: "underline wavy var(--down)", backgroundColor: "var(--down-fill)" },
  },
  { dark: true },
);

/** Extensions for a read-only SQQ view (the Builder output, previews). */
export function sqqExtensions(): Extension[] {
  return [sqqLanguage, syntaxHighlighting(sqqHighlightStyle), sqqEditorTheme, EditorView.lineWrapping, EditorState.readOnly.of(true), EditorView.editable.of(false)];
}
