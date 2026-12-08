// SPEC-0006 §4.5: `resolveIdentity` maps IdentityQuery -> resolve_identity -> CanonicalIdentity.
import { beforeEach, describe, expect, it, vi } from "vitest";

const core = vi.hoisted(() => ({ invoke: vi.fn<(cmd: string, args?: unknown) => Promise<unknown>>() }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: core.invoke, isTauri: () => true, Channel: class {} }));

import { resolveIdentity } from "./index";

beforeEach(() => core.invoke.mockReset());

describe("resolveIdentity", () => {
  it("sends absent optional fields as null and omits null result fields", async () => {
    core.invoke.mockResolvedValue({
      figi: "SNGLP0000012",
      symbolDisplay: "SNGLP0000012",
      exchange: null,
      assetClass: null,
      resolution: "canonical_input",
    });
    const out = await resolveIdentity({ symbol: "SNGLP0000012" });
    expect(core.invoke).toHaveBeenCalledWith("resolve_identity", {
      query: { symbol: "SNGLP0000012", exchange: null, assetClass: null },
    });
    expect(out).toEqual({ figi: "SNGLP0000012", symbolDisplay: "SNGLP0000012", resolution: "canonical_input" });
    expect(out).not.toHaveProperty("exchange");
    expect(out).not.toHaveProperty("assetClass");
  });

  it("keeps present fields", async () => {
    core.invoke.mockResolvedValue({
      figi: "SNGLP0000012",
      symbolDisplay: "SYN",
      exchange: "US",
      assetClass: "EQ",
      resolution: "deterministic_verified",
    });
    const out = await resolveIdentity({ symbol: "SYN", exchange: "US", assetClass: "EQ" });
    expect(core.invoke).toHaveBeenCalledWith("resolve_identity", {
      query: { symbol: "SYN", exchange: "US", assetClass: "EQ" },
    });
    expect(out).toEqual({
      figi: "SNGLP0000012",
      symbolDisplay: "SYN",
      exchange: "US",
      assetClass: "EQ",
      resolution: "deterministic_verified",
    });
  });

  it("maps an unresolved symbol (null) to undefined: no FIGI is invented", async () => {
    core.invoke.mockResolvedValue(null);
    await expect(resolveIdentity({ symbol: "AAPL" })).resolves.toBeUndefined();
  });
});
