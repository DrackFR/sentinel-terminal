// Shared safe markdown renderer (SPEC-0016 §4.11; reused by the SPEC-0018 assistant rail).
//
// Builds DOM nodes with `createElement` and `textContent` only: no HTML string is ever parsed, so
// raw HTML in the source (`<script>`, `<img>`, …) renders as literal text. Whitelist:
//   - blocks: headings `#`…`####`, paragraphs, unordered (`-`, `*`, `+`) and ordered (`1.`) lists with
//     one nesting level (indent ≥ 2 spaces), fenced code blocks (``` or ~~~, optional language) in a
//     `pre.sq-code`, horizontal rules (`---`), blockquotes (`>`);
//   - inline: `*em*`, `**strong**`, `` `code` ``, `[text](target)` (a plain-text span: no `href`, no
//     navigation), backslash escapes.
// Anything else (tables, images, `#####`, HTML) stays literal text. Styles: `.sq-md` (help/markdown.css).
//
// Hostile input is bounded: parsing is linear (no regex with overlapping quantifiers, no rescans),
// the whole source is capped at MARKDOWN_MAX_CHARS, every block at MARKDOWN_MAX_BLOCK_CHARS and one
// render at MARKDOWN_MAX_NODES elements — STRICT: every element of the result, the "… (truncated)"
// notice (`.sq-md__truncated`) included, is created through one budget, and one slot is held back
// for that notice, so a render never holds more than MARKDOWN_MAX_NODES elements. Element nesting
// is bounded too (one list level, no nested quotes, MARKDOWN_MAX_LINK_DEPTH link levels and
// MARKDOWN_MAX_EMPHASIS_DEPTH open emphasis markers per level).
import "./markdown.css";

type ListItem = { text: string; children: ListBlock | undefined };
type ListBlock = { ordered: boolean; start: number; items: ListItem[] };
type Block =
  | { readonly t: "h"; readonly level: 1 | 2 | 3 | 4; readonly text: string }
  | { readonly t: "p"; readonly text: string }
  | { readonly t: "code"; readonly lang: string; readonly text: string }
  | { readonly t: "hr" }
  | { readonly t: "quote"; readonly text: string }
  | ({ readonly t: "list" } & ListBlock);

/** Total source characters rendered; the rest is cut with a visible marker. */
export const MARKDOWN_MAX_CHARS = 60_000;
/** Characters per block (paragraph, heading, list item, code block, quote). */
export const MARKDOWN_MAX_BLOCK_CHARS = 5_000;
/** Elements one render may create, the truncation notice included; the rest stays text or is cut. */
export const MARKDOWN_MAX_NODES = 1_500;
/** Elements left in the current render, not counting the slot held back for the final notice. */
let nodesLeft = MARKDOWN_MAX_NODES - 1;
/** Content was dropped because the element budget ran out (the final notice is then shown). */
let budgetCut = false;
const TRUNCATED = "… (truncated)";

/** Starts a render: the whole budget minus the slot reserved for the final truncation notice. */
function resetBudget(): void {
  nodesLeft = MARKDOWN_MAX_NODES - 1;
  budgetCut = false;
}

/** Creates an element against the budget, or returns undefined (and marks the render cut). */
function make<K extends keyof HTMLElementTagNameMap>(tag: K): HTMLElementTagNameMap[K] | undefined {
  if (nodesLeft <= 0) {
    budgetCut = true;
    return undefined;
  }
  nodesLeft -= 1;
  return document.createElement(tag);
}

/** Fence on a trimmed line (classes do not overlap, so matching is linear). */
const FENCE_RE = /^(`{3,}|~{3,})[ \t]*([\w+#.-]*)$/;
const HEADING_OPEN_RE = /^ {0,3}(#{1,4})[ \t]+/;
const HR_RE = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;
const QUOTE_RE = /^ {0,3}>[ ]?(.*)$/;
const ITEM_RE = /^( *)([-*+]|\d{1,9}[.)])[ \t]+(.*)$/;
/** `# Title ##` → level and text, parsed by hand (trailing `#`s and spaces trimmed linearly). */
function heading(line: string): { level: 1 | 2 | 3 | 4; text: string } | undefined {
  const m = HEADING_OPEN_RE.exec(line);
  if (m === null) return undefined;
  let text = line.slice(m[0].length).trimEnd();
  let k = text.length;
  while (k > 0 && text[k - 1] === "#") k -= 1;
  if (k < text.length && (k === 0 || text[k - 1] === " " || text[k - 1] === "	")) text = text.slice(0, k).trimEnd();
  return { level: (m[1] ?? "#").length as 1 | 2 | 3 | 4, text };
}

/** Leading indentation of at most three spaces (fences, thematic breaks). */
const indentOk = (line: string): boolean => {
  let k = 0;
  while (line[k] === " ") k += 1;
  return k <= 3;
};

/** A closing fence: only `ch`, at least `min` of them. */
function isFenceClose(t: string, ch: string, min: number): boolean {
  if (t.length < min) return false;
  for (let k = 0; k < t.length; k += 1) if (t[k] !== ch) return false;
  return true;
}

function parseBlocks(md: string, allowQuote = true): Block[] {
  const lines = md.replace(/\r\n?/g, "\n").split("\n");
  const blocks: Block[] = [];
  let para: string[] = [];
  let list: ListBlock | undefined;
  let quote: string[] | undefined;
  let blankInList = false;

  const flushPara = (): void => {
    if (para.length > 0) blocks.push({ t: "p", text: para.join(" ") });
    para = [];
  };
  const flushList = (): void => {
    if (list !== undefined) blocks.push({ t: "list", ...list });
    list = undefined;
    blankInList = false;
  };
  const flushQuote = (): void => {
    if (quote !== undefined) blocks.push({ t: "quote", text: quote.join("\n") });
    quote = undefined;
  };
  const flushAll = (): void => {
    flushPara();
    flushList();
    flushQuote();
  };

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i] ?? "";
    const fence = indentOk(line) ? FENCE_RE.exec(line.trim()) : null;
    if (fence !== null) {
      flushAll();
      const marker = fence[1] ?? "```";
      const ch = marker[0] ?? "`";
      const body: string[] = [];
      let j = i + 1;
      for (; j < lines.length; j += 1) {
        const l = lines[j] ?? "";
        if (indentOk(l) && isFenceClose(l.trim(), ch, marker.length)) break;
        body.push(l);
      }
      blocks.push({ t: "code", lang: fence[2] ?? "", text: body.join("\n") });
      i = j;
      continue;
    }
    if (line.trim() === "") {
      flushPara();
      flushQuote();
      if (list !== undefined) blankInList = true;
      continue;
    }
    if (allowQuote) {
      const q = QUOTE_RE.exec(line);
      if (q !== null) {
        flushPara();
        flushList();
        (quote ??= []).push(q[1] ?? "");
        continue;
      }
    }
    flushQuote();
    const item = ITEM_RE.exec(line);
    if (item !== null) {
      const indent = (item[1] ?? "").length;
      const marker = item[2] ?? "-";
      const ordered = /\d/.test(marker);
      const text = item[3] ?? "";
      if (list !== undefined && indent >= 2) {
        const parent = list.items[list.items.length - 1];
        if (parent !== undefined) {
          if (parent.children === undefined || parent.children.ordered !== ordered) {
            parent.children = { ordered, start: ordered ? parseInt(marker, 10) : 1, items: [] };
          }
          parent.children.items.push({ text, children: undefined });
          blankInList = false;
          continue;
        }
      }
      flushPara();
      if (list === undefined || list.ordered !== ordered) {
        flushList();
        list = { ordered, start: ordered ? parseInt(marker, 10) : 1, items: [] };
      }
      list.items.push({ text, children: undefined });
      blankInList = false;
      continue;
    }
    if (list !== undefined && /^ {2,}\S/.test(line)) {
      // Continuation of the last item (or of its last child).
      const last = list.items[list.items.length - 1];
      const target = last?.children?.items[last.children.items.length - 1] ?? last;
      if (target !== undefined) {
        target.text = `${target.text} ${line.trim()}`;
        blankInList = false;
        continue;
      }
    }
    if (list !== undefined && (blankInList || !/^\s/.test(line))) flushList();
    const h = heading(line);
    if (h !== undefined) {
      flushPara();
      blocks.push({ t: "h", level: h.level, text: h.text });
      continue;
    }
    if (HR_RE.test(line)) {
      flushPara();
      blocks.push({ t: "hr" });
      continue;
    }
    para.push(line.trim());
  }
  flushAll();
  return blocks;
}

// ---- Inline ----
//
// One left-to-right pass, linear in the input: emphasis uses a delimiter stack (a closer matches the
// nearest opener, so nothing is ever rescanned and every node is wrapped at most once), code spans
// pair backtick runs of equal length through precomputed run lists, and link candidates use
// precomputed "next `]` / next stop character" tables. Nothing here calls indexOf in a loop.

/** Maximum open emphasis openers (nesting depth) per inline level; further openers stay literal. */
export const MARKDOWN_MAX_EMPHASIS_DEPTH = 8;
/** Maximum nesting of link text re-parsing. */
export const MARKDOWN_MAX_LINK_DEPTH = 4;
const MAX_OPENERS = MARKDOWN_MAX_EMPHASIS_DEPTH;
const MAX_INLINE_DEPTH = MARKDOWN_MAX_LINK_DEPTH;

const isSpace = (c: string | undefined): boolean => c === undefined || c === " " || c === "\t" || c === "\n" || c === "\r";

function isPunct(c: string | undefined): boolean {
  return c !== undefined && /[\\`*_[\]()#+\-.!>~|{}<]/.test(c);
}

interface Opener {
  node: Text;
  count: number;
}

/** Maximal backtick runs of `text`, and for each run length the ascending run starts. */
function backtickRuns(text: string): Map<number, number[]> {
  const byLen = new Map<number, number[]>();
  for (let i = 0; i < text.length; ) {
    if (text.charCodeAt(i) !== 96) {
      i += 1;
      continue;
    }
    let n = 1;
    while (text.charCodeAt(i + n) === 96) n += 1;
    const list = byLen.get(n);
    if (list === undefined) byLen.set(n, [i]);
    else list.push(i);
    i += n;
  }
  return byLen;
}

/** First element of ascending `xs` that is ≥ `min` (binary search), or −1. */
function firstAtLeast(xs: readonly number[], min: number): number {
  let lo = 0;
  let hi = xs.length;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if ((xs[mid] ?? 0) < min) lo = mid + 1;
    else hi = mid;
  }
  return lo < xs.length ? (xs[lo] ?? -1) : -1;
}

/** Link tables: next `]`, next newline and next stop character (`(`, `)` or whitespace) at or after i. */
function linkTables(text: string): { close: Int32Array; nl: Int32Array; stop: Int32Array } {
  const n = text.length;
  const close = new Int32Array(n + 1).fill(-1);
  const nl = new Int32Array(n + 1).fill(-1);
  const stop = new Int32Array(n + 1).fill(-1);
  for (let i = n - 1; i >= 0; i -= 1) {
    const c = text[i];
    close[i] = c === "]" ? i : (close[i + 1] ?? -1);
    nl[i] = c === "\n" ? i : (nl[i + 1] ?? -1);
    stop[i] = c === "(" || c === ")" || isSpace(c) ? i : (stop[i + 1] ?? -1);
  }
  return { close, nl, stop };
}

function appendInline(parent: Node, text: string, depth: number): void {
  let buf = "";
  const flush = (): void => {
    if (buf !== "") parent.appendChild(document.createTextNode(buf));
    buf = "";
  };
  const openers: Opener[] = [];
  let runs: Map<number, number[]> | undefined;
  let links: ReturnType<typeof linkTables> | undefined;
  let i = 0;
  while (i < text.length) {
    if (nodesLeft <= 0) {
      // Element budget spent: the rest of the block stays literal text.
      buf += text.slice(i);
      break;
    }
    const c = text[i] as string;
    if (c === "\\" && isPunct(text[i + 1])) {
      buf += text[i + 1];
      i += 2;
      continue;
    }
    if (c === "`") {
      let n = 1;
      while (text[i + n] === "`") n += 1;
      runs ??= backtickRuns(text);
      const end = firstAtLeast(runs.get(n) ?? [], i + n);
      const code = end >= 0 ? make("code") : undefined;
      if (code !== undefined) {
        flush();
        code.className = "sq-md__code";
        const raw = text.slice(i + n, end);
        code.textContent = raw.length > 2 && raw.startsWith(" ") && raw.endsWith(" ") ? raw.slice(1, -1) : raw;
        parent.appendChild(code);
        i = end + n;
        continue;
      }
      buf += "`".repeat(n);
      i += n;
      continue;
    }
    if (c === "*") {
      let n = 1;
      while (text[i + n] === "*") n += 1;
      const before = i > 0 ? text[i - 1] : undefined;
      const after = text[i + n];
      const canOpen = !isSpace(after);
      const canClose = before !== undefined && !isSpace(before);
      let left = n;
      if (canClose && openers.length > 0) {
        flush();
        while (left > 0 && openers.length > 0) {
          const o = openers[openers.length - 1] as Opener;
          const use = o.count >= 2 && left >= 2 ? 2 : 1;
          const wrap = make(use === 2 ? "strong" : "em");
          if (wrap === undefined) break;
          // Everything after the opener's node is this span's content (siblings in `parent`).
          while (o.node.nextSibling !== null) wrap.appendChild(o.node.nextSibling);
          parent.appendChild(wrap);
          o.count -= use;
          left -= use;
          if (o.count === 0) {
            o.node.remove();
            openers.pop();
          } else o.node.data = "*".repeat(o.count);
        }
      }
      if (left > 0) {
        if (canOpen && openers.length < MAX_OPENERS) {
          // An opener holds at most three markers (strong + em, two wraps); extra markers stay literal,
          // so one long run cannot build a deep chain of nested elements.
          const keep = Math.min(left, 3);
          buf += "*".repeat(left - keep);
          flush();
          const node = document.createTextNode("*".repeat(keep));
          parent.appendChild(node);
          openers.push({ node, count: keep });
        } else buf += "*".repeat(left);
      }
      i += n;
      continue;
    }
    if (c === "[" && depth < MAX_INLINE_DEPTH) {
      links ??= linkTables(text);
      const close = links.close[i + 1] ?? -1;
      const nl = links.nl[i + 1] ?? -1;
      if (close > i + 1 && (nl < 0 || nl > close) && text[close + 1] === "(") {
        const stop = links.stop[close + 2] ?? -1;
        const span = stop >= 0 && text[stop] === ")" ? make("span") : undefined;
        if (span !== undefined) {
          flush();
          span.className = "sq-md__link";
          const target = text.slice(close + 2, stop);
          if (target !== "") span.title = target;
          appendInline(span, text.slice(i + 1, close), depth + 1);
          parent.appendChild(span);
          i = stop + 1;
          continue;
        }
      }
    }
    buf += c;
    i += 1;
  }
  flush();
  // Unmatched openers stay as the literal text they already are.
}

// ---- Rendering ----

/** The final "… (truncated)" notice: uses the slot every render holds back for it. */
function finalNotice(tag: "span" | "p"): HTMLElement {
  const m = document.createElement(tag);
  m.className = "sq-md__truncated";
  m.textContent = TRUNCATED;
  return m;
}

/** A block-level "… (truncated)" marker from the budget (the final notice covers a refusal). */
function appendMarker(into: Node, sep: boolean): void {
  const m = make("span");
  if (m === undefined) return;
  m.className = "sq-md__truncated";
  m.textContent = TRUNCATED;
  if (sep) into.appendChild(document.createTextNode(" "));
  into.appendChild(m);
}

/** Inline content of one block, capped at MARKDOWN_MAX_BLOCK_CHARS with a visible marker. */
function blockInline(into: Node, text: string): void {
  if (text.length <= MARKDOWN_MAX_BLOCK_CHARS) {
    appendInline(into, text, 0);
    return;
  }
  appendInline(into, text.slice(0, MARKDOWN_MAX_BLOCK_CHARS), 0);
  appendMarker(into, true);
}

function renderList(b: ListBlock): HTMLElement | undefined {
  const list = make(b.ordered ? "ol" : "ul");
  if (list === undefined) return undefined;
  if (b.ordered && b.start !== 1) (list as HTMLOListElement).start = b.start;
  for (const it of b.items) {
    const li = make("li");
    if (li === undefined) break;
    blockInline(li, it.text);
    if (it.children !== undefined) {
      const sub = renderList({ ...it.children, items: it.children.items.map((c) => ({ text: c.text, children: undefined })) });
      if (sub !== undefined) li.appendChild(sub);
    }
    list.appendChild(li);
  }
  return list;
}

/** Renders blocks until the element budget is spent; returns true when blocks were cut. */
function renderBlocks(blocks: readonly Block[], into: Node): boolean {
  for (const b of blocks) {
    if (nodesLeft <= 0) {
      budgetCut = true;
      return true;
    }
    switch (b.t) {
      case "h": {
        const h = make(`h${b.level}`);
        if (h === undefined) return true;
        blockInline(h, b.text);
        into.appendChild(h);
        break;
      }
      case "p": {
        const p = make("p");
        if (p === undefined) return true;
        blockInline(p, b.text);
        into.appendChild(p);
        break;
      }
      case "code": {
        // A code block is two elements: never start one that cannot be finished.
        if (nodesLeft < 2) {
          budgetCut = true;
          return true;
        }
        const pre = make("pre") as HTMLPreElement;
        pre.className = "sq-code sq-md__pre";
        if (b.lang !== "") pre.dataset["lang"] = b.lang;
        const code = make("code") as HTMLElement;
        code.textContent = b.text.length > MARKDOWN_MAX_BLOCK_CHARS ? b.text.slice(0, MARKDOWN_MAX_BLOCK_CHARS) : b.text;
        pre.appendChild(code);
        if (b.text.length > MARKDOWN_MAX_BLOCK_CHARS) appendMarker(pre, false);
        into.appendChild(pre);
        break;
      }
      case "hr": {
        const hr = make("hr");
        if (hr === undefined) return true;
        into.appendChild(hr);
        break;
      }
      case "quote": {
        const q = make("blockquote");
        if (q === undefined) return true;
        const cut = renderBlocks(parseBlocks(b.text, false), q);
        into.appendChild(q);
        if (cut) return true;
        break;
      }
      case "list": {
        const list = renderList(b);
        if (list === undefined) return true;
        into.appendChild(list);
        break;
      }
    }
  }
  return false;
}

/** Renders block markdown into a fragment (wrap it in an element with class `sq-md` for styles). */
export function renderMarkdown(md: string): DocumentFragment {
  const frag = document.createDocumentFragment();
  const long = md.length > MARKDOWN_MAX_CHARS;
  resetBudget();
  const cut = renderBlocks(parseBlocks(long ? md.slice(0, MARKDOWN_MAX_CHARS) : md), frag);
  if (long || cut || budgetCut) frag.appendChild(finalNotice("p"));
  return frag;
}

/** Whitespace runs that contain a line break become one space (linear, no regex backtracking). */
function oneLine(text: string): string {
  let out = "";
  let ws = "";
  let broke = false;
  for (let i = 0; i < text.length; i += 1) {
    const c = text[i] as string;
    if (c === " " || c === "\t" || c === "\n" || c === "\r") {
      ws += c;
      if (c === "\n" || c === "\r") broke = true;
      continue;
    }
    if (ws !== "") out += broke ? " " : ws;
    ws = "";
    broke = false;
    out += c;
  }
  return ws === "" ? out : out + (broke ? " " : ws);
}

/** Renders one line of inline markdown (emphasis, code, link text) — e.g. a one-line description. */
export function renderInlineMarkdown(text: string): DocumentFragment {
  const frag = document.createDocumentFragment();
  resetBudget();
  // Only the first block's worth is ever shown, so only that much is normalised.
  const cap = 2 * MARKDOWN_MAX_BLOCK_CHARS;
  blockInline(frag, oneLine(text.length > cap ? text.slice(0, cap) : text));
  if (budgetCut) frag.append(" ", finalNotice("span"));
  return frag;
}

/** A `div.sq-md` (plus `className`) holding the rendered markdown. */
export function markdownElement(md: string, className?: string): HTMLDivElement {
  const div = document.createElement("div");
  div.className = className === undefined || className === "" ? "sq-md" : `sq-md ${className}`;
  div.appendChild(renderMarkdown(md));
  return div;
}

/** Source text of the first paragraph (for one-line summaries; inline markdown kept). */
export function firstParagraph(md: string): string {
  const p = parseBlocks(md.length > MARKDOWN_MAX_CHARS ? md.slice(0, MARKDOWN_MAX_CHARS) : md).find((b): b is Extract<Block, { t: "p" }> => b.t === "p");
  return p?.text ?? "";
}

/** Text of the first level-1 heading, if any (article titles). */
export function markdownTitle(md: string): string | undefined {
  const h = parseBlocks(md.length > MARKDOWN_MAX_CHARS ? md.slice(0, MARKDOWN_MAX_CHARS) : md).find((b): b is Extract<Block, { t: "h" }> => b.t === "h" && b.level === 1);
  return h === undefined ? undefined : plainInline(h.text);
}

/** Inline markdown reduced to plain text (no markers). */
export function plainInline(text: string): string {
  const span = document.createElement("span");
  resetBudget();
  blockInline(span, text);
  return span.textContent ?? "";
}
