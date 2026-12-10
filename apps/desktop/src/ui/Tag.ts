// Colour-coded tag chips (v2 look, 2026-12-10): one chip per part of a security or command, coloured by what
// the part is: identifier / ticker grey, country / market green, asset class blue, function amber. Used by the
// command bar and every panel title bar (e.g. `NVDA | US | EQ | DES`). Colours are the --tag-* tokens.
import { h } from "./types";

export type TagKind = "ticker" | "country" | "asset" | "function";

const LETTER: Readonly<Record<TagKind, string>> = { ticker: "t", country: "c", asset: "a", function: "f" };

export interface TagPart {
  readonly text: string;
  readonly kind: TagKind;
}

/** One tag chip: `span.ui-tag.ui-tag--<t|c|a|f>` (with `ui-tag--lg` for the command line). */
export function tag(text: string, kind: TagKind, size: "sm" | "lg" = "sm"): HTMLSpanElement {
  const el = h("span", `ui-tag ui-tag--${LETTER[kind]}${size === "lg" ? " ui-tag--lg" : ""}`, text);
  el.dataset["tag"] = kind;
  return el;
}

/** Replaces `host`'s children with one chip per non-empty part (hidden when there is none). */
export function renderTags(host: HTMLElement, parts: readonly TagPart[], size: "sm" | "lg" = "sm"): void {
  const shown = parts.filter((p) => p.text !== "");
  host.replaceChildren(...shown.map((p) => tag(p.text, p.kind, size)));
  host.hidden = shown.length === 0;
}

/** A `span.ui-tags` strip with the given parts. */
export function tagStrip(parts: readonly TagPart[], size: "sm" | "lg" = "sm", className = ""): HTMLSpanElement {
  const el = h("span", `ui-tags${className === "" ? "" : ` ${className}`}`);
  renderTags(el, parts, size);
  return el;
}
