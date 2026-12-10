// Small DES helpers shared by the cards: provenance tooltips, C3 shortcut chips, card frames.
import type { OpenFunctionTarget, WidgetMountContext } from "../../../registry/contracts";
import { Chip, Statement, attachTooltip } from "../../../ui";
import { h } from "../../../ui/types";

/** C3 absent (SPEC-0008 §4.1). */
export const LINKED_FUNCTIONS_TOOLTIP = "Available when the shell supports linked functions";

/**
 * Provenance tooltips whose text can change (live derived rows). One kit tooltip per element,
 * reading the current text; the text is mirrored in `data-provenance` for tests and assistive tech.
 * The element joins the tab order (D5 for keyboard users): the kit tooltip opens on focus as on hover.
 */
export class Tips {
  private readonly items = new Map<HTMLElement, { text: string; off: () => void }>();

  set(el: HTMLElement, text: string): void {
    const cur = this.items.get(el);
    if (cur === undefined) {
      const rec = { text, off: (): void => undefined };
      rec.off = attachTooltip(el, () => rec.text);
      if (el.tabIndex < 0) el.tabIndex = 0;
      this.items.set(el, rec);
    } else {
      if (cur.text === text) return;
      cur.text = text;
    }
    el.dataset["provenance"] = text;
  }

  dispose(): void {
    for (const r of this.items.values()) r.off();
    this.items.clear();
  }
}

/** The C3 target for this panel's security (only the members that are known). */
export function functionTarget(ctx: WidgetMountContext): OpenFunctionTarget {
  return {
    ...(ctx.canonicalFigi !== undefined ? { figi: ctx.canonicalFigi } : {}),
    ...(ctx.symbolDisplay !== undefined ? { symbolDisplay: ctx.symbolDisplay } : {}),
  };
}

export interface Shortcut {
  readonly el: HTMLElement;
  destroy(): void;
}

/** A shortcut chip "<CODE> ›" opening a linked function through C3, or disabled with the tooltip. */
export function shortcutChip(ctx: WidgetMountContext, code: string, label = `${code} ›`): Shortcut {
  const open = ctx.openFunction;
  if (open !== undefined) {
    const chip = Chip({ text: label, kind: "code", onClick: () => open.call(ctx, code, functionTarget(ctx)) });
    chip.el.classList.add("des-go");
    chip.el.dataset["code"] = code;
    return { el: chip.el, destroy: () => chip.destroy() };
  }
  const chip = Chip({ text: label, kind: "code" });
  chip.el.classList.add("des-go", "is-disabled");
  chip.el.dataset["code"] = code;
  chip.el.setAttribute("aria-disabled", "true");
  chip.el.tabIndex = 0;
  const off = attachTooltip(chip.el, LINKED_FUNCTIONS_TOOLTIP);
  return {
    el: chip.el,
    destroy: () => {
      off();
      chip.destroy();
    },
  };
}

export interface Card {
  readonly el: HTMLElement;
  readonly head: HTMLElement;
  readonly body: HTMLElement;
  /** Replaces the body with a statement (dataset error, equity-only, ...). */
  statement(lead: string, rest?: string): void;
}

/** A bordered card with a 26 px header (eyebrow title) and a body. */
export function card(region: string, title: string): Card {
  const el = h("section", "des-card");
  el.dataset["region"] = region;
  const head = h("div", "des-card__h");
  head.append(h("span", "des-card__title", title));
  const body = h("div", "des-card__b");
  el.append(head, body);
  return {
    el,
    head,
    body,
    statement(lead, rest) {
      const st = Statement({ lead, ...(rest !== undefined ? { rest } : {}), size: "sm" });
      st.el.classList.add("des-statement");
      body.replaceChildren(st.el);
    },
  };
}

/** True when the keyboard event comes from a text field (keys then belong to the field). */
export function isEditableTarget(t: EventTarget | null): boolean {
  if (!(t instanceof HTMLElement)) return false;
  if (t.isContentEditable) return true;
  const tag = t.tagName;
  return tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT";
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"] as const;
const MONTHS_LONG = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"] as const;

export function monthShort(m0: number): string {
  return MONTHS[m0] ?? "";
}

export function monthLong(m1: number): string {
  return MONTHS_LONG[m1 - 1] ?? "";
}
