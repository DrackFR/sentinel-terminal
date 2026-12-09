// Help Center → Reference (SPEC-0016 §4.11): "SQQ" mounts the SQQ Reference (§4.10) and "Python
// API" lists the `sq` modules → functions (signature in the code font, docstring through the safe
// markdown renderer) from `studio.docs.sq_api`, with a module/function tree and a filter box.
import { Segmented, Statement, TextInput, TreeNav } from "../../../ui";
import type { SqqEnv, SqqReferenceMount } from "../sqq/api";
import { mountSqqReference } from "../sqq/reference";
import { Disposer, el } from "../shared/dom";
import type { SqApiModule } from "../shared/dto";
import type { SquantTabEnv } from "../shared/env";
import { markdownElement, renderInlineMarkdown } from "../shared/markdown";
import type { HelpData } from "./data";

/** `as_of` offered by Reference examples opened in the Builder (the demo instant). */
const REFERENCE_AS_OF = "2026-12-07T21:00:00Z";

export type ReferencePart = "sqq" | "python";

export interface ReferenceSection {
  readonly el: HTMLElement;
  /** Resolves once the Python API corpus is rendered. */
  readonly ready: Promise<void>;
  showPart(part: ReferencePart): void;
  /** Shows an SQQ registry entry, or a Python function (`sq.query`) when it exists. */
  show(name: string): void;
  setVisible(visible: boolean): void;
  unmount(): void;
}

export function matchesApi(name: string, signature: string, doc: string, query: string): boolean {
  const tokens = query.toLowerCase().split(/\s+/).filter((t) => t !== "");
  const h = `${name} ${signature} ${doc}`.toLowerCase();
  return tokens.every((t) => h.includes(t));
}

export function mountReference(env: SquantTabEnv, data: HelpData): ReferenceSection {
  const d = new Disposer();
  const root = el("section", "sq-hr");
  root.dataset["sqHelpTab"] = "reference";
  const bar = el("div", "sq-hr__bar");
  const sqqBox = el("div", "sq-hr__sqq");
  const pyBox = el("div", "sq-hr__py");
  root.append(bar, sqqBox, pyBox);
  let part: ReferencePart = "sqq";
  let visible = true;
  let sqq: SqqReferenceMount | undefined;

  const seg = d.own(
    Segmented({
      items: [
        { id: "sqq", label: "SQQ" },
        { id: "python", label: "Python API" },
      ],
      activeId: part,
      size: "sm",
      onSelect: (id) => select(id as ReferencePart),
    }),
  );
  const hint = el("span", "sq-hr__hint", "SQQ functions and fields with their point-in-time rules, and the sq Python API.");
  hint.title = hint.textContent ?? "";
  bar.append(seg.el, hint);

  const sqqEnv: SqqEnv = {
    client: env.client,
    demo: env.demo,
    projectId: () => undefined,
    defaultAsOf: () => REFERENCE_AS_OF,
    openInBuilder: (text) => env.openSqqBuilder({ text }),
    openReference: (name) => {
      select("sqq");
      sqq?.show(name);
    },
  };

  const ensureSqq = (): SqqReferenceMount => {
    sqq ??= mountSqqReference(sqqBox, sqqEnv);
    return sqq;
  };

  // ---- Python API ----
  const pyNav = el("div", "sq-hr__pynav");
  const pyDoc = el("div", "sq-hr__pydoc");
  pyDoc.tabIndex = 0;
  pyDoc.setAttribute("aria-label", "Python API reference");
  pyBox.append(pyNav, pyDoc);
  let modules: readonly SqApiModule[] = [];
  let query = "";
  let tree: ReturnType<typeof TreeNav> | undefined;
  const filter = d.own(
    TextInput({
      value: "",
      placeholder: "Filter functions",
      size: "sm",
      label: "Filter Python API",
      onInput: (v) => {
        query = v;
        renderPython();
      },
      onCancel: () => {
        query = "";
        filter.update({ value: "" });
        renderPython();
      },
    }),
  );
  filter.el.classList.add("sq-hr__filter");
  const resultCount = el("div", "sq-hr__count");
  resultCount.setAttribute("aria-live", "polite");
  const treeBox = el("div", "sq-hr__tree");
  pyNav.append(filter.el, resultCount, treeBox);

  const fnId = (module: string, name: string): string => `${module}::${name}`;

  const focusFn = (id: string): void => {
    const fns = [...pyDoc.querySelectorAll<HTMLElement>(".sq-api__fn")];
    const node = fns.find((n) => n.dataset["fnId"] === id);
    if (node === undefined) return;
    for (const n of fns) n.classList.remove("is-active");
    node.classList.add("is-active");
    if (typeof node.scrollIntoView === "function") node.scrollIntoView({ block: "start" });
  };

  function renderPython(): void {
    const shown = modules
      .map((m) => ({ ...m, functions: m.functions.filter((f) => query === "" || matchesApi(`${m.module} ${f.name}`, f.signature, f.doc, query)) }))
      .filter((m) => m.functions.length > 0);
    tree?.destroy();
    tree = TreeNav({
      sections: shown.map((m) => ({ id: `mod:${m.module}`, label: m.module, items: m.functions.map((f) => ({ id: fnId(m.module, f.name), label: f.name })) })),
      onSelect: (id) => focusFn(id),
    });
    treeBox.replaceChildren(tree.el);
    const blocks: HTMLElement[] = [];
    const total = shown.reduce((n, m) => n + m.functions.length, 0);
    const all = modules.reduce((n, m) => n + m.functions.length, 0);
    resultCount.textContent = query === "" ? `${all} functions` : `${total} of ${all}`;
    for (const m of shown) {
      const mod = el("section", "sq-api__module");
      mod.dataset["module"] = m.module;
      const mh = el("header", "sq-api__mhead");
      const eyebrow = el("div", "sq-api__eyebrow");
      eyebrow.append(el("span", "", "Module"), el("span", "sq-api__mcount", `${m.functions.length} ${m.functions.length === 1 ? "function" : "functions"}`));
      const h = el("h2", "sq-api__mname", m.module);
      const doc = el("p", "sq-api__mdoc");
      doc.append(renderInlineMarkdown(m.doc));
      mh.append(eyebrow, h, doc);
      mod.append(mh);
      for (const f of m.functions) {
        const fn = el("article", "sq-api__fn");
        fn.dataset["fnId"] = fnId(m.module, f.name);
        fn.dataset["fn"] = f.name;
        const sig = el("pre", "sq-code sq-api__sig");
        // The callable's name stands out; parameters and return type follow in the same code face.
        const open = f.signature.indexOf("(");
        if (open > 0) sig.append(el("span", "sq-api__sig-name", f.signature.slice(0, open)), el("span", "sq-api__sig-rest", f.signature.slice(open)));
        else sig.textContent = f.signature;
        fn.append(sig, markdownElement(f.doc, "sq-api__doc"));
        mod.append(fn);
      }
      blocks.push(mod);
    }
    if (blocks.length === 0) blocks.push(Statement({ lead: "No functions match.", rest: "Try a module name such as squant.ui, or clear the filter.", size: "sm" }).el);
    pyDoc.replaceChildren(...blocks);
  }
  d.add(() => tree?.destroy());

  const ready = data.sqApi().then(
    (list) => {
      if (d.disposed) return;
      modules = list;
      renderPython();
    },
    (e: unknown) => {
      if (d.disposed) return;
      pyDoc.replaceChildren(d.own(Statement({ lead: "Python API reference unavailable.", rest: e instanceof Error ? e.message : String(e), size: "sm" })).el);
    },
  );

  const paint = (): void => {
    sqqBox.hidden = part !== "sqq";
    pyBox.hidden = part !== "python";
    sqq?.setVisible(visible && part === "sqq");
  };

  function select(p: ReferencePart): void {
    part = p;
    seg.update({ activeId: p });
    if (p === "sqq") ensureSqq();
    paint();
  }

  ensureSqq();
  paint();
  return {
    el: root,
    ready,
    showPart: (p) => select(p),
    show(name) {
      const hit = modules.flatMap((m) => m.functions.map((f) => ({ m, f }))).find(({ f }) => f.name === name);
      if (hit !== undefined) {
        select("python");
        focusFn(fnId(hit.m.module, hit.f.name));
        return;
      }
      select("sqq");
      ensureSqq().show(name);
    },
    setVisible(v) {
      visible = v;
      paint();
    },
    unmount() {
      sqq?.unmount();
      sqq = undefined;
      d.dispose();
      root.remove();
    },
  };
}
