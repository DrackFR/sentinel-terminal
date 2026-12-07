// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import {
  FRESHNESS_COLOR_TOKEN,
  type FreshnessCode,
  type FreshnessMeta,
  classifyFreshness,
  createFreshnessBadge,
  updateFreshnessBadge,
} from "../shell/FreshnessBadge";
import { LayoutManager } from "../shell/layout";
import { makeShell } from "./ui-helpers";

const meta = (code: FreshnessCode): FreshnessMeta => ({
  code,
  sourceProvider: "mock",
  updatedAtUtc: "2026-12-07T00:00:00.000Z",
  entitlementNote: "test",
});

describe("freshness badge states", () => {
  const expected: [FreshnessCode, string][] = [
    ["A", "--semantic-up"],
    ["L", "--text-primary"],
    ["S", "--semantic-warn"],
    ["STALE", "--semantic-warn"],
    ["*", "--semantic-warn"],
  ];

  it.each(expected)("renders %s with token %s", (code, token) => {
    const el = createFreshnessBadge(meta(code));
    expect(el.textContent).toBe(code);
    expect(el.dataset["code"]).toBe(code);
    expect(el.dataset["token"]).toBe(token);
    expect(FRESHNESS_COLOR_TOKEN[code]).toBe(token);
    expect(el.title).toContain("mock");
    expect(el.title).toContain("test");
    expect(el.style.getPropertyValue("color")).toBe(`var(${token})`);
  });

  it("updates in place", () => {
    const el = createFreshnessBadge(meta("A"));
    updateFreshnessBadge(el, meta("STALE"));
    expect(el.textContent).toBe("STALE");
    expect(el.dataset["token"]).toBe("--semantic-warn");
  });

  it("classifies by age: <1 min A, 1-20 min L, older S, delayed *", () => {
    expect(classifyFreshness(5_000)).toBe("A");
    expect(classifyFreshness(59_999)).toBe("A");
    expect(classifyFreshness(60_000)).toBe("L");
    expect(classifyFreshness(20 * 60_000)).toBe("L");
    expect(classifyFreshness(20 * 60_000 + 1)).toBe("S");
    expect(classifyFreshness(10, true)).toBe("*");
  });

  it("every panel header shows its badge and reflects freshness changes", () => {
    const h = makeShell();
    h.open("AAPL DES");
    const id = h.shell.layout.panels[0]!.id;
    for (const [code] of expected) {
      h.shell.layout.setFreshness(id, meta(code));
      const badge = h.root.querySelector<HTMLElement>(".panel__header .freshness-badge");
      expect(badge?.dataset["code"]).toBe(code);
      expect(badge?.textContent).toBe(code);
    }
    h.destroy();
  });

  it("LayoutManager keeps freshness per panel", () => {
    const m = new LayoutManager();
    const p = m.openPanel({ commandCode: "N", title: "N", freshness: meta("*") })!;
    expect(p.freshness.code).toBe("*");
  });
});
