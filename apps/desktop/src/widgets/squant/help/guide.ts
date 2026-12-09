// Help Center → User Guide (SPEC-0016 §4.11): bundled articles (`help/guide/*.md`, Vite raw
// imports; id = file stem, title = first `#` heading) in a kit TreeNav, rendered on the right by the
// shared safe markdown renderer at a readable measure, with an "On this page" outline that tracks the
// section in view and previous / next links at the bottom.
import { TreeNav } from "../../../ui";
import { Disposer, el } from "../shared/dom";
import { markdownElement, markdownTitle } from "../shared/markdown";

const RAW: Readonly<Record<string, string>> = import.meta.glob<string>("./guide/*.md", { query: "?raw", import: "default", eager: true });

export type GuideSectionId = "guide" | "samples";

export interface GuideArticle {
  readonly id: string;
  readonly title: string;
  readonly section: GuideSectionId;
  readonly markdown: string;
}

/** Reading order of the guide (§4.11); sample-app articles follow in Featured order. */
const ORDER: readonly string[] = [
  "getting-started",
  "projects-and-environments",
  "notebooks",
  "sqq-basics",
  "sqq-builder",
  "building-apps",
  "publishing-and-sharing",
  "scheduling",
  "point-in-time",
  "data-sources-and-demo-data",
  "assistant",
  "sample-factor-scoring",
  "sample-oscillator-backtest",
  "sample-bond-relative-value",
  "sample-equity-relative-value",
  "sample-economics-dashboard",
  "sample-technical-analysis",
  "sample-earnings-monitor",
];

let articles: readonly GuideArticle[] | undefined;

/** Every bundled article, in reading order (unknown files last, alphabetically). */
export function guideArticles(): readonly GuideArticle[] {
  if (articles !== undefined) return articles;
  const list = Object.entries(RAW).map(([path, markdown]): GuideArticle => {
    const id = (path.split("/").pop() ?? path).replace(/\.md$/, "");
    return { id, markdown, title: markdownTitle(markdown) ?? id, section: id.startsWith("sample-") ? "samples" : "guide" };
  });
  const rank = (id: string): number => {
    const i = ORDER.indexOf(id);
    return i < 0 ? ORDER.length : i;
  };
  list.sort((a, b) => rank(a.id) - rank(b.id) || a.id.localeCompare(b.id));
  articles = Object.freeze(list);
  return articles;
}

export interface GuideSection {
  readonly el: HTMLElement;
  show(id: string): boolean;
  current(): string;
  unmount(): void;
}

export function mountGuide(): GuideSection {
  const d = new Disposer();
  const list = guideArticles();
  const root = el("section", "sq-hg");
  root.dataset["sqHelpTab"] = "guide";
  const nav = el("nav", "sq-hg__nav");
  nav.setAttribute("aria-label", "User Guide articles");
  const reader = el("div", "sq-hg__reader");
  reader.tabIndex = 0;
  reader.setAttribute("aria-label", "Article");
  root.append(nav, reader);
  let active = list[0]?.id ?? "";

  const tree = d.own(
    TreeNav({
      sections: [
        { id: "guide", label: "User Guide", items: list.filter((a) => a.section === "guide").map((a) => ({ id: a.id, label: a.title })) },
        { id: "samples", label: "Sample apps", items: list.filter((a) => a.section === "samples").map((a) => ({ id: a.id, label: a.title })) },
      ],
      activeId: active,
      onSelect: (id) => render(id),
    }),
  );
  nav.append(tree.el);

  // "On this page": the article's h2 sections (buttons; scrolls the reader, no navigation). The item
  // of the section in view is marked as the reader scrolls.
  let outlineD = new Disposer();
  d.add(() => outlineD.dispose());
  let heads: HTMLElement[] = [];
  let tocItems: HTMLElement[] = [];
  const markActive = (): void => {
    if (heads.length === 0) return;
    const y = reader.scrollTop + 24;
    let k = 0;
    heads.forEach((h, i) => {
      if (h.offsetTop <= y) k = i;
    });
    // At the top the first section is current; at the very bottom, the last one.
    if (reader.scrollTop <= 0) k = 0;
    else if (reader.scrollTop + reader.clientHeight >= reader.scrollHeight - 2) k = heads.length - 1;
    tocItems.forEach((b, i) => {
      b.classList.toggle("is-active", i === k);
      if (i === k) b.setAttribute("aria-current", "location");
      else b.removeAttribute("aria-current");
    });
  };
  d.on(reader, "scroll", () => markActive(), { passive: true });
  const outline = (hs: readonly HTMLElement[]): HTMLElement => {
    outlineD.dispose();
    outlineD = new Disposer();
    const aside = el("nav", "sq-hg__toc");
    aside.setAttribute("aria-label", "On this page");
    aside.append(el("div", "sq-hg__toc-label", "On this page"));
    tocItems = hs.map((h) => {
      const b = el("button", "sq-hg__toc-item", h.textContent ?? "");
      b.title = b.textContent ?? "";
      b.type = "button";
      outlineD.on(b, "click", () => {
        reader.scrollTop = Math.max(0, h.offsetTop - 12);
        markActive();
      });
      aside.append(b);
      return b;
    });
    return aside;
  };

  /** Previous / next article links at the bottom of the article. */
  const pager = (i: number): HTMLElement => {
    const nav = el("nav", "sq-hg__pager");
    nav.setAttribute("aria-label", "More articles");
    const link = (a: GuideArticle | undefined, dir: "prev" | "next"): HTMLElement => {
      if (a === undefined) return el("span", "sq-hg__pager-gap");
      const b = el("button", `sq-hg__pager-link sq-hg__pager-link--${dir}`);
      b.type = "button";
      b.dataset["article"] = a.id;
      const t = el("span", "sq-hg__pager-title", a.title);
      t.title = a.title;
      b.append(el("span", "sq-hg__pager-dir", dir === "prev" ? "← Previous" : "Next →"), t);
      outlineD.on(b, "click", () => api.show(a.id));
      return b;
    };
    nav.append(link(list[i - 1], "prev"), link(list[i + 1], "next"));
    return nav;
  };

  /** Minutes at ~200 words a minute (rounded up, at least 1). */
  const readingMinutes = (md: string): number => Math.max(1, Math.ceil(md.split(/\s+/).filter((w) => w !== "").length / 200));

  function render(id: string): boolean {
    const i = list.findIndex((x) => x.id === id);
    const a = list[i];
    if (a === undefined) return false;
    active = id;
    const article = el("article", "sq-hg__article");
    article.dataset["article"] = a.id;
    const meta = el("div", "sq-hg__meta");
    meta.append(el("span", "sq-hg__meta-section", a.section === "samples" ? "Sample apps" : "User Guide"), el("span", "sq-hg__meta-time", `${readingMinutes(a.markdown)} min read`));
    article.append(meta, markdownElement(a.markdown));
    const doc = el("div", "sq-hg__doc");
    const col = el("div", "sq-hg__col");
    col.append(article);
    heads = [...article.querySelectorAll<HTMLElement>("h2")];
    const aside = heads.length > 1 ? outline(heads) : undefined;
    if (aside === undefined) {
      outlineD.dispose();
      outlineD = new Disposer();
      tocItems = [];
    }
    col.append(pager(i));
    doc.append(col);
    if (aside !== undefined) doc.append(aside);
    reader.replaceChildren(doc);
    reader.scrollTop = 0;
    markActive();
    return true;
  }

  const api: GuideSection = {
    el: root,
    show(id) {
      if (!render(id)) return false;
      tree.update({ activeId: id });
      return true;
    },
    current: () => active,
    unmount() {
      d.dispose();
      root.remove();
    },
  };
  render(active);
  return api;
}
