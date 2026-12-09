// Truncated text (SPEC-0016 review item 11): any label that a stylesheet may cut with an ellipsis
// also carries its full text in `title`, so nothing is hidden without a way to read it.

/** Sets `title` to the element's own text and returns the element. */
export function fullText<T extends HTMLElement>(e: T): T {
  e.title = e.textContent ?? "";
  return e;
}
