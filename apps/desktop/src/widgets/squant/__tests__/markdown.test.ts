// @vitest-environment jsdom
// SPEC-0016 §4.11 shared safe markdown renderer: whitelist rendering with DOM APIs and textContent
// only; raw HTML renders as literal text and the innerHTML setter is never used.
import { afterEach, describe, expect, it, vi } from "vitest";
import { MARKDOWN_MAX_BLOCK_CHARS, MARKDOWN_MAX_CHARS, firstParagraph, markdownElement, markdownTitle, plainInline, renderInlineMarkdown, renderMarkdown } from "../shared/markdown";

const XSS_FIXTURE = [
  "# Fixture <b>title</b>",
  "",
  "<script>alert(1)</script>",
  "",
  "Image: <img src=x onerror=alert(1)> and **<i>bold</i>** and `<svg onload=alert(1)>`.",
  "",
  "- item <iframe src=x></iframe>",
  "",
  "```html",
  "<script>alert(2)</script>",
  "```",
  "",
  "[click](javascript:void)",
].join("\n");

afterEach(() => {
  vi.restoreAllMocks();
});

const host = (md: string): HTMLElement => markdownElement(md);

describe("safe markdown renderer", () => {
  it("renders headings h1–h4, paragraphs and keeps h5+ as text", () => {
    const el = host("# One\n## Two\n### Three\n#### Four\n##### Five\n\nPara line one\ncontinues here.");
    expect(el.querySelector("h1")?.textContent).toBe("One");
    expect(el.querySelector("h2")?.textContent).toBe("Two");
    expect(el.querySelector("h3")?.textContent).toBe("Three");
    expect(el.querySelector("h4")?.textContent).toBe("Four");
    expect(el.querySelector("h5")).toBeNull();
    const ps = [...el.querySelectorAll("p")].map((p) => p.textContent);
    expect(ps).toContain("##### Five");
    expect(ps).toContain("Para line one continues here.");
  });

  it("renders unordered and ordered lists with one nesting level", () => {
    const el = host("- a\n- b\n  - b1\n  - b2\n- c\n\n3. three\n4. four");
    const ul = el.querySelector("ul") as HTMLUListElement;
    expect(ul.children).toHaveLength(3);
    expect(ul.querySelector("li > ul")?.children).toHaveLength(2);
    const ol = el.querySelector(":scope > ol") as HTMLOListElement;
    expect(ol.start).toBe(3);
    expect([...ol.children].map((li) => li.textContent)).toEqual(["three", "four"]);
  });

  it("renders emphasis, strong, inline code, links as plain spans, hr and blockquote", () => {
    const el = host("Some *em* and **strong** and `x = 1` and [docs](guide/sqq).\n\n---\n\n> quoted *text*");
    expect(el.querySelector("em")?.textContent).toBe("em");
    expect(el.querySelector("strong")?.textContent).toBe("strong");
    expect(el.querySelector("code.sq-md__code")?.textContent).toBe("x = 1");
    const link = el.querySelector(".sq-md__link") as HTMLElement;
    expect(link.tagName).toBe("SPAN");
    expect(link.textContent).toBe("docs");
    expect(el.querySelector("a")).toBeNull();
    expect(el.querySelector("hr")).not.toBeNull();
    expect(el.querySelector("blockquote em")?.textContent).toBe("text");
  });

  it("renders fenced code blocks literally in pre.sq-code with the language", () => {
    const el = host("```sqq\nuniverse ids(\"FIGI:X\") | select *c* \n```\n\nafter");
    const pre = el.querySelector("pre.sq-code") as HTMLElement;
    expect(pre.dataset["lang"]).toBe("sqq");
    expect(pre.textContent).toBe('universe ids("FIGI:X") | select *c* ');
    expect(pre.querySelector("em")).toBeNull();
    expect(el.querySelector("p")?.textContent).toBe("after");
  });

  it("leaves unmatched markers and arithmetic literal", () => {
    const el = host("2 * 3 * 4 and a ** b and `open");
    expect(el.textContent).toBe("2 * 3 * 4 and a ** b and `open");
    expect(el.querySelector("em, strong, code")).toBeNull();
  });

  it("renders a fixture with <script>, <img> and other HTML as text without ever using innerHTML", () => {
    const setter = vi.spyOn(Element.prototype, "innerHTML", "set");
    const adjacent = vi.spyOn(Element.prototype, "insertAdjacentHTML");
    const el = host(XSS_FIXTURE);
    document.body.append(el);
    expect(el.querySelectorAll("script, img, iframe, svg, b, i, a")).toHaveLength(0);
    expect(el.textContent).toContain("<script>alert(1)</script>");
    expect(el.textContent).toContain("<img src=x onerror=alert(1)>");
    expect(el.querySelector("h1")?.textContent).toBe("Fixture <b>title</b>");
    expect(el.querySelector("strong")?.textContent).toBe("<i>bold</i>");
    expect(el.querySelector("code")?.textContent).toBe("<svg onload=alert(1)>");
    expect(el.querySelector("pre")?.textContent).toBe("<script>alert(2)</script>");
    expect(el.querySelector(".sq-md__link")?.textContent).toBe("click");
    expect(el.querySelector("[href], [src], [onerror], [onload]")).toBeNull();
    expect(setter).not.toHaveBeenCalled();
    expect(adjacent).not.toHaveBeenCalled();
    el.remove();
  });

  it("inline helpers: one-line render, first paragraph, title and plain text", () => {
    const frag = renderInlineMarkdown("Ranks *every* member\nof `IDX`.");
    const span = document.createElement("span");
    span.append(frag);
    expect(span.textContent).toBe("Ranks every member of IDX.");
    expect(span.querySelector("em")).not.toBeNull();
    expect(firstParagraph("# T\n\nFirst **para**.\n\nSecond.")).toBe("First **para**.");
    expect(markdownTitle("Intro\n\n# The *title*")).toBe("The title");
    expect(plainInline("a `b` **c**")).toBe("a b c");
    expect(renderMarkdown("").childNodes).toHaveLength(0);
  });

  it("pairs nested and mixed emphasis like before (strong in em, leftover markers literal)", () => {
    const el = host("*a **b** c* and ***both*** and **x*");
    expect(el.querySelector("em > strong")?.textContent).toBe("b");
    expect(el.querySelector("em")?.textContent).toBe("a b c");
    expect([...el.querySelectorAll("strong")].map((s) => s.textContent)).toContain("both");
    expect(el.textContent).toBe("a b c and both and *x");
    expect(plainInline("intra*word*emphasis")).toBe("intrawordemphasis");
    expect(plainInline("`a`` b ``c`")).toBe("a`` b ``c");
  });
});

// I9: the renderer is linear on hostile input and caps long sources with a visible marker. Each case
// must render in < 100 ms and produce no script / anchor / image nodes.
describe("safe markdown renderer — hostile input", () => {
  const nested = Array.from({ length: 4000 }, (_, i) => `${"  ".repeat(i % 400)}- item ${i} *x*`).join("\n");
  const cases: [string, string][] = [
    ["'**a '×20000", "**a ".repeat(20000)],
    ["'*'×100000", "*".repeat(100000)],
    ["'`'×50000", "`".repeat(50000)],
    ["'`a'×30000", "`a".repeat(30000)],
    ["'*a '×30000", "*a ".repeat(30000)],
    ["'[x'×30000", "[x".repeat(30000)],
    ["'[a](b'×20000", "[a](b".repeat(20000)],
    ["'# ' + spaces + 'x #'", `# ${" ".repeat(60000)}x #`],
    ["'```' + spaces + 'x y'", `\`\`\`${" ".repeat(60000)}x y`],
    ["deeply nested lists", nested],
    ["'> '×20000 lines", "> *q* `c`\n".repeat(20000)],
  ];
  for (const [name, md] of cases) {
    it(`renders ${name} (${md.length.toLocaleString("en-US")} chars) in < 100 ms`, { retry: 1 }, () => {
      const t0 = performance.now();
      const el = markdownElement(md);
      const inline = renderInlineMarkdown(md);
      const ms = performance.now() - t0;
      expect(ms).toBeLessThan(100);
      expect(el.querySelectorAll("script, a, img, iframe")).toHaveLength(0);
      const span = document.createElement("span");
      span.append(inline);
      expect(span.querySelectorAll("script, a, img, iframe")).toHaveLength(0);
    });
  }

  it("caps the source and long blocks with a visible '… (truncated)' marker", () => {
    const long = `${"word ".repeat(MARKDOWN_MAX_BLOCK_CHARS / 5 + 10)}`;
    const el = host(long);
    expect(el.querySelector("p .sq-md__truncated")?.textContent).toBe("… (truncated)");
    expect((el.querySelector("p")?.textContent ?? "").length).toBeLessThan(MARKDOWN_MAX_BLOCK_CHARS + 20);
    const huge = host("para\n\n".repeat(MARKDOWN_MAX_CHARS / 6 + 100));
    expect(huge.lastElementChild?.classList.contains("sq-md__truncated")).toBe(true);
    expect(host("short").querySelector(".sq-md__truncated")).toBeNull();
  });
});

