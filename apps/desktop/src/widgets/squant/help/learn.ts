// Help Center → Learn (SPEC-0016 §4.11): the ordered tutorials (examples of kind `tutorial`, in
// catalogue order) as numbered rows with a one-line description, a time estimate, the related guide
// article and **Add to my projects**.
import { Button, Chip, Statement } from "../../../ui";
import { Disposer, el } from "../shared/dom";
import type { ExampleDef } from "../shared/dto";
import type { SquantTabEnv } from "../shared/env";
import { firstParagraph, renderInlineMarkdown } from "../shared/markdown";
import { openAddDialog } from "./add-dialog";
import { type HelpData, tutorialMinutes } from "./data";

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
  const intro = d.own(Statement({ lead: "Learn SQuant step by step.", rest: "Each tutorial is a short notebook you add to your projects and run at your own pace.", size: "md" }));
  const list = el("ol", "sq-hl__list");
  inner.append(intro.el, list);
  root.append(inner);

  const note = (lead: string, rest: string): HTMLElement => {
    const li = el("li", "sq-hl__note");
    li.append(d.own(Statement({ lead, rest, size: "sm" })).el);
    return li;
  };

  const row = (ex: ExampleDef, n: number): HTMLElement => {
    const li = el("li", "sq-hl__row");
    li.dataset["exampleId"] = ex.id;
    const num = el("span", "sq-hl__num", String(n).padStart(2, "0"));
    num.setAttribute("aria-hidden", "true");
    const text = el("div", "sq-hl__text");
    const title = el("h3", "sq-hl__title", ex.title);
    const desc = el("p", "sq-hl__desc");
    desc.append(renderInlineMarkdown(firstParagraph(ex.description)));
    const meta = el("div", "sq-hl__meta");
    const minutes = tutorialMinutes(ex);
    if (minutes !== undefined) meta.append(el("span", "sq-hl__time", `≈ ${minutes} min`));
    meta.append(d.own(Chip({ text: ex.asset_class, kind: "code" })).el, d.own(Chip({ text: ex.workflow, kind: "tag" })).el, el("span", "sq-hl__nb", ex.notebook));
    text.append(title, desc, meta);
    const actions = el("div", "sq-hl__actions");
    if (ex.guide !== "") {
      const article = ex.guide;
      const guide = d.own(Button({ label: "Guide", variant: "ghost", size: "sm", onClick: () => env.openHelp("guide", article) }));
      guide.el.dataset["sqAction"] = "open-guide";
      actions.append(guide.el);
    }
    const add = d.own(Button({ label: "Add to my projects", variant: "accent", size: "sm", onClick: () => openAddDialog(add.el, env, data, ex) }));
    add.el.dataset["sqAction"] = "add-to-projects";
    actions.append(add.el);
    li.append(num, text, actions);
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
      list.replaceChildren(...tutorials.map((t, i) => row(t, i + 1)));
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
