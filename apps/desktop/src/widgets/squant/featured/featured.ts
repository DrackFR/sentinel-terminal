// Featured workflows gallery (SPEC-0016 §4.12): a responsive card grid (2–5 columns by panel width)
// of the seven sample apps in their fixed order; the first card is the featured hero and spans two
// or more columns so the grid always fills its rows. Card data (description, chips, guide article)
// comes from `studio.examples.list`, dataset states from `catalog.datasets`; each thumbnail is a
// deterministic Canvas miniature of the app's outputs from the demo fixtures.
// Example → `env.openCommand(code)`; Guide → the User Guide article.
import "./featured.css";
import { Chip, DemoBadge, Statement } from "../../../ui";
import { findDemoApp } from "../demo/apps";
import { datasetState } from "../help/data";
import { Disposer, el } from "../shared/dom";
import type { DatasetInfo, ExampleDef } from "../shared/dto";
import type { SquantTabEnv, TabMount } from "../shared/env";
import { firstParagraph, renderInlineMarkdown } from "../shared/markdown";
import { fillThumbnail, thumbnailSkeleton } from "./thumbnails";

/** §4.12 card order (fixed). */
export const FEATURED_CODES: readonly string[] = [".FSCORE", ".OSCBT", ".BONDRV", ".EQRV", ".ECODASH", ".TECHA", ".EARNMON"];

/**
 * Columns for a panel width (2–5). Breakpoints keep cards near the thumbnail's logical width so the
 * miniatures stay legible, and pair with the hero span so seven cards always fill whole rows:
 * 2 → hero 2 + 3×2 · 3 → hero 3 + 2×3 · 4 → hero 2 + 2, then 4 · 5 → hero 2×2 + 3×2.
 */
export function featuredColumns(width: number): number {
  if (!(width > 0)) return 3;
  if (width < 640) return 2;
  if (width < 1180) return 3;
  if (width < 2300) return 4;
  return 5;
}

/**
 * True when the example can only run on demo data: always on the demo client; on a real client when
 * a required dataset is not `available`, or when it lists no catalogued dataset at all (its data has
 * no dataset yet, e.g. bond spreads).
 */
export function demoOnly(ex: ExampleDef | undefined, catalog: readonly DatasetInfo[], demo: boolean): boolean {
  if (demo) return true;
  if (ex === undefined) return false;
  return ex.datasets.length === 0 || ex.datasets.some((d) => datasetState(d, catalog, false).state !== "available");
}

export interface FeaturedMount extends TabMount {
  /** Resolves once the cards are in the DOM (thumbnails show their skeleton). */
  readonly ready: Promise<void>;
  /** Resolves once all seven thumbnails are painted (progressively, after `ready`). */
  readonly thumbnails: Promise<void>;
}

/** Time budget of one thumbnail slice before yielding to the browser (ms). */
const SLICE_MS = 8;

/**
 * Paints skeleton canvases in order, a few per macrotask: each slice stops once SLICE_MS is spent,
 * so input and frames are never blocked for long and the first paint never waits for the data.
 */
function paintProgressively(canvases: readonly HTMLCanvasElement[], d: Disposer): Promise<void> {
  return new Promise((resolve) => {
    let next = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    d.add(() => {
      if (timer !== undefined) clearTimeout(timer);
      resolve();
    });
    const slice = (): void => {
      timer = undefined;
      if (d.disposed) return;
      const t0 = performance.now();
      while (next < canvases.length) {
        const c = canvases[next] as HTMLCanvasElement;
        next += 1;
        fillThumbnail(c);
        c.closest(".sq-fcard__frame")?.classList.remove("is-loading");
        if (performance.now() - t0 >= SLICE_MS) break;
      }
      if (next < canvases.length) timer = setTimeout(slice, 0);
      else resolve();
    };
    timer = setTimeout(slice, 0);
  });
}

const outputTitles = (code: string): string[] => {
  const app = findDemoApp(code);
  return app === undefined ? [] : app.spec.outputs.map((o) => o.title ?? o.id).filter((t) => t !== "");
};

export function mountFeatured(container: HTMLElement, env: SquantTabEnv): FeaturedMount {
  const d = new Disposer();
  const root = el("div", "sq-root sq-featured");
  root.dataset["sqPanel"] = "featured";
  const head = el("div", "sq-featured__head");
  const statement = d.own(Statement({ lead: "Featured workflows.", rest: "Seven sample apps built on SQuant — open one, or read how it's built.", size: "md" }));
  const meta = el("span", "sq-featured__meta", `${FEATURED_CODES.length} sample apps`);
  head.append(statement.el, meta);
  const grid = el("div", "sq-featured__grid");
  grid.setAttribute("role", "list");
  const scroller = el("div", "sq-featured__scroll");
  scroller.append(head, grid);
  root.append(scroller);
  container.append(root);

  const setCols = (w: number): void => {
    const cols = featuredColumns(w);
    grid.style.setProperty("--sq-feat-cols", String(cols));
    grid.dataset["cols"] = String(cols);
  };
  setCols(container.clientWidth - 24);
  if (typeof ResizeObserver !== "undefined") {
    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width;
      if (w !== undefined && w > 0) setCols(w - 24);
    });
    ro.observe(root);
    d.add(() => ro.disconnect());
  }

  const link = (text: string, action: string, code: string, aria: string): HTMLButtonElement => {
    const b = el("button", "sq-link", text);
    b.type = "button";
    b.dataset["sqAction"] = action;
    b.dataset["code"] = code;
    b.setAttribute("aria-label", aria);
    return b;
  };

  const card = (code: string, ex: ExampleDef | undefined, catalog: readonly DatasetInfo[], hero: boolean): HTMLElement => {
    const app = findDemoApp(code);
    const title = ex?.title ?? app?.spec.title ?? code;
    const c = el("article", hero ? "sq-fcard sq-fcard--hero" : "sq-fcard");
    c.dataset["code"] = code;
    c.setAttribute("role", "listitem");
    c.setAttribute("aria-label", title);

    // Media: a miniature panel — header bar (code chip, output count, Demo data) over the thumbnail.
    const media = el("div", "sq-fcard__media");
    media.title = `Open ${code}`;
    const bar = el("div", "sq-fcard__bar");
    const outs = outputTitles(code);
    bar.append(d.own(Chip({ text: code.replace(/^\./, ""), kind: "code" })).el, el("span", "sq-fcard__bar-text", outs.length > 0 ? outs.join(" · ") : title));
    if (demoOnly(ex, catalog, env.demo)) {
      const badge = d.own(DemoBadge());
      badge.el.classList.add("sq-fcard__demo");
      bar.append(badge.el);
    }
    const frame = el("div", "sq-fcard__frame is-loading");
    const canvas = thumbnailSkeleton(code, `${title} preview`);
    pending.push(canvas);
    frame.append(canvas);
    const hint = el("span", "sq-fcard__hint", `Open ${code}`);
    hint.setAttribute("aria-hidden", "true");
    frame.append(hint);
    media.append(bar, frame);
    d.on(media, "click", () => env.openCommand(code));

    const body = el("div", "sq-fcard__body");
    const titleRow = el("div", "sq-fcard__title-row");
    const h = el("h3", "sq-fcard__title", title);
    h.title = title;
    titleRow.append(h, el("span", "sq-fcard__code", code));
    const desc = el("p", "sq-fcard__desc");
    if (ex !== undefined) desc.append(renderInlineMarkdown(firstParagraph(ex.description)));

    const chips = el("div", "sq-fcard__chips");
    if (ex !== undefined) chips.append(d.own(Chip({ text: ex.asset_class, kind: "code" })).el, d.own(Chip({ text: ex.workflow, kind: "tag" })).el);

    const links = el("div", "sq-fcard__links");
    const exampleBtn = link("Example", "featured-example", code, `Open ${title} (${code})`);
    d.on(exampleBtn, "click", () => env.openCommand(code));
    const guideBtn = link("Guide", "featured-guide", code, `Read how ${title} is built`);
    if (ex === undefined || ex.guide === "") guideBtn.disabled = true;
    else {
      const article = ex.guide;
      d.on(guideBtn, "click", () => env.openHelp("guide", article));
    }
    const sep = el("span", "sq-fcard__sep");
    sep.setAttribute("aria-hidden", "true");
    links.append(exampleBtn, sep, guideBtn);

    if (hero) {
      const eyebrow = el("div", "sq-fcard__eyebrow", "Featured sample app");
      const stats = el("div", "sq-fcard__stats");
      const stat = (value: number, label: string): HTMLElement => {
        const s = el("div", "sq-fcard__stat");
        s.append(el("span", "sq-fcard__stat-value", String(value)), el("span", "sq-fcard__stat-label", label));
        return s;
      };
      stats.append(stat(outs.length, outs.length === 1 ? "Output" : "Outputs"), stat(app?.spec.params.length ?? 0, "Parameters"), stat(ex?.datasets.length ?? 0, "Datasets"));
      const outBox = el("div", "sq-fcard__outputs");
      if (outs.length > 0) {
        outBox.append(el("span", "sq-label", "Outputs"));
        const list = el("div", "sq-fcard__out-list");
        for (const o of outs.slice(0, 6)) list.append(d.own(Chip({ text: o, kind: "tag" })).el);
        if (outs.length > 6) list.append(el("span", "sq-fcard__more", `+${outs.length - 6}`));
        outBox.append(list);
      }
      const foot = el("div", "sq-fcard__foot");
      foot.append(chips, links);
      body.append(eyebrow, titleRow, desc, stats, outBox, foot);
    } else {
      const foot = el("div", "sq-fcard__foot");
      foot.append(chips, links);
      body.append(titleRow, desc, foot);
    }
    c.append(media, body);
    return c;
  };

  let pending: HTMLCanvasElement[] = [];
  let resolveThumbs: () => void = () => undefined;
  const thumbnails = new Promise<void>((resolve) => {
    resolveThumbs = resolve;
  });
  d.add(() => resolveThumbs());
  // Busy (for capture tooling and the panel) until every miniature has painted.
  root.dataset["busy"] = "true";
  void thumbnails.then(() => {
    delete root.dataset["busy"];
  });

  const render = (examples: readonly ExampleDef[], catalog: readonly DatasetInfo[]): void => {
    pending = [];
    grid.replaceChildren(...FEATURED_CODES.map((code, i) => card(code, examples.find((e) => e.app === code), catalog, i === 0)));
    void paintProgressively(pending, d).then(() => resolveThumbs());
  };

  const catalog = env.client.control<readonly DatasetInfo[]>("catalog.datasets", {}).catch((): readonly DatasetInfo[] => []);
  const ready = Promise.all([env.client.control<readonly ExampleDef[]>("studio.examples.list", {}), catalog]).then(
    ([list, ds]) => {
      if (!d.disposed) render(list, ds);
    },
    () => {
      if (d.disposed) return;
      // The gallery still works without catalogue text: titles come from the app specs.
      render([], []);
    },
  );

  return {
    ready,
    thumbnails,
    setVisible(v) {
      root.hidden = !v;
    },
    unmount() {
      d.dispose();
      root.remove();
    },
  };
}
