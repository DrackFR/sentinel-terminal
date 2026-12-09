// Static syntax highlighting for the read-only notebook preview: Python through the code editor's
// Python grammar, `%%sqq` cells through the SQQ token splitter. Produces a line/token model and DOM
// spans (textContent only) with `tok-*` / `sqq-tok--*` classes styled by studio.css and sqq.css.
// Call names, decorators and assignment targets get their own classes on top of the grammar tags.
import { pythonLanguage } from "@codemirror/lang-python";
import { classHighlighter, highlightCode } from "@lezer/highlight";
import { el } from "../shared/dom";

const sqqModules: Readonly<Record<string, unknown>> = import.meta.glob("../sqq/language.ts", { eager: true });

type SqqSplitter = (text: string) => readonly { readonly text: string; readonly cls: string }[];

function sqqSplitter(): SqqSplitter | undefined {
  for (const m of Object.values(sqqModules)) {
    const f = typeof m === "object" && m !== null ? (m as Record<string, unknown>)["highlightSqq"] : undefined;
    if (typeof f === "function") return f as SqqSplitter;
  }
  return undefined;
}

export interface CodeToken {
  readonly text: string;
  /** Space-separated classes ("" = plain text). */
  readonly cls: string;
}
export type CodeLine = readonly CodeToken[];

const NAME_CLS = /\btok-(variableName|propertyName)\b/;

/** Python source → tokens (newlines kept as their own "\n" tokens). */
function pythonTokens(source: string): CodeToken[] {
  const raw: CodeToken[] = [];
  const tree = pythonLanguage.parser.parse(source);
  highlightCode(
    source,
    tree,
    classHighlighter,
    (text, classes) => raw.push({ text, cls: classes }),
    () => raw.push({ text: "\n", cls: "" }),
  );
  // Refinements the grammar tags do not carry: calls `name(`, decorators `@name`, assignment targets.
  const out: CodeToken[] = [];
  let lineStart = true;
  for (let i = 0; i < raw.length; i += 1) {
    const t = raw[i] as CodeToken;
    const next = raw[i + 1];
    let cls = t.cls;
    if (NAME_CLS.test(cls) && next !== undefined && next.text.startsWith("(")) cls = `${cls} tok-call`;
    const prev = out[out.length - 1];
    if (prev !== undefined && prev.text === "@" && NAME_CLS.test(cls) && /tok-decorator/.test(prev.cls)) cls = `${cls} tok-decorator`;
    if (lineStart && t.text === "@") cls = `${cls} tok-decorator`.trim();
    if (lineStart && /\btok-variableName\b/.test(cls) && next !== undefined && /^\s*=(?!=)/.test(next.text + (raw[i + 2]?.text ?? ""))) cls = `${cls} tok-assign`;
    out.push({ text: t.text, cls });
    if (t.text === "\n") lineStart = true;
    else if (t.text.trim() !== "") lineStart = false;
  }
  return out;
}

/** A code cell (`%%sqq` magic → SQQ tokens, otherwise Python) as tokens. */
export function cellTokens(source: string): CodeToken[] {
  const first = source.split("\n", 1)[0] ?? "";
  if (/^%%sqq\b/.test(first)) {
    const out: CodeToken[] = [{ text: "%%sqq", cls: "tok-magic" }];
    const args = first.slice(5);
    if (args !== "") out.push({ text: args, cls: "tok-magic-args" });
    const rest = source.slice(first.length);
    const split = sqqSplitter();
    if (split === undefined) out.push({ text: rest, cls: "" });
    else for (const t of split(rest)) out.push({ text: t.text, cls: t.cls });
    return out;
  }
  return pythonTokens(source);
}

/** Splits tokens into lines (multi-line tokens such as triple-quoted strings are cut per line). */
export function toLines(tokens: readonly CodeToken[]): CodeLine[] {
  const lines: CodeToken[][] = [[]];
  for (const t of tokens) {
    const parts = t.text.split("\n");
    parts.forEach((p, i) => {
      if (i > 0) lines.push([]);
      if (p !== "") (lines[lines.length - 1] as CodeToken[]).push({ text: p, cls: t.cls });
    });
  }
  return lines;
}

const INDENT = 4;

/**
 * Renders one line: leading whitespace becomes indentation-guide spans (one per 4 columns, a
 * hairline left border each), then the token spans.
 */
export function renderLine(line: CodeLine, target: HTMLElement): void {
  let lead = 0;
  let started = false;
  for (const t of line) {
    if (!started) {
      const m = /^ */.exec(t.text)?.[0].length ?? 0;
      if (m === t.text.length) {
        lead += m;
        continue;
      }
      lead += m;
      started = true;
      const guides = Math.floor(lead / INDENT);
      for (let g = 0; g < guides; g += 1) target.append(el("span", "sq-ind", " ".repeat(INDENT)));
      const restLead = lead - guides * INDENT;
      if (restLead > 0) target.append(document.createTextNode(" ".repeat(restLead)));
      const text = t.text.slice(m);
      if (t.cls === "") target.append(document.createTextNode(text));
      else target.append(el("span", t.cls, text));
      continue;
    }
    if (t.cls === "") target.append(document.createTextNode(t.text));
    else target.append(el("span", t.cls, t.text));
  }
  if (!started && lead > 0) target.append(document.createTextNode(" ".repeat(lead)));
}

/** Highlights Python source into `target` (spans + text nodes, newlines as text). */
export function highlightPython(source: string, target: HTMLElement): void {
  for (const t of pythonTokens(source)) {
    if (t.cls === "") target.append(document.createTextNode(t.text));
    else target.append(el("span", t.cls, t.text));
  }
}

/** Highlights a code cell into `target` as flat spans (`%%sqq` cell magic → SQQ tokens, otherwise Python). */
export function highlightCell(source: string, target: HTMLElement): void {
  for (const t of cellTokens(source)) {
    if (t.cls === "") target.append(document.createTextNode(t.text));
    else target.append(el("span", t.cls, t.text));
  }
}
