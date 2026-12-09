// Hostile markdown inputs shared by the work-bound tests (`markdown-bounds.test.ts`) and the
// on-demand timing proxy (`perf/markdown.perf.test.ts`). Not a test file.

const nestedLists = Array.from({ length: 4000 }, (_, i) => `${"  ".repeat(i % 400)}- item ${i} *x*`).join("\n");
const nestedLinks = `${"[*a ".repeat(40)}x${"*](t)".repeat(40)}`;

/** [name, source] pairs. */
export const HOSTILE_MARKDOWN: readonly (readonly [string, string])[] = [
  ["'**a '×20000", "**a ".repeat(20000)],
  ["'*'×100000", "*".repeat(100000)],
  ["'`'×50000", "`".repeat(50000)],
  ["'`a'×30000", "`a".repeat(30000)],
  ["'*a '×30000", "*a ".repeat(30000)],
  ["'[x'×30000", "[x".repeat(30000)],
  ["'[a](b'×20000", "[a](b".repeat(20000)],
  ["'# ' + spaces + 'x #'", `# ${" ".repeat(60000)}x #`],
  ["'```' + spaces + 'x y'", `\`\`\`${" ".repeat(60000)}x y`],
  ["deeply nested lists", nestedLists],
  ["'> '×20000 lines", "> *q* `c`\n".repeat(20000)],
  ["20000 code fences", "```\nx\n```\n".repeat(20000)],
  ["huge flat list", "- item *x* `c`\n".repeat(20000)],
  ["huge ordered list with children", "1. a\n   - b\n".repeat(10000)],
  ["nested links with emphasis ×200", nestedLinks.repeat(200)],
  ["'*'×1000 a '*'×1000", `${"*".repeat(1000)}a${"*".repeat(1000)}`],
  ["'***a'×5000 then closers", `${"***a ".repeat(5000)}${"b*** ".repeat(5000)}`],
  ["many headings and rules", "# h *e*\n---\n".repeat(10000)],
];
