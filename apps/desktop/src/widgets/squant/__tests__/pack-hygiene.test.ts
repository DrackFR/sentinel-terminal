// SPEC-0016 §7 M1: pack hygiene over index.ts, studio, help, featured, sqq, apps, shared and demo
// (tests excluded). `src/widgets/**` is exempt from the global static-invariants test, so this pack
// polices itself with the same rules plus the A1 naming and code-font rules. Every file of the pack
// is scanned (unknown extensions fail), and a self-test feeds the checker each forbidden sample.
import { describe, expect, it } from "vitest";

interface Fs {
  readFileSync(p: URL, enc: string): string;
  readdirSync(p: URL, opts: { recursive: boolean; withFileTypes?: false }): string[];
  statSync(p: URL): { isFile(): boolean };
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;
const packDir = new URL("../", import.meta.url);

const SCOPED = /^(index\.ts|(studio|help|featured|sqq|apps|shared|demo)\/)/;
/** The only file types the pack may contain. */
const ALLOWED_EXT = /\.(ts|css|md|json)$/;

import { COLOUR_MODULE } from "./hygiene-rules";

export interface Violation {
  readonly rule: string;
  readonly file: string;
}

const strip = (t: string): string => t.replace(/\/\*[\s\S]*?\*\//g, "");
function decls(text: string, prop: string): string[] {
  return [...strip(text).matchAll(new RegExp(`(?<![-\\w])${prop}\\s*:\\s*([^;}]+)`, "g"))].map((m) => (m[1] ?? "").trim());
}

/** CSS named colours (a representative superset of the common ones, plus system keywords). */
const NAMED_COLOURS =
  "white|black|red|green|blue|yellow|orange|purple|pink|gray|grey|silver|gold|navy|teal|maroon|olive|lime|aqua|cyan|magenta|fuchsia|brown|beige|ivory|khaki|coral|salmon|tomato|crimson|indigo|violet|orchid|plum|tan|wheat|azure|lavender|turquoise|chocolate|firebrick|darkred|darkblue|darkgreen|darkgray|darkgrey|lightgray|lightgrey|lightblue|lightgreen|whitesmoke|gainsboro|canvastext|buttontext|highlight";
const COLOUR_PROPS = "fillStyle|strokeStyle|shadowColor|color|background|backgroundColor|borderColor|outlineColor|fill|stroke";
const NAMED_IN_TS = new RegExp(`\\b(?:${COLOUR_PROPS})\\s*=\\s*["'\`](?:${NAMED_COLOURS})["'\`]`, "i");
const NAMED_IN_SET = new RegExp(`setProperty\\(\\s*["'](?:color|background(?:-color)?|border(?:-[a-z]+)?-color|fill|stroke)["']\\s*,\\s*["'](?:${NAMED_COLOURS})["']`, "i");
const NAMED_IN_CSS = new RegExp(`(?<![-\\w])(?:color|background(?:-color)?|border(?:-[a-z]+)?(?:-color)?|outline(?:-color)?|fill|stroke)\\s*:[^;}]*\\b(?:${NAMED_COLOURS})\\b`, "i");

const BANNED_NAMES = /monospace|jetbrains|jupyter|voil[aà]|marimo|bloomberg|bquant|\bbql\b|tradingview|finos|plotly|bqplot|ipywidgets|ipydatagrid|refinitiv|factset|natural earth/i;
/** Prose (articles) never names third-party libraries either; package lists in the environment
 *  manager fixture are data, not prose. */
const BANNED_IN_PROSE = /\bnumpy\b|\bpandas\b|\bscipy\b|\bpyarrow\b|\bpolars\b|\bduckdb\b/i;

/** Returns every rule a single file breaks. Pure: the self-test drives it with planted samples. */
export function checkFile(rel: string, text: string): string[] {
  const out: string[] = [];
  const isCode = /\.(ts|js|mjs|cjs|tsx|jsx)$/.test(rel);
  const isCss = rel.endsWith(".css");
  if (!ALLOWED_EXT.test(rel)) out.push("extension");
  // `shared/colour.ts` is the one audited module that builds colour strings from token values.
  if (rel !== COLOUR_MODULE && /#[0-9a-fA-F]{3,8}\b|\brgba?\(|\bhsla?\(|\boklch\(|\boklab\(|(?<![\w-])(?:lab|lch|hwb)\(|(?<![\w-])color\(/.test(text)) out.push("colour-literal");
  if (NAMED_IN_TS.test(text) || NAMED_IN_SET.test(text) || (isCss && NAMED_IN_CSS.test(strip(text)))) out.push("named-colour");
  if (/\bconsole\.(log|debug|info)\s*\(/.test(text)) out.push("console");
  if (/\bfetch\s*\(|\bWebSocket\b|XMLHttpRequest|\bEventSource\b|navigator\.sendBeacon/.test(text)) out.push("network");
  if (/https?:\/\//.test(text)) out.push("url-literal");
  if (/<table|createElement\(\s*["']table["']\s*\)|\bel\(\s*["']table["']/.test(text)) out.push("table");
  if (/\b(?:inner|outer)HTML\s*\+?=|insertAdjacentHTML|\bDOMParser\b|createContextualFragment|\.srcdoc\b|\bsrcdoc\s*=|document\.write(?:ln)?\s*\(|setAttribute\(\s*["'](?:style|srcdoc|on\w+)["']|\.style\.cssText|\bnew\s+Function\s*\(|\beval\s*\(/.test(text)) out.push("html-injection");
  if (/\bsetHTMLUnsafe\b|\bparseHTMLUnsafe\b|\[\s*["'`](?:inner|outer)HTML["'`]\s*\]|\.style\s*=[^=]|\[\s*["'`]style["'`]\s*\]\s*=[^=]|\b(?:setTimeout|setInterval)\s*\(\s*["'`]|(?<![\w.])Function\s*\(|\bsetAttributeNS\s*\([^,]*,\s*["'](?:style|on\w+)["']/.test(text)) out.push("html-injection");
  if (/clipboard\.read|clipboard-read|readText\s*\(/.test(text)) out.push("clipboard-read");
  if (/\bnew\s+(?:Shared)?Worker\s*\(|\bSharedWorker\b|["']@perspective-dev\/|["']@finos\/perspective/.test(text)) out.push("worker-or-grid-engine");
  if (isCss) {
    const fam = /^(var\(--font-(display|ui|chip)\)|var\(--font-code, var\(--font-ui\)\))$/;
    if (decls(text, "font-family").some((v) => !fam.test(v))) out.push("font-family");
    if (decls(text, "font-size").some((v) => !/^(var\(--fs-[a-z0-9-]+\)|inherit)$/.test(v))) out.push("font-size");
    if (decls(text, "border-radius").some((v) => !/^(var\(--radius\)|var\(--radius-md\)|0|50%)$/.test(v))) out.push("radius");
    if (/gradient\(/.test(strip(text))) out.push("gradient");
    if (/!important/.test(strip(text))) out.push("important");
    if (decls(text, "box-shadow").some((v) => !/^(var\(--glow\)|none)$/.test(v))) out.push("shadow");
    if (/url\(/.test(strip(text))) out.push("css-url");
  }
  if (isCode) {
    if (/setProperty\(\s*["']font-(size|family)["']\s*,\s*["'](?!var\()/.test(text)) out.push("ts-font-token");
    if (/\.font\s*=\s*`(?![^`]*var\(|[^`]*\$\{)/.test(text)) out.push("ts-font-token");
  }
  // No exemption (A1.1: the squant.toml table is `[sandbox]`).
  if (BANNED_NAMES.test(text) || BANNED_NAMES.test(rel)) out.push("third-party-name");
  if (rel.endsWith(".md") && BANNED_IN_PROSE.test(text)) out.push("third-party-name");
  return out;
}

function packFiles(): { rel: string; text: string }[] {
  return fs
    .readdirSync(packDir, { recursive: true })
    .map((rel) => rel.split("\\").join("/"))
    .filter((rel) => SCOPED.test(rel) && !rel.startsWith("__tests__/") && fs.statSync(new URL(rel, packDir)).isFile())
    .map((rel) => ({ rel, text: fs.readFileSync(new URL(rel, packDir), "utf-8") }));
}

const files = packFiles();
const violations = (rule: string): string[] => files.filter((f) => checkFile(f.rel, f.text).includes(rule)).map((f) => f.rel);

describe("SQuant pack hygiene (SPEC-0016 §7 M1)", () => {
  it("scans every file of the pack directories", () => {
    expect(files.some((f) => f.rel === "index.ts")).toBe(true);
    for (const dir of ["studio/", "apps/", "shared/", "demo/", "sqq/", "help/", "featured/"]) expect(files.some((f) => f.rel.startsWith(dir))).toBe(true);
  });

  it.each([
    ["only .ts / .css / .md / .json files", "extension"],
    ["no colour literals (#hex, rgb(, hsl(, oklch(, lab(, lch(, hwb(, color()", "colour-literal"],
    ["no named CSS colours in canvas/style assignments or CSS colour properties", "named-colour"],
    ["no console.log / debug / info", "console"],
    ["no fetch(, WebSocket, XMLHttpRequest, EventSource, sendBeacon", "network"],
    ["no http:// or https:// literals", "url-literal"],
    ["no <table or createElement('table')", "table"],
    ["no innerHTML/outerHTML (= or +=), insertAdjacentHTML, DOMParser, createContextualFragment, srcdoc, document.write, style/on* attributes, cssText, eval", "html-injection"],
    ["no clipboard reads", "clipboard-read"],
    ["starts no worker and imports no grid engine (A1-r1)", "worker-or-grid-engine"],
    ["CSS font-family is a UI 2.0 token or exactly var(--font-code, var(--font-ui))", "font-family"],
    ["CSS font-size is a var(--fs-*) (or inherit)", "font-size"],
    ["radii are tokens", "radius"],
    ["no CSS gradients", "gradient"],
    ["no !important", "important"],
    ["box-shadow only var(--glow) or none", "shadow"],
    ["no url() in CSS", "css-url"],
    ["TS sets fonts only through tokens", "ts-font-token"],
    ["no monospace, code-font vendor or third-party product names in text, data or file names", "third-party-name"],
  ])("%s", (_name, rule) => {
    expect(violations(rule)).toEqual([]);
  });
});

describe("pack-hygiene checker self-test (every planted sample is caught)", () => {
  it.each<[string, string, string]>([
    ["innerHTML assignment", "a.ts", "el.innerHTML = x;"],
    ["innerHTML append", "a.ts", "el.innerHTML += x;"],
    ["outerHTML append", "a.ts", "el.outerHTML += x;"],
    ["insertAdjacentHTML", "a.ts", "el.insertAdjacentHTML('beforeend', x);"],
    ["DOMParser", "a.ts", "new DOMParser().parseFromString(x, 'text/html');"],
    ["createContextualFragment", "a.ts", "range.createContextualFragment(x);"],
    ["srcdoc property", "a.ts", "frame.srcdoc = x;"],
    ["document.write", "a.ts", "document.write(x);"],
    ["style attribute", "a.ts", "el.setAttribute('style', 'color: red');"],
    ["cssText", "a.ts", "el.style.cssText = 'x';"],
    ["named canvas colour", "a.ts", 'ctx.fillStyle = "white";'],
    ["named stroke colour", "a.ts", "ctx.strokeStyle = 'red';"],
    ["named colour via setProperty", "a.ts", 'el.style.setProperty("color", "blue");'],
    ["named colour in CSS", "a.css", ".x { color: white; }"],
    ["oklch", "a.ts", 'ctx.fillStyle = "oklch(70% 0.1 200)";'],
    ["lab", "a.css", ".x { background: lab(50% 20 30); }"],
    ["color()", "a.css", ".x { color: color(display-p3 1 0 0); }"],
    ["hex", "a.css", ".x { color: #fff; }"],
    ["rgb", "a.ts", 'ctx.fillStyle = "rgb(0, 0, 0)";'],
    ["https URL", "a.ts", 'const u = "https://example.org";'],
    ["fetch", "a.ts", "fetch(u);"],
    ["console.log", "a.ts", "console.log(x);"],
    ["table element", "a.ts", 'document.createElement("table");'],
    ["new Worker", "a.ts", "new Worker(u);"],
    ["clipboard read", "a.ts", "navigator.clipboard.readText();"],
    ["monospace font", "a.css", ".x { font-family: monospace; }"],
    ["px font size", "a.css", ".x { font-size: 12px; }"],
    ["gradient", "a.css", ".x { background: linear-gradient(red, blue); }"],
    ["third-party name", "a.md", "Rendered with Plotly."],
    ["the former config table name (no exemption since A1.1)", "a.md", "[jupyter] allow_subprocess"],
    ["library name in prose", "a.md", "Computed in NumPy."],
    ["js file with HTML, hex and URL", "evil.js", 'el.innerHTML = "<b>"; const c = "#123456"; const u = "https://x";'],
    ["html file", "x.html", "<p>hi</p>"],
    ["setHTMLUnsafe", "a.ts", "el.setHTMLUnsafe(x);"],
    ["innerHTML by element access", "a.ts", 'el["innerHTML"] = x;'],
    ["style property assignment", "a.ts", 'el.style = "color: var(--up)";'],
    ["style by element access", "a.ts", "el['style'] = s;"],
    ["string setTimeout", "a.ts", 'setTimeout("go()", 10);'],
    ["string setInterval", "a.ts", "setInterval(`tick()`, 10);"],
    ["Function without new", "a.ts", 'const f = Function("return 1");'],
    ["style via setAttributeNS", "a.ts", 'el.setAttributeNS(null, "style", s);'],
    ["rgba outside the colour module", "shared/other.ts", "const c = `rgba(${r}, 0, 0, 1)`;"],
  ])("catches %s", (_name, rel, text) => {
    expect(checkFile(rel, text).length).toBeGreaterThan(0);
  });

  it("exempts only shared/colour.ts from the colour-literal rule", () => {
    const build = "const c = `rgba(${r}, ${g}, ${b}, ${a})`;";
    expect(checkFile(COLOUR_MODULE, build)).toEqual([]);
    expect(checkFile("apps/renderers/canvas.ts", build)).toContain("colour-literal");
  });

  it("does not flag the sanctioned patterns", () => {
    expect(checkFile("a.ts", 'ctx.fillStyle = readToken("--accent"); el.textContent = x; el.style.setProperty("width", "10px");')).toEqual([]);
    expect(checkFile("a.css", ".x { color: var(--text); font-size: var(--fs-data); font-family: var(--font-code, var(--font-ui)); }")).toEqual([]);
  });
});
