// Help Center (SPEC-0016 §4.11): inner kit Tabs Examples · User Guide · Reference · Learn. Each
// section mounts on first open and is only hidden afterwards (tab switch is a visibility change).
// `open(section, articleId)` switches the inner tab and, for the guide, selects the article (for
// Examples, an example id selects that row).
import "./help.css";
import { Tabs } from "../../../ui";
import { Disposer, el } from "../shared/dom";
import type { HelpSection, SquantTabEnv, TabMount } from "../shared/env";
import { closeAddDialog } from "./add-dialog";
import { createHelpData } from "./data";
import { type ExamplesSection, mountExamples } from "./examples";
import { type GuideSection, mountGuide } from "./guide";
import { type LearnSection, mountLearn } from "./learn";
import { type ReferenceSection, mountReference } from "./reference";

export const HELP_SECTIONS: readonly { readonly id: HelpSection; readonly label: string }[] = [
  { id: "examples", label: "Examples" },
  { id: "guide", label: "User Guide" },
  { id: "reference", label: "Reference" },
  { id: "learn", label: "Learn" },
];

export interface HelpCenterMount extends TabMount {
  open(section: HelpSection, articleId?: string): void;
  /** The active inner section. */
  section(): HelpSection;
}

type Mounted =
  | { readonly id: "examples"; readonly m: ExamplesSection }
  | { readonly id: "guide"; readonly m: GuideSection }
  | { readonly id: "reference"; readonly m: ReferenceSection }
  | { readonly id: "learn"; readonly m: LearnSection };

export function mountHelpCenter(container: HTMLElement, env: SquantTabEnv): HelpCenterMount {
  const d = new Disposer();
  const data = createHelpData(env.client);
  const root = el("div", "sq-root sq-help");
  root.dataset["sqPanel"] = "help";
  const tabRow = el("div", "sq-help__tabs");
  const body = el("div", "sq-help__body");
  root.append(tabRow, body);
  container.append(root);

  let active: HelpSection = "examples";
  let visible = true;
  const mounted = new Map<HelpSection, Mounted>();

  const tabs = d.own(Tabs({ items: HELP_SECTIONS.map((s) => ({ id: s.id, label: s.label })), activeId: active, size: "function", onSelect: (id) => select(id as HelpSection) }));
  tabs.el.setAttribute("aria-label", "Help Center sections");
  tabRow.append(tabs.el);

  const ensure = (id: HelpSection): Mounted => {
    const hit = mounted.get(id);
    if (hit !== undefined) return hit;
    const entry: Mounted =
      id === "examples"
        ? { id, m: mountExamples(env, data) }
        : id === "guide"
          ? { id, m: mountGuide() }
          : id === "reference"
            ? { id, m: mountReference(env, data) }
            : { id, m: mountLearn(env, data) };
    entry.m.el.classList.add("sq-help__section");
    body.append(entry.m.el);
    mounted.set(id, entry);
    return entry;
  };

  const paint = (): void => {
    for (const [id, entry] of mounted) {
      entry.m.el.hidden = id !== active;
      if (entry.id === "reference") entry.m.setVisible(visible && id === active);
    }
  };

  function select(id: HelpSection): void {
    if (id !== active) closeAddDialog();
    active = id;
    tabs.update({ activeId: id });
    ensure(id);
    paint();
  }

  select(active);
  return {
    open(section, articleId) {
      select(section);
      if (articleId === undefined) return;
      const entry = mounted.get(section);
      if (entry?.id === "guide") entry.m.show(articleId);
      else if (entry?.id === "examples") entry.m.select(articleId);
      else if (entry?.id === "reference") entry.m.show(articleId);
    },
    section: () => active,
    setVisible(v) {
      visible = v;
      root.hidden = !v;
      if (!v) closeAddDialog();
      paint();
    },
    unmount() {
      closeAddDialog();
      for (const entry of mounted.values()) entry.m.unmount();
      mounted.clear();
      d.dispose();
      root.remove();
    },
  };
}
