// SPEC-0016 A1.1 / owner decision (GitHub issue 104): SQuant Studio will run as its own process, so
// the pack's import graph is fenced. FAIL-CLOSED: every folder has an ALLOW-list of import targets
// (pack folders, shell files, packages); anything not listed fails — including a new folder with no
// rule, a bare package not on its folder's list, a deep UI-kit path, `require`, and `import.meta.glob`
// patterns. Imports are read with the TypeScript compiler API (static, `export … from`, dynamic
// `import()`, `import("…")` types, `import.meta.glob`), resolved to files, and checked against the
// rule of the importing file. A negative self-check feeds the same checker one in-memory source per
// rule that must be rejected, and one that must pass.
import ts from "typescript";
import { describe, expect, it } from "vitest";

interface Fs {
  readFileSync(p: URL, enc: string): string;
  readdirSync(p: URL, opts: { recursive: boolean }): string[];
  statSync(p: URL): { isFile(): boolean };
  existsSync(p: URL): boolean;
}
const fsName = "node:fs";
const fs = (await import(/* @vite-ignore */ fsName)) as Fs;
const srcDir = new URL("../../../", import.meta.url);
/** The pack, relative to `src/`. */
const PACK = "widgets/squant/";

// ---- Rules ----

export interface Rule {
  /** Pack-relative path prefixes (folders end with "/", files are exact) any import may target. */
  readonly local: readonly string[];
  /** Pack-relative files that only `import type` / type positions may target. */
  readonly typeOnly?: readonly string[];
  /** Pack-relative files only dynamic `import()` may target (lazy chunks). */
  readonly dynamic?: readonly string[];
  /** `src/`-relative files outside the pack any import may target. */
  readonly external?: readonly string[];
  /** `src/`-relative files outside the pack only type imports may target. */
  readonly externalTypeOnly?: readonly string[];
  /** Bare package specifiers (exact, or a scope prefix ending in "/"). */
  readonly packages?: readonly string[];
  /** Pack-relative `import.meta.glob` patterns. */
  readonly globs?: readonly string[];
  /** `src/`-relative `import.meta.glob` patterns outside the pack (only the shell adapter). */
  readonly externalGlobs?: readonly string[];
  /** May import the Panel Host API names from the UI kit (only the shell adapter and tests). */
  readonly panelHost?: boolean;
  /** May use a non-literal dynamic `import()` (tests load `node:fs` that way). */
  readonly nonLiteralDynamic?: boolean;
}

/** The Studio chunk group: may use each other, shared/, demo/, the UI kit and TYPES of apps/contracts. */
const STUDIO_GROUP = ["studio/", "help/", "featured/", "sqq/"];
const UI = "ui/index.ts";
const CONTRACTS = "apps/contracts.ts";
const studioRule = (packages: readonly string[] = [], globs: readonly string[] = []): Rule => ({
  local: [...STUDIO_GROUP, "shared/", "demo/"],
  typeOnly: [CONTRACTS],
  external: [UI],
  packages,
  globs,
});

export const RULES: Readonly<Record<string, Rule>> = {
  // Studio discovers sibling extension modules (SPEC-0017) and lazily reuses the SQQ grammar.
  "studio/": studioRule(["@codemirror/lang-python", "@lezer/highlight"], ["*/studio-extension.ts", "sqq/language.ts"]),
  "help/": studioRule([], ["help/guide/*.md"]),
  "featured/": studioRule(),
  "sqq/": studioRule(["@codemirror/language", "@codemirror/state", "@codemirror/view", "@lezer/highlight"]),
  // The apps chunk group (dot-app host, renderers, WIDGETS): never the Studio group.
  "apps/": { local: ["apps/", "shared/", "demo/"], external: [UI], packages: ["lightweight-charts"], globs: ["analytics/renderers.ts"] },
  // Shared by both groups: no folder above it except demo (the stand-in backend) and contract types.
  "shared/": { local: ["shared/", "demo/"], typeOnly: [CONTRACTS], external: [UI], packages: ["apache-arrow"] },
  // The seeded demo client stands in for the backend and the inspector extension.
  "demo/": { local: ["demo/", "shared/"], typeOnly: [CONTRACTS, "studio/extension-contract.ts"], external: [UI], packages: ["apache-arrow"] },
  // The pack entry: registrations, the shell adapter and lazy chunk loaders only.
  "index.ts": {
    local: ["shared/host.ts"],
    typeOnly: ["shared/services.ts", "apps/services.ts"],
    dynamic: ["studio/qnt.ts", "apps/services.ts"],
    externalTypeOnly: ["registry/contracts.ts"],
    globs: ["*/registration.ts"],
  },
  // Tests may drive anything in the pack and the registry/shell seams they exercise.
  "__tests__/": {
    local: ["__tests__/", "index.ts", ...STUDIO_GROUP, "apps/", "shared/", "demo/"],
    external: [UI, "ui/Tooltip.ts", "registry/bootstrap.ts", "registry/contracts.ts", "registry/mock-datahub.ts", "shell/Shell.ts", "shell/persistence.ts"],
    packages: ["vitest", "typescript", "apache-arrow"],
    globs: [],
    panelHost: true,
    nonLiteralDynamic: true,
  },
};

/** Per-file additions (the one shell adapter). */
const FILE_RULES: Readonly<Record<string, Partial<Rule>>> = {
  "shared/host.ts": { externalTypeOnly: ["registry/contracts.ts"], externalGlobs: ["ipc/squant/index.ts"], panelHost: true },
};

/** The Panel Host API as re-exported by the UI kit: only `shared/host.ts` (and tests) may name it. */
const PANEL_HOST_NAMES = new Set(["getPanelHost", "registerPanelHost", "PanelHost", "FunctionTab", "PanelHelp", "ExportFormat", "ExportResult"]);

export function ruleFor(rel: string): Rule | undefined {
  const top = rel.includes("/") ? `${rel.slice(0, rel.indexOf("/"))}/` : rel;
  const base = RULES[top];
  if (base === undefined) return undefined;
  const extra = FILE_RULES[rel];
  if (extra === undefined) return base;
  return {
    ...base,
    externalTypeOnly: [...(base.externalTypeOnly ?? []), ...(extra.externalTypeOnly ?? [])],
    externalGlobs: [...(base.externalGlobs ?? []), ...(extra.externalGlobs ?? [])],
    panelHost: (base.panelHost ?? false) || (extra.panelHost ?? false),
  };
}

// ---- Import extraction (TypeScript compiler API) ----

export interface ImportRef {
  readonly spec: string;
  readonly kind: "static" | "side-effect" | "export" | "dynamic" | "type-node" | "require" | "glob";
  readonly typeOnly: boolean;
  readonly names: readonly string[];
}

const strLit = (n: ts.Node | undefined): string | undefined => (n !== undefined && (ts.isStringLiteral(n) || ts.isNoSubstitutionTemplateLiteral(n)) ? n.text : undefined);

export function extractImports(rel: string, text: string): ImportRef[] {
  const sf = ts.createSourceFile(rel, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const out: ImportRef[] = [];
  const visit = (n: ts.Node): void => {
    if (ts.isImportDeclaration(n)) {
      const spec = strLit(n.moduleSpecifier) ?? "<non-literal>";
      const c = n.importClause;
      if (c === undefined) out.push({ spec, kind: "side-effect", typeOnly: false, names: [] });
      else {
        const named = c.namedBindings !== undefined && ts.isNamedImports(c.namedBindings) ? c.namedBindings.elements : undefined;
        const names = [...(named?.map((e) => (e.propertyName ?? e.name).text) ?? []), ...(c.name !== undefined ? ["default"] : []), ...(c.namedBindings !== undefined && ts.isNamespaceImport(c.namedBindings) ? ["*"] : [])];
        const allTypes = c.isTypeOnly || (c.name === undefined && named !== undefined && named.length > 0 && named.every((e) => e.isTypeOnly));
        out.push({ spec, kind: "static", typeOnly: allTypes, names });
      }
    } else if (ts.isExportDeclaration(n) && n.moduleSpecifier !== undefined) {
      const spec = strLit(n.moduleSpecifier) ?? "<non-literal>";
      const named = n.exportClause !== undefined && ts.isNamedExports(n.exportClause) ? n.exportClause.elements : undefined;
      const names = named?.map((e) => (e.propertyName ?? e.name).text) ?? ["*"];
      const allTypes = n.isTypeOnly || (named !== undefined && named.length > 0 && named.every((e) => e.isTypeOnly));
      out.push({ spec, kind: "export", typeOnly: allTypes, names });
    } else if (ts.isImportEqualsDeclaration(n)) {
      const ref = n.moduleReference;
      out.push({ spec: ts.isExternalModuleReference(ref) ? (strLit(ref.expression) ?? "<non-literal>") : "<import-equals>", kind: "require", typeOnly: false, names: [] });
    } else if (ts.isImportTypeNode(n)) {
      const lit = ts.isLiteralTypeNode(n.argument) ? strLit(n.argument.literal) : undefined;
      out.push({ spec: lit ?? "<non-literal>", kind: "type-node", typeOnly: true, names: [] });
    } else if (ts.isCallExpression(n)) {
      if (n.expression.kind === ts.SyntaxKind.ImportKeyword) out.push({ spec: strLit(n.arguments[0]) ?? "<non-literal>", kind: "dynamic", typeOnly: false, names: [] });
      else if (ts.isIdentifier(n.expression) && n.expression.text === "require") out.push({ spec: strLit(n.arguments[0]) ?? "<non-literal>", kind: "require", typeOnly: false, names: [] });
      else if (ts.isPropertyAccessExpression(n.expression) && n.expression.name.text === "glob" && ts.isMetaProperty(n.expression.expression)) {
        const a = n.arguments[0];
        const pats = a !== undefined && ts.isArrayLiteralExpression(a) ? a.elements.map((e) => strLit(e) ?? "<non-literal>") : [strLit(a) ?? "<non-literal>"];
        for (const p of pats) out.push({ spec: p, kind: "glob", typeOnly: false, names: [] });
      }
    }
    ts.forEachChild(n, visit);
  };
  visit(sf);
  return out;
}

// ---- Resolution and checking ----

/** Joins a relative specifier onto the importing file's folder (both `src/`-relative). */
function join(fromFile: string, spec: string): string | undefined {
  const parts = fromFile.split("/").slice(0, -1);
  for (const seg of spec.split("/")) {
    if (seg === "." || seg === "") continue;
    if (seg === "..") {
      if (parts.length === 0) return undefined;
      parts.pop();
    } else parts.push(seg);
  }
  return parts.join("/");
}

/** Resolves to a `src/`-relative file using `exists`, or undefined when nothing matches. */
export function resolveSpec(fromSrcRel: string, spec: string, exists: (srcRel: string) => boolean): string | undefined {
  const bare = spec.replace(/\?.*$/, "");
  const p = join(fromSrcRel, bare);
  if (p === undefined) return undefined;
  for (const cand of [p, `${p}.ts`, `${p}/index.ts`]) if (/\.[a-z]+$/.test(cand) && exists(cand)) return cand;
  return undefined;
}

const matches = (target: string, list: readonly string[] | undefined): boolean => (list ?? []).some((pre) => (pre.endsWith("/") ? target.startsWith(pre) : target === pre));
const packageName = (spec: string): string => (spec.startsWith("@") ? spec.split("/").slice(0, 2).join("/") : (spec.split("/")[0] ?? spec));

/** Every violation of one file (pack-relative path) against its rule. */
export function checkImports(rel: string, text: string, exists: (srcRel: string) => boolean): string[] {
  const rule = ruleFor(rel);
  if (rule === undefined) return [`${rel}: no import rule for this folder (add one to RULES)`];
  const out: string[] = [];
  const from = PACK + rel;
  for (const imp of extractImports(rel, text)) {
    const tag = `${rel}: ${imp.kind} "${imp.spec}"`;
    if (imp.kind === "require") {
      out.push(`${tag}: require / import = is not allowed`);
      continue;
    }
    if (imp.spec.startsWith("<")) {
      if (!(imp.kind === "dynamic" && rule.nonLiteralDynamic === true)) out.push(`${tag}: non-literal import specifier`);
      continue;
    }
    if (imp.kind === "glob") {
      const g = join(from, imp.spec);
      const packRel = g?.startsWith(PACK) === true ? g.slice(PACK.length) : undefined;
      const ok = packRel !== undefined ? (rule.globs ?? []).includes(packRel) : g !== undefined && (rule.externalGlobs ?? []).includes(g);
      if (!ok) out.push(`${tag}: glob not on the allow-list`);
      continue;
    }
    if (!imp.spec.startsWith(".")) {
      const pkg = packageName(imp.spec);
      if (!(rule.packages ?? []).some((p) => p === pkg || p === imp.spec)) out.push(`${tag}: package "${pkg}" not on the allow-list`);
      continue;
    }
    const target = resolveSpec(from, imp.spec, exists);
    if (target === undefined) {
      out.push(`${tag}: does not resolve to a file`);
      continue;
    }
    if (target.startsWith(PACK)) {
      const t = target.slice(PACK.length);
      const ok =
        matches(t, rule.local) ||
        (imp.typeOnly && matches(t, rule.typeOnly)) ||
        (imp.kind === "dynamic" && matches(t, rule.dynamic));
      if (!ok) out.push(`${tag}: pack target ${t} not allowed${matches(t, rule.typeOnly) ? " (type-only import required)" : ""}`);
    } else {
      const ok = matches(target, rule.external) || (imp.typeOnly && matches(target, rule.externalTypeOnly));
      if (!ok) out.push(`${tag}: ${target} not allowed${matches(target, rule.externalTypeOnly) ? " (type-only import required)" : ""}`);
      else if (target === UI && rule.panelHost !== true && imp.names.some((n) => PANEL_HOST_NAMES.has(n) || n === "*")) {
        out.push(`${tag}: the Panel Host API is reached only through shared/host.ts`);
      }
    }
  }
  return out;
}

// ---- The real pack ----

const existsOnDisk = (srcRel: string): boolean => {
  const u = new URL(srcRel, srcDir);
  return fs.existsSync(u) && fs.statSync(u).isFile();
};

function packSources(): { rel: string; text: string }[] {
  const packUrl = new URL(PACK, srcDir);
  return fs
    .readdirSync(packUrl, { recursive: true })
    .map((r) => r.split("\\").join("/"))
    .filter((r) => r.endsWith(".ts") && fs.statSync(new URL(r, packUrl)).isFile())
    .map((rel) => ({ rel, text: fs.readFileSync(new URL(rel, packUrl), "utf-8") }));
}

describe("SQuant import boundary (fail-closed allow-lists, SPEC-0016 A1.1)", () => {
  const sources = packSources();

  it("scans every TypeScript file of the pack, tests included", () => {
    for (const dir of ["index.ts", "studio/", "help/", "featured/", "sqq/", "apps/", "shared/", "demo/", "__tests__/"]) {
      expect(sources.some((s) => s.rel === dir || s.rel.startsWith(dir))).toBe(true);
    }
  });

  it("every import of every pack file is on its folder's allow-list", () => {
    const all = sources.flatMap((s) => checkImports(s.rel, s.text, existsOnDisk));
    expect(all).toEqual([]);
  });

  it("only shared/host.ts touches the hosting shell (registry/contracts, Panel Host API); index.ts types only", () => {
    const touching = sources
      .filter((s) => !s.rel.startsWith("__tests__/"))
      .filter((s) =>
        extractImports(s.rel, s.text).some((i) => {
          const t = i.spec.startsWith(".") ? resolveSpec(PACK + s.rel, i.spec, existsOnDisk) : undefined;
          return t === "registry/contracts.ts" || (t === UI && i.names.some((n) => PANEL_HOST_NAMES.has(n)));
        }),
      )
      .map((s) => s.rel)
      .sort();
    expect(touching).toEqual(["index.ts", "shared/host.ts"]);
  });

  it("index.ts loads the studio and apps chunk groups only through dynamic import()", () => {
    const entry = sources.find((s) => s.rel === "index.ts");
    const dyn = extractImports("index.ts", entry?.text ?? "").filter((i) => i.kind === "dynamic").map((i) => i.spec).sort();
    expect(dyn).toEqual(["./apps/services", "./studio/qnt"]);
  });
});

describe("import-boundary checker negative self-check (each rule rejects a planted import)", () => {
  // In-memory files: what `exists` reports (src-relative).
  const files = new Set([
    "ui/index.ts",
    "ui/panel-host.ts",
    "shell/Shell.ts",
    "ipc/client.ts",
    "command-bar/CommandBar.ts",
    "registry/contracts.ts",
    "registry/bootstrap.ts",
    ...["apps/host.ts", "apps/contracts.ts", "apps/renderers.ts", "apps/services.ts", "studio/qnt.ts", "studio/extension-contract.ts", "help/data.ts", "shared/dom.ts", "shared/host.ts", "shared/services.ts", "demo/universe.ts", "sqq/api.ts", "featured/featured.ts"].map((p) => PACK + p),
  ]);
  const exists = (p: string): boolean => files.has(p);

  it.each<[string, string, string]>([
    ["studio → apps/ value", "studio/x.ts", 'import { mountDotApp } from "../apps/host";'],
    ["help → apps/ type other than contracts", "help/x.ts", 'import type { Mounted } from "../apps/host";'],
    ["featured → apps/contracts VALUE", "featured/x.ts", 'import { META } from "../apps/contracts";'],
    ["sqq → shell internals", "sqq/x.ts", 'import { Shell } from "../../../shell/Shell";'],
    ["studio → ipc", "studio/x.ts", 'import { invoke } from "../../../ipc/client";'],
    ["help → command-bar", "help/x.ts", 'import { x } from "../../../command-bar/CommandBar";'],
    ["studio → registry other than contracts", "studio/x.ts", 'import { buildRegistry } from "../../../registry/bootstrap";'],
    ["studio → registry/contracts even type-only", "studio/x.ts", 'import type { WidgetMountContext } from "../../../registry/contracts";'],
    ["apps → studio group", "apps/x.ts", 'import { mountQnt } from "../studio/qnt";'],
    ["apps → help type", "apps/x.ts", 'import type { X } from "../help/data";'],
    ["shared → registry/contracts outside host.ts", "shared/x.ts", 'import type { WidgetMountContext } from "../../../registry/contracts";'],
    ["shared → studio group", "shared/x.ts", 'import { mountFeatured } from "../featured/featured";'],
    ["Panel Host API from the UI kit outside host.ts", "shared/x.ts", 'import { getPanelHost } from "../../../ui";'],
    ["Panel Host type from the UI kit in studio", "studio/x.ts", 'import type { PanelHost } from "../../../ui";'],
    ["namespace import of the UI kit (hides names)", "studio/x.ts", 'import * as ui from "../../../ui";'],
    ["deep UI-kit path", "apps/x.ts", 'import { getPanelHost } from "../../../ui/panel-host";'],
    ["new folder without a rule", "newdir/x.ts", 'import { el } from "../shared/dom";'],
    ["new root file without a rule", "extra.ts", "export const x = 1;"],
    ["bare package not on the list", "studio/x.ts", 'import _ from "lodash";'],
    ["package allowed elsewhere but not here", "help/x.ts", 'import { EditorState } from "@codemirror/state";'],
    ["dynamic import across the fence", "demo/x.ts", 'const m = await import("../studio/qnt");'],
    ["re-export across the fence", "studio/x.ts", 'export * from "../apps/renderers";'],
    ["type-only re-export of a non-contract apps file", "help/x.ts", 'export type { Mounted } from "../apps/host";'],
    ["import() type of apps in studio", "studio/x.ts", 'type T = typeof import("../apps/host");'],
    ["require", "studio/x.ts", 'const h = require("../apps/host");'],
    ["import = require", "studio/x.ts", 'import h = require("../apps/host");'],
    ["non-literal dynamic import", "studio/x.ts", "const m = await import(path);"],
    ["unresolvable path", "studio/x.ts", 'import { x } from "../nowhere/x";'],
    ["glob in a folder without glob rights", "studio/x.ts", 'const m = import.meta.glob("../apps/*.ts");'],
    ["glob into the shell transport outside host.ts", "shared/x.ts", 'const m = import.meta.glob("../../../ipc/squant/index.ts", { eager: true });'],
    ["location read is fine but an ipc import is not", "shared/client.ts", 'import { x } from "../../../ipc/client";'],
    ["index.ts static import of the studio group", "index.ts", 'import { mountQnt } from "./studio/qnt";'],
    ["index.ts VALUE import of registry/contracts", "index.ts", 'import { WIDGETS } from "../../registry/contracts";'],
    ["tests importing an unlisted package", "__tests__/x.test.ts", 'import { x } from "left-pad";'],
  ])("rejects %s", (_name, rel, text) => {
    expect(checkImports(rel, text, exists).length).toBeGreaterThan(0);
  });

  it("accepts the sanctioned imports", () => {
    const ok = [
      'import type { OutputKind } from "../apps/contracts";',
      'import { el } from "../shared/dom";',
      'import { DEMO_AS_OF } from "../demo/universe";',
      'import { Button } from "../../../ui";',
      'import { mountFeatured } from "../featured/featured";',
      'import { highlightCode } from "@lezer/highlight";',
    ].join("\n");
    expect(checkImports("studio/x.ts", ok, exists)).toEqual([]);
    expect(checkImports("shared/host.ts", 'import { getPanelHost } from "../../../ui";\nimport type { WidgetMountContext } from "../../../registry/contracts";', exists)).toEqual([]);
    expect(checkImports("index.ts", 'import type { WidgetRegistration } from "../../registry/contracts";\nimport { adaptShell } from "./shared/host";\nconst q = () => import("./studio/qnt");', exists)).toEqual([]);
  });
});
