// @vitest-environment jsdom
// SPEC-0016 §7 M1: the pack claims QNT, WIDGETS, the seven sample codes and `.*`; buildRegistry finds
// them through a fixture module map; no code collides with another pack; SPEC-0017 siblings may not
// claim PORT/PRTU.
import { describe, expect, it } from "vitest";
import { buildRegistry } from "../../../registry/bootstrap";
import type { WidgetRegistration } from "../../../registry/contracts";
import { SAMPLE_CODES, WIDGET_REGISTRATIONS, siblingRegistrations } from "../index";

const codes = (): string[] => WIDGET_REGISTRATIONS.flatMap((r) => [...r.codes]);

describe("SQuant pack registrations", () => {
  it("claims QNT, WIDGETS, the seven sample codes and .*", () => {
    expect(SAMPLE_CODES).toEqual([".FSCORE", ".OSCBT", ".BONDRV", ".EQRV", ".ECODASH", ".TECHA", ".EARNMON"]);
    for (const c of ["QNT", "WIDGETS", ...SAMPLE_CODES, ".*"]) expect(codes()).toContain(c);
  });

  it("has no duplicate code inside the pack", () => {
    expect(new Set(codes().map((c) => c.toUpperCase())).size).toBe(codes().length);
  });

  it("buildRegistry finds every code through the fixture module map", () => {
    const reg = buildRegistry({}, { "../widgets/squant/index.ts": { WIDGET_REGISTRATIONS } });
    for (const c of ["QNT", "WIDGETS", ...SAMPLE_CODES]) expect(reg.findWidget(c)?.codes).toContain(c);
    expect(reg.findWidget(".*")?.codes).toEqual([".*"]);
  });

  it("does not collide with another pack (first module keeps its codes, ours stay intact)", () => {
    const other: WidgetRegistration = { codes: ["DES", "G"], title: "Other", supportedAssetClasses: [], mount: () => ({ unmount() {}, setVisible() {} }) };
    const reg = buildRegistry({}, { "../widgets/other/index.ts": { WIDGET_REGISTRATIONS: [other] }, "../widgets/squant/index.ts": { WIDGET_REGISTRATIONS } });
    expect(reg.findWidget("DES")).toBe(other);
    expect(reg.findWidget("QNT")?.title).toBe("SQuant Studio");
    const ours = new Set(codes());
    expect(other.codes.some((c) => ours.has(c))).toBe(false);
  });

  it("merges SQUANT_REGISTRATIONS from siblings but drops claims on PORT/PRTU", () => {
    const mk = (c: string[]): WidgetRegistration => ({ codes: c, title: c.join(), supportedAssetClasses: [], mount: () => ({ unmount() {}, setVisible() {} }) });
    const got = siblingRegistrations({ "./analytics/registration.ts": { SQUANT_REGISTRATIONS: [mk(["BTEST"]), mk(["PORT"]), mk(["prtu"])] } });
    expect(got.map((r) => r.codes[0])).toEqual(["BTEST"]);
  });
});
