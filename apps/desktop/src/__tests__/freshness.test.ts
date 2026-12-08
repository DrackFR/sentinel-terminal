// @vitest-environment jsdom
import { describe, expect, it } from "vitest";
import {
  EPOCH_UTC,
  FRESHNESS_COLOR_TOKEN,
  isPlausibleTimestamp,
  normalizeFreshness,
  pendingFreshness,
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
  // Age consistent with the claimed state (A/L are re-checked against age).
  updatedAtUtc: new Date(Date.now() - (code === "L" ? 5 * 60_000 : 1_000)).toISOString(),
  entitlementNote: "test",
});

describe("freshness badge states", () => {
  const expected: [FreshnessCode, string][] = [
    ["A", "--accent"],
    ["L", "--text-muted"],
    ["S", "--warn"],
    ["STALE", "--warn"],
    ["*", "--warn"],
  ];

  it.each(expected)("renders %s with token %s", (code, token) => {
    const el = createFreshnessBadge(meta(code));
    expect(el.textContent).toBe(code);
    expect(el.dataset["code"]).toBe(code);
    expect(el.dataset["token"]).toBe(token);
    expect(FRESHNESS_COLOR_TOKEN[code]).toBe(token);
    expect(el.dataset["tip"]).toContain("mock");
    expect(el.dataset["tip"]).toContain("test");
    expect(el.style.getPropertyValue("color")).toBe(`var(${token})`);
  });

  it("updates in place", () => {
    const el = createFreshnessBadge(meta("A"));
    updateFreshnessBadge(el, meta("STALE"));
    expect(el.textContent).toBe("STALE");
    expect(el.dataset["token"]).toBe("--warn");
  });

  it("classifies by age: <1 min A, 1-20 min L, older S, delayed *", () => {
    expect(classifyFreshness(5_000)).toBe("A");
    expect(classifyFreshness(59_999)).toBe("A");
    expect(classifyFreshness(60_000)).toBe("L");
    expect(classifyFreshness(20 * 60_000)).toBe("L");
    expect(classifyFreshness(20 * 60_000 + 1)).toBe("S");
    expect(classifyFreshness(10, true)).toBe("*");
  });

  it("every panel header shows its badge and reflects freshness changes", async () => {
    const h = makeShell();
    h.open("AAPL DES");
    await Promise.resolve();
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

  describe("D5 guards", () => {
    it("pending / epoch / implausible timestamps are never A or L", () => {
      expect(pendingFreshness()).toMatchObject({ code: "STALE", updatedAtUtc: EPOCH_UTC });
      const now = Date.now();
      for (const ts of [EPOCH_UTC, "", "not-a-date", "1999-12-31T00:00:00Z", new Date(now + 3_600_000).toISOString()]) {
        expect(isPlausibleTimestamp(ts, now), ts).toBe(false);
        for (const code of ["A", "L"] as const) {
          expect(normalizeFreshness({ code, sourceProvider: "x", updatedAtUtc: ts }, now).code, `${code} ${ts}`).toBe("STALE");
        }
      }
    });

    it("A/L claims are re-checked against age; S and * pass through", () => {
      const now = Date.parse("2026-06-01T12:00:00Z");
      const at = (ms: number) => new Date(now - ms).toISOString();
      expect(normalizeFreshness({ code: "A", sourceProvider: "x", updatedAtUtc: at(1_000) }, now).code).toBe("A");
      expect(normalizeFreshness({ code: "A", sourceProvider: "x", updatedAtUtc: at(5 * 60_000) }, now).code).toBe("L");
      expect(normalizeFreshness({ code: "L", sourceProvider: "x", updatedAtUtc: at(3 * 3_600_000) }, now).code).toBe("S");
      expect(normalizeFreshness({ code: "*", sourceProvider: "x", updatedAtUtc: at(3 * 3_600_000) }, now).code).toBe("*");
    });

    it("a freshly opened panel shows STALE until authoritative data arrives, then A", async () => {
      const h = makeShell();
      h.open("AAPL DES");
      const badge = () => h.root.querySelector<HTMLElement>(".panel__header .freshness-badge");
      expect(h.shell.layout.panels[0]?.freshness.code).toBe("STALE");
      expect(badge()?.dataset["code"]).toBe("STALE");
      await Promise.resolve();
      await Promise.resolve();
      expect(badge()?.dataset["code"]).toBe("A");
      expect(h.shell.layout.panels[0]?.freshness.sourceProvider).toBe("mock");
      h.destroy();
    });

    it("global, dot and copilot panels also start STALE then receive authoritative data", async () => {
      const h = makeShell();
      for (const line of ["MOST", ".VOLARB", "?hello"]) {
        h.open(line);
      }
      for (const p of h.shell.layout.panels) expect(p.freshness.code).toBe("STALE");
      await Promise.resolve();
      await Promise.resolve();
      for (const p of h.shell.layout.panels) expect(p.freshness.code, p.commandCode).toBe("A");
      h.destroy();
    });

    it("a widget reporting an epoch timestamp cannot present as fresh", () => {
      const h = makeShell();
      h.open("AAPL DES");
      const id = h.shell.layout.panels[0]!.id;
      h.shell.layout.setFreshness(id, { code: "A", sourceProvider: "p", updatedAtUtc: EPOCH_UTC });
      expect(h.root.querySelector<HTMLElement>(".freshness-badge")?.dataset["code"]).toBe("STALE");
      h.destroy();
    });

    it("badge and tooltip refresh when only entitlementNote changes", () => {
      const h = makeShell();
      h.open("AAPL DES");
      const id = h.shell.layout.panels[0]!.id;
      const base = { code: "L" as const, sourceProvider: "p", updatedAtUtc: new Date(Date.now() - 5 * 60_000).toISOString() };
      h.shell.layout.setFreshness(id, { ...base, entitlementNote: "delayed 15m per exchange rules" });
      const badge = h.root.querySelector<HTMLElement>(".freshness-badge");
      expect(badge?.dataset["tip"]).toContain("delayed 15m per exchange rules");
      h.shell.layout.setFreshness(id, { ...base, entitlementNote: "entitled: real-time" });
      expect(badge?.dataset["tip"]).toContain("entitled: real-time");
      expect(badge?.dataset["tip"]).not.toContain("delayed 15m");
      h.shell.layout.setFreshness(id, base);
      expect(badge?.dataset["tip"]).not.toContain("entitled");
      h.destroy();
    });
  });
});
