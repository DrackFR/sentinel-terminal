// Help Center → User Guide (SPEC-0016 §4.11): bundled articles (`help/guide/*.md`, Vite raw
// imports; id = file stem, title = first `#` heading) in a kit TreeNav, rendered on the right by the
// shared safe markdown renderer at a readable measure.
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

  // "On this page": the article's h2 sections (buttons; scrolls the reader, no navigation).
  let outlineD = new Disposer();
  d.add(() => outlineD.dispose());
  const outline = (heads: readonly HTMLElement[]): HTMLElement => {
    outlineD.dispose();
    outlineD = new Disposer();
    const aside = el("aside", "sq-hg__toc");
    aside.setAttribute("aria-label", "On this page");
    aside.append(el("div", "sq-label", "On this page"));
    for (const h of heads) {
      const b = el("button", "sq-hg__toc-item", h.textContent ?? "");
      b.type = "button";
      outlineD.on(b, "click", () => {
        reader.scrollTop = Math.max(0, h.offsetTop - 12);
      });
      aside.append(b);
    }
    return aside;
  };

  function render(id: string): boolean {
    const a = list.find((x) => x.id === id);
    if (a === undefined) return false;
    active = id;
    const article = el("article", "sq-hg__article");
    article.dataset["article"] = a.id;
    article.append(markdownElement(a.markdown));
    const doc = el("div", "sq-hg__doc");
    doc.append(article);
    const heads = [...article.querySelectorAll<HTMLElement>("h2")];
    if (heads.length > 1) doc.append(outline(heads));
    reader.replaceChildren(doc);
    reader.scrollTop = 0;
    return true;
  }

  render(active);
  return {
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
}
