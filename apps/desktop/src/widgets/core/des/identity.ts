// DES identity block and description (SPEC-0008 §4.3): name (Inter Tight 300, --fs-h3), asset
// chip, website (C5 `openExternalUrl`, https only, else copyable text), right-aligned uppercase
// address and `CEO: <name>`; description clamped to two lines with a "See more" / "See less" toggle
// (expanded: up to 8 lines, then it scrolls). Vertical slice 2 (live filings profile): the industry
// (SIC code and description, or the CVM sector) and the fiscal year-end month under the address;
// filings carry no business description, so the description region says so and "See more" hides.
import type { WidgetMountContext } from "../../../registry/contracts";
import { Button, Chip, Statement, attachTooltip } from "../../../ui";
import { h } from "../../../ui/types";
import type { ProfileRow } from "../data/datasets";
import { monthLong } from "./common";
import { MISSING } from "./derive";

export const SEE_MORE = "See more";
export const NO_FILINGS_DESCRIPTION = "No business description in filings.";
export const SEE_LESS = "See less";
export const COPY_WEBSITE_TOOLTIP = "Select to copy";

export interface IdentityBlock {
  /** The identity region. */
  readonly el: HTMLElement;
  /** The description region. */
  readonly descEl: HTMLElement;
  /** `live`: the profile came from stored filings (not a demo fixture). Callable again (a demo
   *  profile is replaced by the live one after the fundamentals sync). */
  setProfile(profile: ProfileRow, live?: boolean): void;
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
  /** The live statement when filings carry no description. */
  const descNote = h("div", "des-desc__note");
  descNote.hidden = true;
  descEl.append(descText, descNote);

  const parts: { destroy(): void }[] = [];
  const offs: (() => void)[] = [];
  /** Parts of the current profile (replaced by the next `setProfile`). */
  let profileParts: { destroy(): void }[] = [];
  let profileOffs: (() => void)[] = [];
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
    setProfile(p, live = false) {
      for (const off of profileOffs.splice(0)) off();
      for (const part of profileParts.splice(0)) part.destroy();
      name.textContent = p.name === "" ? (ctx.symbolDisplay ?? MISSING) : p.name;
      const chip = Chip({ text: p.assetClass === "" ? MISSING : p.assetClass, kind: "code", tone: "accent" });
      chip.el.classList.add("ui-chip--lg", "des-id__chip");
      profileParts.push(chip);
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
          profileOffs.push(() => link.removeEventListener("click", go));
          webRow.append(link);
        } else {
          const copy = h("span", "des-id__web is-copy", url);
          profileOffs.push(attachTooltip(copy, COPY_WEBSITE_TOOLTIP));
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
      const industry = [p.sic !== null && p.sic !== "" ? `SIC ${p.sic}` : null, p.sector].filter((x): x is string => x !== null && x !== "");
      if (industry.length > 0) {
        const row = h("div", "des-id__ind", industry.join(" · "));
        row.dataset["field"] = "industry";
        right.append(row);
      }
      const fye = p.fiscalYearEndMonth === null ? "" : monthLong(p.fiscalYearEndMonth);
      if (fye !== "") {
        const row = h("div", "des-id__fye");
        row.dataset["field"] = "fiscal_year_end";
        row.append(h("span", "des-id__k", "Fiscal year ends"), ` ${fye}`);
        right.append(row);
      }

      hasDesc = p.description !== null && p.description !== "";
      descEl.classList.toggle("is-statement", !hasDesc && live);
      const note = !hasDesc && live;
      descText.hidden = note;
      descNote.hidden = !note;
      descNote.replaceChildren();
      if (note) {
        const st = Statement({ lead: NO_FILINGS_DESCRIPTION, size: "sm" });
        profileParts.push(st);
        descNote.append(st.el);
      } else descText.textContent = hasDesc ? (p.description ?? "") : MISSING;
      if (!hasDesc && expanded) setExpanded(false);
      if (hasDesc && toggle === null) {
        const b = Button({ label: SEE_MORE, variant: "ghost", size: "sm", onClick: () => setExpanded(!expanded) });
        b.el.classList.add("des-desc__toggle");
        toggle = b;
        parts.push(b);
        descEl.append(b.el);
      }
      if (toggle !== null) toggle.el.hidden = !hasDesc;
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
      for (const off of profileOffs.splice(0)) off();
      for (const p of profileParts.splice(0)) p.destroy();
      for (const off of offs.splice(0)) off();
      for (const p of parts.splice(0)) p.destroy();
      el.remove();
      descEl.remove();
    },
  };
}
