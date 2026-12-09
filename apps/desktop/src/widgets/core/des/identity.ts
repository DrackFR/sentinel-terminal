// DES identity block and description (SPEC-0008 §4.3): name (Inter Tight 300, --fs-h3), asset
// chip, website (C5 `openExternalUrl`, https only, else copyable text), right-aligned uppercase
// address and `CEO: <name>`; description clamped to two lines with a "See more" / "See less" toggle
// (expanded: up to 8 lines, then it scrolls).
import type { WidgetMountContext } from "../../../registry/contracts";
import { Button, Chip, Statement, attachTooltip } from "../../../ui";
import { h } from "../../../ui/types";
import type { ProfileRow } from "../data/datasets";
import { MISSING } from "./derive";

export const SEE_MORE = "See more";
export const SEE_LESS = "See less";
export const COPY_WEBSITE_TOOLTIP = "Select to copy";

export interface IdentityBlock {
  /** The identity region. */
  readonly el: HTMLElement;
  /** The description region. */
  readonly descEl: HTMLElement;
  setProfile(profile: ProfileRow): void;
  /** Card-level statement when `ref.profile` failed. */
  setError(): void;
  /** Toggles "See more"; false when there is no description to expand. */
  toggleDescription(): boolean;
  readonly expanded: boolean;
  destroy(): void;
}

const HTTPS_RE = /^https:\/\/[^\s]+$/i;

export function createIdentity(ctx: WidgetMountContext): IdentityBlock {
  const el = h("div", "des-id");
  el.dataset["region"] = "identity";
  const left = h("div", "des-id__l");
  const nameRow = h("div", "des-id__nm");
  const name = h("div", "des-id__name", ctx.symbolDisplay ?? MISSING);
  nameRow.append(name);
  const webRow = h("div", "des-id__web-row");
  left.append(nameRow, webRow);
  const right = h("div", "des-id__addr");
  el.append(left, right);

  const descEl = h("div", "des-desc");
  descEl.dataset["region"] = "description";
  const descText = h("p", "des-desc__text");
  descEl.append(descText);

  const parts: { destroy(): void }[] = [];
  const offs: (() => void)[] = [];
  let toggle: ReturnType<typeof Button> | null = null;
  let expanded = false;
  let hasDesc = false;

  const setExpanded = (next: boolean): void => {
    expanded = next;
    descEl.classList.toggle("is-expanded", next);
    toggle?.update({ label: next ? SEE_LESS : SEE_MORE });
    toggle?.el.classList.add("des-desc__toggle");
    if (!next) descText.scrollTop = 0;
  };

  return {
    el,
    descEl,
    get expanded() {
      return expanded;
    },
    setProfile(p) {
      name.textContent = p.name === "" ? (ctx.symbolDisplay ?? MISSING) : p.name;
      const chip = Chip({ text: p.assetClass === "" ? MISSING : p.assetClass, kind: "code", tone: "accent" });
      chip.el.classList.add("ui-chip--lg", "des-id__chip");
      parts.push(chip);
      nameRow.append(chip.el);

      webRow.replaceChildren();
      const url = p.website;
      if (url !== null && url !== "") {
        const shown = url.replace(/^https?:\/\//i, "").replace(/\/$/, "");
        const open = ctx.openExternalUrl;
        if (open !== undefined && HTTPS_RE.test(url)) {
          const link = h("button", "des-id__web", shown);
          link.type = "button";
          const go = (): void => open.call(ctx, url);
          link.addEventListener("click", go);
          offs.push(() => link.removeEventListener("click", go));
          webRow.append(link);
        } else {
          const copy = h("span", "des-id__web is-copy", url);
          offs.push(attachTooltip(copy, COPY_WEBSITE_TOOLTIP));
          webRow.append(copy);
        }
      }

      right.replaceChildren();
      if (p.address !== null && p.address !== "") right.append(h("div", "des-id__addr-l", p.address));
      if (p.ceo !== null && p.ceo !== "") {
        const ceo = h("div", "des-id__ceo");
        ceo.append(h("span", "des-id__k", "CEO:"), ` ${p.ceo}`);
        right.append(ceo);
      }

      hasDesc = p.description !== null && p.description !== "";
      descText.textContent = hasDesc ? (p.description ?? "") : MISSING;
      if (hasDesc && toggle === null) {
        const b = Button({ label: SEE_MORE, variant: "ghost", size: "sm", onClick: () => setExpanded(!expanded) });
        b.el.classList.add("des-desc__toggle");
        toggle = b;
        parts.push(b);
        descEl.append(b.el);
      }
    },
    setError() {
      const st = Statement({ lead: "Profile unavailable.", rest: "The security's reference profile could not be loaded.", size: "sm" });
      parts.push(st);
      webRow.replaceChildren(st.el);
      descText.textContent = MISSING;
    },
    toggleDescription() {
      if (!hasDesc) return false;
      setExpanded(!expanded);
      return true;
    },
    destroy() {
      for (const off of offs.splice(0)) off();
      for (const p of parts.splice(0)) p.destroy();
      el.remove();
      descEl.remove();
    },
  };
}
