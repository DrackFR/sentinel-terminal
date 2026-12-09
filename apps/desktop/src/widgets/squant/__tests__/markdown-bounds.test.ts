// @vitest-environment jsdom
// SPEC-0016 §4.11 safe markdown renderer — work-done bounds on hostile input (review round 3 item 5;
// A1.1 P-6: deterministic bounds, no wall clock). For every input, each public entry point:
//  - creates at most MARKDOWN_MAX_NODES elements, the "… (truncated)" notice INCLUDED (counted both
//    as createElement calls and as elements in the result, which must be equal: nothing is built
//    and thrown away);
//  - nests elements at most MAX_DEPTH deep (one list level, no nested quotes, bounded link and
//    emphasis nesting);
//  - creates at most TEXT_NODE_BOUND text nodes and emits no more text than it was given (+ notices);
//  - never creates script / anchor / image / frame elements.
// Timing proxies for the same inputs live in `perf/markdown.perf.test.ts` (SENTINEL_PERF=1 only).
import { afterEach, describe, expect, it, vi } from "vitest";
import { MARKDOWN_MAX_BLOCK_CHARS, MARKDOWN_MAX_CHARS, MARKDOWN_MAX_EMPHASIS_DEPTH, MARKDOWN_MAX_LINK_DEPTH, MARKDOWN_MAX_NODES, markdownElement, plainInline, renderInlineMarkdown } from "../shared/markdown";
import { HOSTILE_MARKDOWN } from "./markdown-hostile";

/** Block nesting: ul > li > ul > li (or blockquote > p, pre > code). */
const BLOCK_DEPTH = 4;
/** Inline nesting: per link level, ≤ 2 wraps (strong + em) per open emphasis marker; links; one code span / marker. */
const INLINE_DEPTH = (MARKDOWN_MAX_LINK_DEPTH + 1) * 2 * MARKDOWN_MAX_EMPHASIS_DEPTH + MARKDOWN_MAX_LINK_DEPTH + 1;
/** Deepest element below the host. */
const MAX_DEPTH = BLOCK_DEPTH + INLINE_DEPTH;
/** Text nodes: at most one per source character kept (MARKDOWN_MAX_CHARS) plus one separator per element. */
const TEXT_NODE_BOUND = MARKDOWN_MAX_CHARS + MARKDOWN_MAX_NODES;
const NOTICE = "… (truncated)";

afterEach(() => {
  vi.restoreAllMocks();
});

function depthOf(root: Element): number {
  let max = 0;
  const walk = (e: Element, d: number): void => {
    if (d > max) max = d;
    for (const c of e.children) walk(c, d + 1);
  };
  for (const c of root.children) walk(c, 1);
  return max;
}

interface Work {
  readonly created: number;
  readonly texts: number;
  readonly host: HTMLElement;
}

/** Runs `render` with createElement / createTextNode counted (only calls made by the renderer). */
function counted(render: () => HTMLElement): Work {
  let created = 0;
  let texts = 0;
  const ce = document.createElement.bind(document);
  const ct = document.createTextNode.bind(document);
  let host: HTMLElement | undefined;
  const a = vi.spyOn(document, "createElement").mockImplementation(((tag: string, o?: ElementCreationOptions) => {
    created += 1;
    return ce(tag, o);
  }) as typeof document.createElement);
  const b = vi.spyOn(document, "createTextNode").mockImplementation((t: string) => {
    texts += 1;
    return ct(t);
  });
  try {
    host = render();
  } finally {
    a.mockRestore();
    b.mockRestore();
  }
  return { created, texts, host };
}

const blockHost = (md: string): Work => counted(() => markdownElement(md));
const inlineHost = (md: string): Work =>
  counted(() => {
    const span = document.createElement("span");
    span.append(renderInlineMarkdown(md));
    return span;
  });

describe("safe markdown renderer — strict work bounds on hostile input", () => {
  for (const [name, md] of HOSTILE_MARKDOWN) {
    it(`${name} (${md.length.toLocaleString("en-US")} chars): ≤ ${MARKDOWN_MAX_NODES} elements incl. the notice, depth ≤ ${MAX_DEPTH}, bounded text`, () => {
      for (const [kind, w, hostElements] of [
        ["block", blockHost(md), 1],
        ["inline", inlineHost(md), 1],
      ] as const) {
        const elements = w.host.querySelectorAll("*").length;
        expect(elements, `${kind}: elements`).toBeLessThanOrEqual(MARKDOWN_MAX_NODES);
        // Every element created (besides the host itself) is in the result.
        expect(w.created - hostElements, `${kind}: created = kept`).toBe(elements);
        expect(depthOf(w.host), `${kind}: depth`).toBeLessThanOrEqual(MAX_DEPTH);
        expect(w.texts, `${kind}: text nodes`).toBeLessThanOrEqual(TEXT_NODE_BOUND);
        const notices = w.host.querySelectorAll(".sq-md__truncated").length;
        expect((w.host.textContent ?? "").length, `${kind}: text length`).toBeLessThanOrEqual(Math.min(md.length, MARKDOWN_MAX_CHARS) + notices * (NOTICE.length + 1));
        expect(w.host.querySelectorAll("script, a, img, iframe, svg, object, embed")).toHaveLength(0);
      }
      expect(plainInline(md).length).toBeLessThanOrEqual(Math.min(md.length, MARKDOWN_MAX_BLOCK_CHARS) + NOTICE.length + 1);
    });
  }

  it("20,000 code fences: exactly the strict maximum — 749 two-element code blocks and the notice", () => {
    const md = "```\nx\n```\n".repeat(20_000);
    const w = blockHost(md);
    const all = w.host.querySelectorAll("*");
    expect(all.length).toBeLessThanOrEqual(MARKDOWN_MAX_NODES);
    // (MAX − 1 reserved) / 2 whole code blocks, then the notice as the last element.
    expect(w.host.querySelectorAll("pre")).toHaveLength(Math.floor((MARKDOWN_MAX_NODES - 1) / 2));
    expect(w.host.querySelectorAll("pre > code")).toHaveLength(Math.floor((MARKDOWN_MAX_NODES - 1) / 2));
    expect(w.host.lastElementChild?.className).toBe("sq-md__truncated");
    expect(w.host.querySelectorAll(".sq-md__truncated")).toHaveLength(1);
  });

  it("a huge flat list stops at the budget: list + MAX − 2 items + the notice", () => {
    const w = blockHost("- item\n".repeat(20_000));
    expect(w.host.querySelectorAll("li")).toHaveLength(MARKDOWN_MAX_NODES - 2);
    expect(w.host.querySelectorAll("*")).toHaveLength(MARKDOWN_MAX_NODES);
    expect(w.host.lastElementChild?.className).toBe("sq-md__truncated");
  });

  it("20,000 paragraphs inside the char cap: exactly MAX − 1 paragraphs and the notice", () => {
    const w = blockHost("a\n\n".repeat(20_000));
    expect(w.host.querySelectorAll("p:not(.sq-md__truncated)")).toHaveLength(MARKDOWN_MAX_NODES - 1);
    expect(w.host.querySelectorAll("*")).toHaveLength(MARKDOWN_MAX_NODES);
  });

  it("a long emphasis run nests at most two wraps per marker (no 500-deep strong chain)", () => {
    const w = blockHost(`${"*".repeat(1000)}a${"*".repeat(1000)}`);
    expect(depthOf(w.host)).toBeLessThanOrEqual(BLOCK_DEPTH + 2 * MARKDOWN_MAX_EMPHASIS_DEPTH);
    expect(w.host.textContent).toContain("a");
  });

  it("small inputs are untouched by the budget (no notice)", () => {
    const w = blockHost("# T\n\nSome *em* and `code`.\n\n- a\n- b\n\n```\nx\n```");
    expect(w.host.querySelector(".sq-md__truncated")).toBeNull();
    expect(w.host.querySelectorAll("*")).toHaveLength(9);
  });
});
