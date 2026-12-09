// Featured workflows gallery (SPEC-0016 §4.12): a responsive card grid (2–5 columns by panel width)
// of the seven sample apps in their fixed order. Card data (description, chips, guide article) comes
// from `studio.examples.list`; each thumbnail is a deterministic Canvas render of the app's main
// output from the demo fixtures. Example → `env.openCommand(code)`; Guide → the User Guide article.
import "./featured.css";
import { Chip, DemoBadge, Statement } from "../../../ui";
import { findDemoApp } from "../demo/apps";
import { Disposer, el } from "../shared/dom";
import type { ExampleDef } from "../shared/dto";
import type { SquantTabEnv, TabMount } from "../shared/env";
import { firstParagraph, renderInlineMarkdown } from "../shared/markdown";
import { thumbnailCanvas } from "./thumbnails";

/** §4.12 card order (fixed). */
export const FEATURED_CODES: readonly string[] = [".FSCORE", ".OSCBT", ".BONDRV", ".EQRV", ".ECODASH", ".TECHA", ".EARNMON"];

const MIN_CARD_PX = 248;
const GAP_PX = 8;

/** Columns for a panel width: as many ≥ 248px cards as fit, clamped to 2–5. */
export function featuredColumns(width: number): number {
  if (!(width > 0)) return 3;
  return Math.max(2, Math.min(5, Math.floor((width + GAP_PX) / (MIN_CARD_PX + GAP_PX))));
}

/** True when the example needs a dataset that exists only as demo data. */
export function demoOnly(ex: ExampleDef | undefined): boolean {
  return ex !== undefined && ex.datasets.some((d) => !d.available);
}

export interface FeaturedMount extends TabMount {
  /** Resolves once the cards (and their thumbnails) are painted. */
  readonly ready: Promise<void>;
}

export function mountFeatured(container: HTMLElement, env: SquantTabEnv): FeaturedMount {
  const d = new Disposer();
  const root = el("div", "sq-root sq-featured");
  root.dataset["sqPanel"] = "featured";
  const head = el("div", "sq-featured__head");
  const statement = d.own(Statement({ lead: "Featured workflows.", rest: "Seven sample apps built on SQuant — open one, or read how it's built.", size: "md" }));
  head.append(statement.el);
  const grid = el("div", "sq-featured__grid");
  grid.setAttribute("role", "list");
  const scroller = el("div", "sq-featured__scroll");
  scroller.append(head, grid);
  root.append(scroller);
  container.append(root);

  const setCols = (w: number): void => grid.style.setProperty("--sq-feat-cols", String(featuredColumns(w)));
  setCols(container.clientWidth);
  if (typeof ResizeObserver !== "undefined") {
    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width;
      if (w !== undefined && w > 0) setCols(w - 24);
    });
    ro.observe(root);
    d.add(() => ro.disconnect());
  }

  const card = (code: string, ex: ExampleDef | undefined): HTMLElement => {
    const app = findDemoApp(code);
    const title = ex?.title ?? app?.spec.title ?? code;
    const c = el("article", "sq-fcard");
    c.dataset["code"] = code;
    c.setAttribute("role", "listitem");
    c.setAttribute("aria-label", title);
    const media = el("div", "sq-fcard__media");
    media.append(thumbnailCanvas(code, `${title} preview`));
    d.on(media, "click", () => env.openCommand(code));
    const body = el("div", "sq-fcard__body");
    const titleRow = el("div", "sq-fcard__title-row");
    titleRow.append(el("h3", "sq-fcard__title", title), el("span", "sq-fcard__code", code));
    const desc = el("p", "sq-fcard__desc");
    if (ex !== undefined) desc.append(renderInlineMarkdown(firstParagraph(ex.description)));
    const chips = el("div", "sq-fcard__chips");
    if (ex !== undefined) {
      chips.append(d.own(Chip({ text: ex.asset_class, kind: "code" })).el, d.own(Chip({ text: ex.workflow, kind: "tag" })).el);
    }
    if (env.demo || demoOnly(ex)) {
      const badge = d.own(DemoBadge());
      badge.el.classList.add("sq-fcard__demo");
      chips.append(badge.el);
    }
    const links = el("div", "sq-fcard__links");
    const exampleBtn = el("button", "sq-link", "Example");
    exampleBtn.type = "button";
    exampleBtn.dataset["sqAction"] = "featured-example";
    exampleBtn.dataset["code"] = code;
    exampleBtn.setAttribute("aria-label", `Open ${title} (${code})`);
    d.on(exampleBtn, "click", () => env.openCommand(code));
    const guideBtn = el("button", "sq-link", "Guide");
    guideBtn.type = "button";
    guideBtn.dataset["sqAction"] = "featured-guide";
    guideBtn.dataset["code"] = code;
    guideBtn.setAttribute("aria-label", `Read how ${title} is built`);
    if (ex === undefined || ex.guide === "") guideBtn.disabled = true;
    else {
      const article = ex.guide;
      d.on(guideBtn, "click", () => env.openHelp("guide", article));
    }
    links.append(exampleBtn, el("span", "sq-fcard__sep", "|"), guideBtn);
    body.append(titleRow, desc, chips, links);
    c.append(media, body);
    return c;
  };

  const render = (examples: readonly ExampleDef[]): void => {
    grid.replaceChildren(...FEATURED_CODES.map((code) => card(code, examples.find((e) => e.app === code))));
  };

  const ready = env.client
    .control<readonly ExampleDef[]>("studio.examples.list", {})
    .then(
      (list) => {
        if (!d.disposed) render(list);
      },
      () => {
        if (d.disposed) return;
        // The gallery still works without catalogue text: titles come from the app specs.
        render([]);
      },
    );

  return {
    ready,
    setVisible(v) {
      root.hidden = !v;
    },
    unmount() {
      d.dispose();
      root.remove();
    },
  };
}
