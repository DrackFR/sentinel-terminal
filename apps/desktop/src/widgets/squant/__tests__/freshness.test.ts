// @vitest-environment jsdom
// SPEC-0016 §7 M1 freshness & provenance: fixed historical as_of → `*`; as_of = now with
// max_known_at 30 s old → `A`; 10 min → `L`; beyond 20 min → `S`; demo outputs → `*` with
// sourceProvider "demo" and the badge; provenance footer lists name@version, commit, query_hash and
// "Demo data".
import { adaptShell } from "../shared/host";
import { afterEach, describe, expect, it } from "vitest";
import { META } from "../apps/contracts";
import { mountDotApp } from "../apps/host";
import { runFreshness } from "../shared/freshness";
import { demoPicked, fakeHost, mountCtx, until } from "./helpers";

afterEach(() => document.body.replaceChildren());

const NOW = Date.parse("2026-12-07T15:45:00Z");
const meta = (o: Record<string, string>): Map<string, string> => new Map(Object.entries(o));

describe("run freshness", () => {
  it("fixed historical as_of → *", () => {
    expect(runFreshness([meta({ [META.maxKnownAt]: "2026-12-07T15:44:59Z" })], "2024-12-31T21:00:00Z", NOW).code).toBe("*");
  });
  it("as_of = now: 30 s → A, 10 min → L, 30 min → S, missing → S", () => {
    const at = (ageMs: number): string => runFreshness([meta({ [META.maxKnownAt]: new Date(NOW - ageMs).toISOString() })], "now", NOW).code;
    expect(at(30_000)).toBe("A");
    expect(at(10 * 60_000)).toBe("L");
    expect(at(30 * 60_000)).toBe("S");
    expect(runFreshness([meta({})], "now", NOW).code).toBe("S");
  });
  it("demo outputs → * with sourceProvider demo, even with as_of = now", () => {
    expect(runFreshness([meta({ [META.demo]: "true", [META.asOf]: "2026-12-07T21:00:00Z" })], "now", NOW)).toEqual({ code: "*", sourceProvider: "demo", updatedAtUtc: "2026-12-07T21:00:00Z" });
  });
});

describe("dot-app provenance", () => {
  it("demo run: freshness *, demo badge requested, footer lists name@version, commit, query hash and Demo data", async () => {
    const box = document.createElement("div");
    document.body.append(box);
    const h = fakeHost(box);
    const ctx = mountCtx(".VOLARB");
    const m = mountDotApp(box, adaptShell(box, ctx), { client: demoPicked() });
    await until(() => !(box.querySelector(".sq-app__prov") as HTMLElement).hidden);
    expect(ctx.fresh.at(-1)).toMatchObject({ code: "*", sourceProvider: "demo" });
    expect(h.calls.demo).toContain(true);
    const text = box.querySelector(".sq-app__prov")?.textContent ?? "";
    expect(text).toMatch(/^VOLARB@1\.2\.0 · commit [0-9a-f]{7} · env [0-9a-f]{8} · query [0-9a-f]{8} · as_of \S+ · Demo data$/);
    m.unmount();
    h.unregister();
  });
});
