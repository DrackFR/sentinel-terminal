// Help Center → Learn (SPEC-0016 §4.11): the ordered tutorials (examples of kind `tutorial`, in
// catalogue order) as numbered steps on a timeline rail, each with a one-line description, a time
// estimate, a level, the notebook it adds, the related guide article and **Add to my projects**.
// The rail's step markers are progress-ready (hollow today; nothing is tracked yet).
import { Button, Chip, Statement } from "../../../ui";
import { Disposer, el } from "../shared/dom";
import type { ExampleDef } from "../shared/dto";
import type { SquantTabEnv } from "../shared/env";
import { firstParagraph, renderInlineMarkdown } from "../shared/markdown";
import { openAddDialog } from "./add-dialog";
import { type HelpData, tutorialLevel, tutorialMinutes } from "./data";

export interface LearnSection {
  readonly el: HTMLElement;
  readonly ready: Promise<void>;
  unmount(): void;
}

export function mountLearn(env: SquantTabEnv, data: HelpData): LearnSection {
  const d = new Disposer();
  const root = el("section", "sq-hl");
  root.dataset["sqHelpTab"] = "learn";
  const inner = el("div", "sq-hl__inner");
  const head = el("header", "sq-hl__head");
  const intro = d.own(Statement({ lead: "Learn SQuant step by step.", rest: "Each tutorial is a short notebook you add to your projects and run at your own pace.", size: "md" }));
  const summary = el("div", "sq-hl__summary");
  head.append(intro.el, summary);
  const list = el("ol", "sq-hl__list");
  inner.append(head, list);
  root.append(inner);

  const note = (lead: string, rest: string): HTMLElement => {
    const li = el("li", "sq-hl__note");
    li.append(d.own(Statement({ lead, rest, size: "sm" })).el);
    return li;
  };

  const row = (ex: ExampleDef, n: number, last: boolean): HTMLElement => {
    const li = el("li", last ? "sq-hl__row is-last" : "sq-hl__row");
    li.dataset["exampleId"] = ex.id;
    const rail = el("div", "sq-hl__rail");
    rail.setAttribute("aria-hidden", "true");
    rail.append(el("span", "sq-hl__dot"));
    const num = el("span", "sq-hl__num", String(n).padStart(2, "0"));
    num.setAttribute("aria-hidden", "true");
    const text = el("div", "sq-hl__text");
    const eyebrow = el("div", "sq-hl__eyebrow", `Step ${n}`);
    const title = el("h3", "sq-hl__title", ex.title);
    const desc = el("p", "sq-hl__desc");
    desc.append(renderInlineMarkdown(firstParagraph(ex.description)));
    const meta = el("div", "sq-hl__meta");
    const minutes = tutorialMinutes(ex);
    if (minutes !== undefined) meta.append(el("span", "sq-hl__time", `≈ ${minutes} min`));
    const level = tutorialLevel(ex);
    if (level !== undefined) {
      const lv = el("span", "sq-hl__level", level);
      lv.dataset["level"] = level.toLowerCase();
      meta.append(lv);
    }
    meta.append(d.own(Chip({ text: ex.asset_class, kind: "code" })).el, d.own(Chip({ text: ex.workflow, kind: "tag" })).el, el("span", "sq-hl__nb", ex.notebook));
    text.append(eyebrow, title, desc, meta);
    const actions = el("div", "sq-hl__actions");
    if (ex.guide !== "") {
      const article = ex.guide;
      const guide = d.own(Button({ label: "Guide", icon: "doc", variant: "ghost", size: "md", onClick: () => env.openHelp("guide", article) }));
      guide.el.dataset["sqAction"] = "open-guide";
      actions.append(guide.el);
    }
    const add = d.own(Button({ label: "Add to my projects", icon: "plus", variant: "accent", size: "md", onClick: () => openAddDialog(add.el, env, data, ex) }));
    add.el.dataset["sqAction"] = "add-to-projects";
    actions.append(add.el);
    li.append(rail, num, text, actions);
    return li;
  };

  const ready = data.examples().then(
    (all) => {
      if (d.disposed) return;
      const tutorials = all.filter((e) => e.kind === "tutorial");
      if (tutorials.length === 0) {
        list.replaceChildren(note("No tutorials yet.", "They arrive with the example catalogue."));
        return;
      }
      const total = tutorials.reduce((n, t) => n + (tutorialMinutes(t) ?? 0), 0);
      summary.replaceChildren(el("span", "sq-hl__sum-n", String(tutorials.length)), el("span", "sq-hl__sum-l", "tutorials"));
      if (total > 0) summary.append(el("span", "sq-hl__sum-sep"), el("span", "sq-hl__sum-n", `≈ ${total}`), el("span", "sq-hl__sum-l", "minutes in total"));
      list.replaceChildren(...tutorials.map((t, i) => row(t, i + 1, i === tutorials.length - 1)));
    },
    (e: unknown) => {
      if (d.disposed) return;
      list.replaceChildren(note("Tutorials are unavailable.", e instanceof Error ? e.message : String(e)));
    },
  );

  return {
    el: root,
    ready,
    unmount() {
      d.dispose();
      root.remove();
    },
  };
}
