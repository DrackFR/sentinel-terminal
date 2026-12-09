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
import "../help/markdown.css";

type ListItem = { text: string; children: ListBlock | undefined };
type ListBlock = { ordered: boolean; start: number; items: ListItem[] };
type Block =
  | { readonly t: "h"; readonly level: 1 | 2 | 3 | 4; readonly text: string }
  | { readonly t: "p"; readonly text: string }
  | { readonly t: "code"; readonly lang: string; readonly text: string }
  | { readonly t: "hr" }
  | { readonly t: "quote"; readonly text: string }
  | ({ readonly t: "list" } & ListBlock);

const FENCE_RE = /^ {0,3}(`{3,}|~{3,})\s*([\w+#.-]*)\s*$/;
const HEADING_RE = /^ {0,3}(#{1,4})[ \t]+(.*?)(?:[ \t]+#+)?[ \t]*$/;
const HR_RE = /^ {0,3}([-*_])(?:[ \t]*\1){2,}[ \t]*$/;
const QUOTE_RE = /^ {0,3}>[ ]?(.*)$/;
const ITEM_RE = /^( *)([-*+]|\d{1,9}[.)])[ \t]+(.*)$/;
/** Maximum nesting of inline emphasis (keeps adversarial input linear-ish). */
const MAX_INLINE_DEPTH = 4;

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
    const fence = FENCE_RE.exec(line);
    if (fence !== null) {
      flushAll();
      const marker = fence[1] ?? "```";
      const body: string[] = [];
      let j = i + 1;
      for (; j < lines.length; j += 1) {
        const l = lines[j] ?? "";
        if (new RegExp(`^ {0,3}${marker[0] === "`" ? "`" : "~"}{${marker.length},}\\s*$`).test(l)) break;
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
    const h = HEADING_RE.exec(line);
    if (h !== null) {
      flushPara();
      blocks.push({ t: "h", level: (h[1] ?? "#").length as 1 | 2 | 3 | 4, text: h[2] ?? "" });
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

function isPunct(c: string | undefined): boolean {
  return c !== undefined && /[\\`*_[\]()#+\-.!>~|{}<]/.test(c);
}

/** Index of the closing `delim` after `from`, requiring a non-space character just before it. */
function findClose(text: string, delim: string, from: number): number {
  let j = text.indexOf(delim, from);
  while (j >= 0) {
    const before = text[j - 1];
    const doubled = delim === "*" && (text[j + 1] === "*" || before === "*");
    if (j > from && before !== " " && before !== "\\" && !doubled) return j;
    j = text.indexOf(delim, j + delim.length);
  }
  return -1;
}

function appendInline(parent: Node, text: string, depth: number): void {
  let buf = "";
  const flush = (): void => {
    if (buf !== "") parent.appendChild(document.createTextNode(buf));
    buf = "";
  };
  let i = 0;
  while (i < text.length) {
    const c = text[i] as string;
    if (c === "\\" && isPunct(text[i + 1])) {
      buf += text[i + 1];
      i += 2;
      continue;
    }
    if (c === "`") {
      let n = 1;
      while (text[i + n] === "`") n += 1;
      const fence = "`".repeat(n);
      const end = text.indexOf(fence, i + n);
      if (end > i + n - 1 && text[end + n] !== "`") {
        flush();
        const code = document.createElement("code");
        code.className = "sq-md__code";
        const raw = text.slice(i + n, end);
        code.textContent = raw.length > 2 && raw.startsWith(" ") && raw.endsWith(" ") ? raw.slice(1, -1) : raw;
        parent.appendChild(code);
        i = end + n;
        continue;
      }
      buf += fence;
      i += n;
      continue;
    }
    if (c === "*" && depth < MAX_INLINE_DEPTH) {
      const strong = text[i + 1] === "*";
      const delim = strong ? "**" : "*";
      const startAt = i + delim.length;
      const next = text[startAt];
      if (next !== undefined && next !== " " && next !== "*") {
        const end = strong ? text.indexOf("**", startAt + 1) : findClose(text, "*", startAt);
        if (end > startAt && text[end - 1] !== " ") {
          flush();
          const node = document.createElement(strong ? "strong" : "em");
          appendInline(node, text.slice(startAt, end), depth + 1);
          parent.appendChild(node);
          i = end + delim.length;
          continue;
        }
      }
    }
    if (c === "[") {
      const m = /^\[([^\]\n]+)\]\(([^()\s]*)\)/.exec(text.slice(i));
      if (m !== null) {
        flush();
        const span = document.createElement("span");
        span.className = "sq-md__link";
        if ((m[2] ?? "") !== "") span.title = m[2] ?? "";
        appendInline(span, m[1] ?? "", depth + 1);
        parent.appendChild(span);
        i += m[0].length;
        continue;
      }
    }
    buf += c;
    i += 1;
  }
  flush();
}

// ---- Rendering ----

function renderList(b: ListBlock): HTMLElement {
  const list = document.createElement(b.ordered ? "ol" : "ul");
  if (b.ordered && b.start !== 1) (list as HTMLOListElement).start = b.start;
  for (const it of b.items) {
    const li = document.createElement("li");
    appendInline(li, it.text, 0);
    if (it.children !== undefined) li.appendChild(renderList({ ...it.children, items: it.children.items.map((c) => ({ text: c.text, children: undefined })) }));
    list.appendChild(li);
  }
  return list;
}

function renderBlocks(blocks: readonly Block[], into: Node): void {
  for (const b of blocks) {
    switch (b.t) {
      case "h": {
        const h = document.createElement(`h${b.level}`);
        appendInline(h, b.text, 0);
        into.appendChild(h);
        break;
      }
      case "p": {
        const p = document.createElement("p");
        appendInline(p, b.text, 0);
        into.appendChild(p);
        break;
      }
      case "code": {
        const pre = document.createElement("pre");
        pre.className = "sq-code sq-md__pre";
        if (b.lang !== "") pre.dataset["lang"] = b.lang;
        const code = document.createElement("code");
        code.textContent = b.text;
        pre.appendChild(code);
        into.appendChild(pre);
        break;
      }
      case "hr":
        into.appendChild(document.createElement("hr"));
        break;
      case "quote": {
        const q = document.createElement("blockquote");
        renderBlocks(parseBlocks(b.text, false), q);
        into.appendChild(q);
        break;
      }
      case "list":
        into.appendChild(renderList(b));
        break;
    }
  }
}

/** Renders block markdown into a fragment (wrap it in an element with class `sq-md` for styles). */
export function renderMarkdown(md: string): DocumentFragment {
  const frag = document.createDocumentFragment();
  renderBlocks(parseBlocks(md), frag);
  return frag;
}

/** Renders one line of inline markdown (emphasis, code, link text) — e.g. a one-line description. */
export function renderInlineMarkdown(text: string): DocumentFragment {
  const frag = document.createDocumentFragment();
  appendInline(frag, text.replace(/\s*\n\s*/g, " "), 0);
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
  const p = parseBlocks(md).find((b): b is Extract<Block, { t: "p" }> => b.t === "p");
  return p?.text ?? "";
}

/** Text of the first level-1 heading, if any (article titles). */
export function markdownTitle(md: string): string | undefined {
  const h = parseBlocks(md).find((b): b is Extract<Block, { t: "h" }> => b.t === "h" && b.level === 1);
  return h === undefined ? undefined : plainInline(h.text);
}

/** Inline markdown reduced to plain text (no markers). */
export function plainInline(text: string): string {
  const span = document.createElement("span");
  appendInline(span, text, 0);
  return span.textContent ?? "";
}
