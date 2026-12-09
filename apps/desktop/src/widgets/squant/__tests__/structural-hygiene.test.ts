// SPEC-0016 §7 M1 pack hygiene, structural half (review round 3, item 7). The regex rules of
// `pack-hygiene.test.ts` match spellings; these rules read the TypeScript syntax tree, so a sink is
// caught however its name is spelled: element access with a string (`el["innerHTML"]`), a key built by
// concatenation (`"inner" + "HTML"`) or bound to a `const`, an object-literal key (`Object.assign(el,
// { innerHTML })`), `Reflect.set`, string-argument timers, `Function`/`eval` by any reference, and
// colour strings assembled from pieces (`"hs" + "l("`, `` `#${hex}` ``, `` `${FN_RGBA}(…)` ``, a named
// colour behind a `const`). Constant folding covers string literals, templates, `+` and `const`
// bindings of the same file. Only `shared/colour.ts` (the audited colour module) is exempt from the
// colour rules. A self-check feeds every evasion listed in the review to the checker.
import ts from "typescript";
import { describe, expect, it } from "vitest";
import { COLOUR_MODULE } from "./hygiene-rules";

interface Fs {
  readFileSync(p: URL, enc: string): string;
  readdirSync(p: URL, opts: { recursive: boolean }): string[];
  statSync(p: URL): { isFile(): boolean };
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;
const packDir = new URL("../", import.meta.url);

/** DOM sinks that parse markup, inject style or write documents. */
const SINKS = new Set(["innerHTML", "outerHTML", "insertAdjacentHTML", "setHTMLUnsafe", "parseHTMLUnsafe", "createContextualFragment", "srcdoc", "cssText", "parseFromString"]);
const DOC_WRITERS = new Set(["write", "writeln"]);
const TIMERS = new Set(["setTimeout", "setInterval"]);
const CODE_EVAL = new Set(["eval", "Function"]);
const NAMED_COLOURS = new Set(
  "white black red green blue yellow orange purple pink gray grey silver gold navy teal maroon olive lime aqua cyan magenta fuchsia brown beige ivory khaki coral salmon tomato crimson indigo violet orchid plum tan wheat azure lavender turquoise chocolate firebrick darkred darkblue darkgreen darkgray darkgrey lightgray lightgrey lightblue lightgreen whitesmoke gainsboro canvastext buttontext highlight transparent currentcolor".split(" "),
);
const COLOUR_PROPS = /^(fillStyle|strokeStyle|shadowColor|color|background|backgroundColor|borderColor|outlineColor|fill|stroke|[a-z]*Colou?r)$/;
const COLOUR_FN = /(?:^|[^\w-])(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\s*\(/i;
const UNKNOWN = "\u0000";

type Consts = Map<string, string>;

/** The constant string value of an expression, or undefined. */
function fold(e: ts.Expression, consts: Consts): string | undefined {
  if (ts.isStringLiteral(e) || ts.isNoSubstitutionTemplateLiteral(e)) return e.text;
  if (ts.isParenthesizedExpression(e)) return fold(e.expression, consts);
  if (ts.isAsExpression(e) || ts.isSatisfiesExpression(e)) return fold(e.expression, consts);
  if (ts.isIdentifier(e)) return consts.get(e.text);
  if (ts.isBinaryExpression(e) && e.operatorToken.kind === ts.SyntaxKind.PlusToken) {
    const a = fold(e.left, consts);
    const b = fold(e.right, consts);
    return a !== undefined && b !== undefined ? a + b : undefined;
  }
  if (ts.isTemplateExpression(e)) {
    let s = e.head.text;
    for (const span of e.templateSpans) {
      const v = fold(span.expression, consts);
      if (v === undefined) return undefined;
      s += v + span.literal.text;
    }
    return s;
  }
  return undefined;
}

/** The string shape of an expression: constant parts folded, unknown parts as U+0000. */
function shape(e: ts.Expression, consts: Consts): string {
  const v = fold(e, consts);
  if (v !== undefined) return v;
  if (ts.isParenthesizedExpression(e)) return shape(e.expression, consts);
  if (ts.isBinaryExpression(e) && e.operatorToken.kind === ts.SyntaxKind.PlusToken) return shape(e.left, consts) + shape(e.right, consts);
  if (ts.isTemplateExpression(e)) return e.head.text + e.templateSpans.map((s) => shape(s.expression, consts) + s.literal.text).join("");
  return UNKNOWN;
}

const isStringish = (e: ts.Expression): boolean =>
  ts.isStringLiteral(e) || ts.isNoSubstitutionTemplateLiteral(e) || ts.isTemplateExpression(e) || (ts.isBinaryExpression(e) && e.operatorToken.kind === ts.SyntaxKind.PlusToken);

/** The member name of a property / element access (folded when computed). */
function memberName(e: ts.Expression, consts: Consts): string | undefined {
  if (ts.isPropertyAccessExpression(e)) return e.name.text;
  if (ts.isElementAccessExpression(e)) return fold(e.argumentExpression, consts);
  return undefined;
}

/** The callee name of a call: `f(…)`, `a.f(…)`, `a["f"](…)`. */
function calleeName(e: ts.Expression, consts: Consts): string | undefined {
  const x = ts.isParenthesizedExpression(e) ? e.expression : e;
  if (ts.isIdentifier(x)) return x.text;
  return memberName(x, consts);
}

/** Every structural violation of one file (pack-relative path). */
export function checkStructure(rel: string, text: string): string[] {
  const sf = ts.createSourceFile(rel, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const consts: Consts = new Map();
  // Two passes so `const B = A + "x"` resolves when A is declared first or later.
  for (let pass = 0; pass < 2; pass += 1) {
    const collect = (n: ts.Node): void => {
      if (ts.isVariableDeclarationList(n) && (n.flags & ts.NodeFlags.Const) !== 0) {
        for (const d of n.declarations) {
          if (ts.isIdentifier(d.name) && d.initializer !== undefined) {
            const v = fold(d.initializer, consts);
            if (v !== undefined) consts.set(d.name.text, v);
          }
        }
      }
      ts.forEachChild(n, collect);
    };
    collect(sf);
  }
  const colourExempt = rel === COLOUR_MODULE;
  const out: string[] = [];
  const at = (n: ts.Node, rule: string): void => {
    const { line } = sf.getLineAndCharacterOfPosition(n.getStart(sf));
    out.push(`${rel}:${line + 1} ${rule}`);
  };
  const namedColour = (e: ts.Expression): boolean => {
    const v = fold(e, consts);
    return v !== undefined && NAMED_COLOURS.has(v.trim().toLowerCase());
  };

  const visit = (n: ts.Node): void => {
    // Sinks through any member access (dot, string element access, folded or const-bound key).
    if ((ts.isPropertyAccessExpression(n) || ts.isElementAccessExpression(n)) && !ts.isCallExpression(n.parent)) {
      const name = memberName(n, consts);
      if (name !== undefined && SINKS.has(name)) at(n, `sink "${name}"`);
    }
    // Object-literal keys feeding Object.assign / Reflect / spreads.
    if ((ts.isPropertyAssignment(n) || ts.isShorthandPropertyAssignment(n)) && n.name !== undefined) {
      const key = ts.isIdentifier(n.name) || ts.isStringLiteral(n.name) ? n.name.text : ts.isComputedPropertyName(n.name) ? fold(n.name.expression, consts) : undefined;
      // `style` keys are flagged when they carry text (CSS); chart-engine enums (LineStyle) are numbers.
      const textValue = ts.isPropertyAssignment(n) && (isStringish(n.initializer) || fold(n.initializer, consts) !== undefined);
      if (key !== undefined && (SINKS.has(key) || (key === "style" && (textValue || ts.isShorthandPropertyAssignment(n))))) at(n, `object key "${key}"`);
      if (!colourExempt && key !== undefined && COLOUR_PROPS.test(key) && ts.isPropertyAssignment(n) && namedColour(n.initializer)) at(n, "named colour");
    }
    if (ts.isBinaryExpression(n) && n.operatorToken.kind === ts.SyntaxKind.EqualsToken) {
      const name = memberName(n.left, consts);
      if (name === "style") at(n, "style property assignment");
      if (name !== undefined && SINKS.has(name)) at(n, `assignment to "${name}"`);
      if (!colourExempt && name !== undefined && COLOUR_PROPS.test(name) && namedColour(n.right)) at(n, "named colour");
    }
    if (ts.isCallExpression(n) || ts.isNewExpression(n)) {
      const name = calleeName(n.expression, consts);
      const args = n.arguments ?? ts.factory.createNodeArray<ts.Expression>();
      const a0 = args[0];
      const a1 = args[1];
      if (name !== undefined && SINKS.has(name)) at(n, `call "${name}"`);
      if (name !== undefined && DOC_WRITERS.has(name)) {
        const obj = ts.isPropertyAccessExpression(n.expression) || ts.isElementAccessExpression(n.expression) ? n.expression.expression.getText(sf) : "";
        if (/(^|\.)document$/.test(obj)) at(n, `document.${name}`);
      }
      if (name !== undefined && TIMERS.has(name) && a0 !== undefined && (isStringish(a0) || fold(a0, consts) !== undefined)) at(n, `string ${name}`);
      if (name !== undefined && CODE_EVAL.has(name)) at(n, `dynamic code "${name}"`);
      if (name === "constructor" && a0 !== undefined && (isStringish(a0) || fold(a0, consts) !== undefined)) at(n, "dynamic code via constructor");
      if ((name === "setAttribute" || name === "setAttributeNS") && a0 !== undefined) {
        const attr = fold(name === "setAttributeNS" ? (a1 ?? a0) : a0, consts)?.toLowerCase();
        if (attr !== undefined && (attr === "style" || attr === "srcdoc" || attr.startsWith("on"))) at(n, `setAttribute("${attr}")`);
      }
      if (name === "set" && n.expression.getText(sf).startsWith("Reflect") && a1 !== undefined) {
        const key = fold(a1, consts);
        if (key !== undefined && (SINKS.has(key) || key === "style")) at(n, `Reflect.set "${key}"`);
      }
      if (!colourExempt && name === "setProperty" && a0 !== undefined && a1 !== undefined) {
        const prop = fold(a0, consts) ?? "";
        if (/(^|-)colou?r$|^(fill|stroke|background)$/.test(prop) && namedColour(a1)) at(n, "named colour via setProperty");
      }
      if (!colourExempt && name === "addColorStop" && a1 !== undefined && namedColour(a1)) at(n, "named colour stop");
    }
    // `eval` / `Function` referenced as values (aliases, `(0, eval)`, `globalThis.Function`).
    if (ts.isIdentifier(n) && CODE_EVAL.has(n.text)) {
      const p = n.parent;
      const isTypeRef = ts.isTypeReferenceNode(p) || ts.isExpressionWithTypeArguments(p) || ts.isTypeQueryNode(p);
      const isMemberName = (ts.isPropertyAccessExpression(p) && p.name === n) || (ts.isPropertyAssignment(p) && p.name === n) || ts.isPropertySignature(p) || ts.isMethodDeclaration(p);
      const isCallee = ts.isCallExpression(p) && p.expression === n;
      if (!isTypeRef && !isMemberName && !isCallee) at(n, `reference to "${n.text}"`);
    }
    if (ts.isPropertyAccessExpression(n) && CODE_EVAL.has(n.name.text) && !ts.isCallExpression(n.parent)) at(n, `reference to "${n.name.text}"`);
    // Colour strings built from pieces (outermost string-ish expressions only).
    if (!colourExempt && ts.isExpression(n) && isStringish(n) && !(ts.isBinaryExpression(n.parent) && n.parent.operatorToken.kind === ts.SyntaxKind.PlusToken) && !ts.isTemplateSpan(n.parent)) {
      const s = shape(n, consts);
      if (COLOUR_FN.test(s)) at(n, "colour function string");
      else if (s.includes(`#${UNKNOWN}`)) at(n, "hex colour built from a value");
      else if (/#[0-9a-fA-F]{3,8}(?![\w])/.test(s) && !(ts.isStringLiteral(n) || ts.isNoSubstitutionTemplateLiteral(n))) at(n, "hex colour assembled from pieces");
    }
    ts.forEachChild(n, visit);
  };
  visit(sf);
  return out;
}

function packSources(): { rel: string; text: string }[] {
  return fs
    .readdirSync(packDir, { recursive: true })
    .map((r) => r.split("\\").join("/"))
    .filter((r) => r.endsWith(".ts") && !r.startsWith("__tests__/") && fs.statSync(new URL(r, packDir)).isFile())
    .map((rel) => ({ rel, text: fs.readFileSync(new URL(rel, packDir), "utf-8") }));
}

describe("SQuant pack structural hygiene (TypeScript syntax tree)", () => {
  const sources = packSources();
  it("scans every non-test TypeScript file of the pack", () => {
    expect(sources.length).toBeGreaterThan(80);
    expect(sources.some((s) => s.rel === COLOUR_MODULE)).toBe(true);
  });
  it("has no DOM sink, string timer, dynamic code or assembled colour string however spelled", () => {
    expect(sources.flatMap((s) => checkStructure(s.rel, s.text))).toEqual([]);
  });
});

describe("structural checker self-check (every review evasion is caught)", () => {
  it.each<[string, string]>([
    ["setHTMLUnsafe", "el.setHTMLUnsafe(x);"],
    ["innerHTML by element access", 'el["innerHTML"] = x;'],
    ["innerHTML by concatenated key", 'el["inner" + "HTML"] = x;'],
    ["innerHTML by const key", 'const K = "inner" + "HTML";\nel[K] = x;'],
    ["innerHTML by template key", "el[`innerHTML`] = x;"],
    ["innerHTML through Object.assign", "Object.assign(el, { innerHTML: x });"],
    ["style text through Object.assign", 'Object.assign(el, { style: "color: var(--up)" });'],
    ["innerHTML through Reflect.set", 'Reflect.set(el, "innerHTML", x);'],
    ["outerHTML read-modify", "const h = el.outerHTML;"],
    ["insertAdjacentHTML by element access", 'el["insertAdjacentHTML"]("beforeend", x);'],
    ["style assignment", 'el.style = "color: var(--up)";'],
    ["style by element access", 'el["style"] = s;'],
    ["cssText by element access", 'el.style["cssText"] = s;'],
    ["style attribute by concatenation", 'el.setAttribute("st" + "yle", s);'],
    ["on* attribute", 'el.setAttribute("onclick", s);'],
    ["style attribute through setAttributeNS", 'el.setAttributeNS(null, "style", s);'],
    ["document.write by element access", 'document["write"](x);'],
    ["string setTimeout", 'setTimeout("go()", 10);'],
    ["string setTimeout on window", 'window.setTimeout("go()", 10);'],
    ["template setInterval", "setInterval(`tick()`, 10);"],
    ["concatenated setTimeout", 'setTimeout("go" + n, 10);'],
    ["const-bound setTimeout", 'const C = "go()";\nsetTimeout(C, 10);'],
    ["Function without new", 'const f = Function("return 1");'],
    ["new Function", 'const f = new Function("return 1");'],
    ["Function through globalThis", 'const f = globalThis.Function("return 1");'],
    ["Function by element access", 'const f = window["Function"]("return 1");'],
    ["Function alias", "const F = Function;"],
    ["eval", 'eval("1");'],
    ["indirect eval", '(0, eval)("1");'],
    ["constructor trick", '(() => 0).constructor("return 1");'],
    ["hsl by concatenation", 'ctx.fillStyle = "hs" + "l(" + h + ", 50%, 50%)";'],
    ["rgb by concatenation", 'const c = "rg" + "b(" + r + ", 0, 0)";'],
    ["hex from a value", "ctx.fillStyle = `#${hex}`;"],
    ["hex from concatenation", 'ctx.fillStyle = "#" + hex;'],
    ["hex assembled from constant pieces", 'ctx.fillStyle = "#ff" + "0000";'],
    ["colour function through a const name", 'const FN_RGBA = "rgba";\nctx.fillStyle = `${FN_RGBA}(${r}, 0, 0, 1)`;'],
    ["named colour through a const", 'const W = "white";\nctx.fillStyle = W;'],
    ["named colour by element access", 'const W = "red";\nctx["strokeStyle"] = W;'],
    ["named colour in an options object", 'chart.applyOptions({ lineColor: "white" });'],
    ["named colour via setProperty", 'const P = "color";\nel.style.setProperty(P, "blue");'],
    ["named colour stop", 'g.addColorStop(0, "black");'],
  ])("catches %s", (_name, text) => {
    expect(checkStructure("apps/x.ts", text).length).toBeGreaterThan(0);
  });

  it("exempts only the audited colour module from the colour rules (not from the others)", () => {
    const build = "export const c = (r: number, a: number): string => `rgba(${r}, 0, 0, ${a})`;";
    expect(checkStructure(COLOUR_MODULE, build)).toEqual([]);
    expect(checkStructure("apps/renderers/canvas.ts", build).length).toBeGreaterThan(0);
    expect(checkStructure(COLOUR_MODULE, "el.innerHTML = x;").length).toBeGreaterThan(0);
  });

  it("does not flag the sanctioned patterns", () => {
    const ok = [
      'el.style.setProperty("width", "10px");',
      "setTimeout(() => go(), 0);",
      'ctx.fillStyle = readToken("--accent");',
      "el.dataset[k] = v;",
      "el.textContent = `${n} rows`;",
      'const t: Function | undefined = undefined;',
      "const rank = `#${i + 1}`.length;",
    ].join("\n");
    // `#${…}` is the one deliberate false positive: write rank labels without a leading hash.
    expect(checkStructure("apps/x.ts", ok)).toEqual(["apps/x.ts:7 hex colour built from a value"]);
  });
});
