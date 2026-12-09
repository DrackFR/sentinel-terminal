// Static syntax highlighting for the read-only notebook preview: Python through the code editor's
// Python grammar, `%%sqq` cells through the SQQ token splitter. Produces DOM spans (textContent
// only) with `tok-*` classes styled by studio.css.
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

/** Highlights Python source into `target` (spans + text nodes). */
export function highlightPython(source: string, target: HTMLElement): void {
  const tree = pythonLanguage.parser.parse(source);
  highlightCode(
    source,
    tree,
    classHighlighter,
    (text, classes) => {
      if (classes === "") target.append(document.createTextNode(text));
      else target.append(el("span", classes, text));
    },
    () => target.append(document.createTextNode("\n")),
  );
}

/** Highlights a code cell: `%%sqq` cell magic → SQQ tokens, otherwise Python. */
export function highlightCell(source: string, target: HTMLElement): void {
  const first = source.split("\n", 1)[0] ?? "";
  if (/^%%sqq\b/.test(first)) {
    target.append(el("span", "tok-meta", first));
    const rest = source.slice(first.length);
    const split = sqqSplitter();
    if (split === undefined) {
      target.append(document.createTextNode(rest));
      return;
    }
    for (const t of split(rest)) {
      if (t.cls === "") target.append(document.createTextNode(t.text));
      else target.append(el("span", t.cls, t.text));
    }
    return;
  }
  highlightPython(source, target);
}
