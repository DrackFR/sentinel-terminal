// SPEC-0006 §4.5 + SPEC-0025 §4.5.3: `resolveIdentity` maps IdentityQuery -> resolve_identity -> CanonicalIdentity.
import { beforeEach, describe, expect, it, vi } from "vitest";

const core = vi.hoisted(() => ({ invoke: vi.fn<(cmd: string, args?: unknown) => Promise<unknown>>() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: core.invoke, isTauri: () => true, Channel: class {} }));

import { resolveIdentity } from "./index";
import identitySource from "./identity.ts?raw";

beforeEach(() => core.invoke.mockReset());

describe("resolveIdentity", () => {
  it("sends absent optional fields as null and omits null result fields (including lei/openDataId)", async () => {
    core.invoke.mockResolvedValue({
      figi: "SNGLP0000012",
      symbolDisplay: "SNGLP0000012",
      exchange: null,
      assetClass: null,
      resolution: "canonical_input",
      lei: null,
      openDataId: null,
    });
    const out = await resolveIdentity({ symbol: "SNGLP0000012" });
    expect(core.invoke).toHaveBeenCalledWith("resolve_identity", {
      query: { symbol: "SNGLP0000012", exchange: null, assetClass: null },
    });
    expect(out).toEqual({ figi: "SNGLP0000012", symbolDisplay: "SNGLP0000012", resolution: "canonical_input" });
    expect(out).not.toHaveProperty("exchange");
    expect(out).not.toHaveProperty("assetClass");
    expect(out).not.toHaveProperty("lei");
    expect(out).not.toHaveProperty("openDataId");
  });

  it("keeps present fields including lei and openDataId", async () => {
    core.invoke.mockResolvedValue({
      figi: "BBG000BF4R45",
      symbolDisplay: "PETR4 BVMF",
      exchange: "BVMF",
      assetClass: "EQ",
      resolution: "deterministic_verified",
      lei: "99990000000000000378",
      openDataId: "synthetic-od-0001",
    });
    const out = await resolveIdentity({ symbol: "PETR4", exchange: "B3", assetClass: "EQ" });
    expect(core.invoke).toHaveBeenCalledWith("resolve_identity", {
      query: { symbol: "PETR4", exchange: "B3", assetClass: "EQ" },
    });
    expect(out).toEqual({
      figi: "BBG000BF4R45",
      symbolDisplay: "PETR4 BVMF",
      exchange: "BVMF",
      assetClass: "EQ",
      resolution: "deterministic_verified",
      lei: "99990000000000000378",
      openDataId: "synthetic-od-0001",
    });
  });

  it("maps an unresolved symbol (null) to undefined: no FIGI is invented", async () => {
    core.invoke.mockResolvedValue(null);
    await expect(resolveIdentity({ symbol: "AAPL" })).resolves.toBeUndefined();
  });

  it("imports nothing from shell/** or registry/bootstrap.ts (SPEC-0025 §4.5.3)", () => {
    expect(identitySource).toMatch(/from\s+["']\.\/bindings["']/); // the scan sees real imports
    expect(identitySource).not.toMatch(/from\s+["'][^"']*shell\//);
    expect(identitySource).not.toMatch(/from\s+["'][^"']*bootstrap/);
  });
});
